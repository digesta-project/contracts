//! A dispute freezes its milestone and the project until the account that
//! decides disputes, the Dao's governance or its operator, splits the
//! milestone's escrow by a percentage.
use crate::{
    execution::{advance, milestone, milestone_mut, payment_lines},
    project::ProjectData,
    types::*,
};
use dao::{assets, dao::Effect};
use ink::{
    codegen::Env,
    prelude::{string::String, vec::Vec},
    primitives::AccountId,
};
use rand::{rngs::StdRng, Rng, SeedableRng};
pub fn open(
    state: &mut ProjectData,
    milestone_id: Id,
    submission_id: Id,
    evidence: Option<EvidenceReference>,
    comment: Option<Id>,
    seed: [u8; 32],
    event_cursor: u64,
) -> Result<Effect> {
    require(evidence.is_some() != comment.is_some(), "invalid_contract")?;
    require(!state.project.cancelled, "project_cancelled")?;
    require(
        state.project.active_dispute_id.is_none(),
        "active_dispute_exists",
    )?;
    state.party()?;
    let revision = state
        .project
        .proposals
        .iter()
        .find(|p| p.milestones.iter().any(|m| m.milestone_id == milestone_id))
        .ok_or_else(|| String::from("milestone_not_found"))?
        .revision;
    let current = milestone(&state.project, milestone_id)?;
    require(
        current.status == Some(MilestoneStatus::ChangesRequested),
        "milestone_not_changes_requested",
    )?;
    let submission = current
        .submissions
        .last()
        .ok_or_else(|| String::from("submission_not_current"))?;
    require(
        submission.submission_id == submission_id,
        "submission_not_current",
    )?;
    require(
        matches!(
            submission.review,
            SubmissionReview::Rejected { .. } | SubmissionReview::RejectedWithComment { .. }
        ),
        "submission_not_rejected",
    )?;
    let mut id = [0; 16];
    StdRng::from_seed(seed).fill_bytes(&mut id);
    state.dao().register_dispute(id)?;
    let origin = state.env().caller();
    state.disputes.push(DisputeRecord {
        dispute_id: id,
        project_id: state.project.project_id,
        milestone_id,
        rejected_submission_id: submission_id,
        status: DisputeStatus::Open,
        opened_by: origin,
        counterparty: if origin == state.project.client {
            state.project.coordinator
        } else {
            state.project.client
        },
        opened_at: state.now(),
        evidence,
        opening_comment_id: comment,
        response: None,
        proposal_revision: revision,
        context_event_cursor: event_cursor,
    });
    let current = milestone_mut(&mut state.project, milestone_id)?;
    current.status = Some(MilestoneStatus::Disputed);
    current.frozen = true;
    state.project.active_dispute_id = Some(id);
    Ok(state.effect(25, id))
}
pub fn respond(state: &mut ProjectData, id: Id, evidence: EvidenceReference) -> Result<Effect> {
    require(!state.project.cancelled, "project_cancelled")?;
    let project = state
        .dao()
        .dispute_project(id)
        .ok_or_else(|| String::from("dispute_not_found"))?;
    require(
        project == state.project.project_id && state.project.active_dispute_id == Some(id),
        "invalid_dispute_target",
    )?;
    let origin = state.env().caller();
    let now = state.now();
    let case = state
        .disputes
        .iter_mut()
        .find(|d| d.dispute_id == id)
        .ok_or_else(|| String::from("invalid_dispute_state"))?;
    require(origin == case.counterparty, "dispute_response_forbidden")?;
    require(case.response.is_none(), "dispute_already_answered")?;
    case.response = Some(DisputeResponse {
        evidence,
        author: origin,
        occurred_at: now,
    });
    require(now >= case.opened_at, "invalid_dispute_response")?;
    Ok(state.effect(26, id))
}
/// Split `payments`, whose sum is `escrow`, by `worker_percent`: each line
/// is paid `floor(amount × worker_percent / 100)`, and `client` gets the rest
/// of `escrow`. Lines of zero are left out.
pub(crate) fn split(
    payments: &[(AccountId, u64)],
    escrow: u64,
    worker_percent: u8,
    client: AccountId,
) -> Result<Vec<(AccountId, u64)>> {
    require(worker_percent <= 100, "invalid_contract")?;
    let arithmetic = || String::from("arithmetic_or_calendar_error");
    let mut credits = Vec::new();
    let mut paid = 0u64;
    for (account, amount) in payments {
        let share = u128::from(*amount)
            .checked_mul(u128::from(worker_percent))
            .and_then(|scaled| scaled.checked_div(100))
            .and_then(|share| u64::try_from(share).ok())
            .ok_or_else(arithmetic)?;
        paid = paid.checked_add(share).ok_or_else(arithmetic)?;
        if share != 0 {
            credits.push((*account, share));
        }
    }
    let refund = escrow.checked_sub(paid).ok_or_else(arithmetic)?;
    if refund != 0 {
        credits.push((client, refund));
    }
    Ok(credits)
}
/// How long the other party has to answer a dispute before a coordinator
/// may decide it unanswered: three days.
pub(crate) const ANSWER_WINDOW_SECONDS: u64 = 3 * 24 * 60 * 60;

/// Whether the other party of a dispute opened at `opened_at` has answered,
/// or had its time to by `now`.
pub(crate) fn answered(responded: bool, opened_at: u64, now: u64) -> bool {
    responded || now >= opened_at.saturating_add(ANSWER_WINDOW_SECONDS)
}

/// The account that decides disputes: pay the worker side `worker_percent`
/// of each of the disputed milestone's payments and refund the rest of its
/// escrow to the client, then close the dispute and continue the project.
pub fn resolve(state: &mut ProjectData, id: Id, worker_percent: u8) -> Result<Effect> {
    require(!state.project.cancelled, "project_cancelled")?;
    require(
        state.project.active_dispute_id == Some(id),
        "invalid_dispute_target",
    )?;
    let decider = state.env().caller();
    let case = state
        .disputes
        .iter()
        .find(|d| d.dispute_id == id)
        .ok_or_else(|| String::from("invalid_dispute_state"))?;
    require(case.status == DisputeStatus::Open, "invalid_dispute_state")?;
    let milestone_id = case.milestone_id;
    let current = milestone(&state.project, milestone_id)?;
    require(
        current.status == Some(MilestoneStatus::Disputed),
        "invalid_milestone_state",
    )?;
    let escrow = current.definition.total()?;
    let payments = payment_lines(state.project.coordinator, current)?;
    // No one on the project may decide: its client, its coordinator and
    // every worker assigned to any of its milestones, so also everyone the
    // decision pays.
    let involved = decider == state.project.client
        || decider == state.project.coordinator
        || state
            .project
            .proposals
            .iter()
            .flat_map(|proposal| &proposal.milestones)
            .flat_map(|milestone| &milestone.assignments)
            .any(|assignment| assignment.worker == decider);
    require(!involved, "dispute_party_cannot_decide")?;
    let answered = answered(case.response.is_some(), case.opened_at, state.now());
    let credits = split(&payments, escrow, worker_percent, state.project.client)?;
    // The Dao checks the decider and records every credit; the transfers out
    // of this Project's escrow follow in the same order.
    state
        .dao()
        .settle_dispute(decider, answered, credits.clone())?;
    for (account, amount) in credits {
        assets::transfer(u128::from(amount), account)?;
    }
    let now = state.now();
    let case = state
        .disputes
        .iter_mut()
        .find(|d| d.dispute_id == id)
        .ok_or_else(|| String::from("invalid_dispute_state"))?;
    case.status = DisputeStatus::Resolved {
        worker_percent,
        decided_at: now,
        decided_by: decider,
    };
    let current = milestone_mut(&mut state.project, milestone_id)?;
    current.status = Some(MilestoneStatus::Resolved);
    current.frozen = false;
    state.project.active_dispute_id = None;
    state.project.execution_escrow = state
        .project
        .execution_escrow
        .checked_sub(escrow)
        .ok_or_else(|| String::from("arithmetic_or_calendar_error"))?;
    advance(&mut state.project, milestone_id)?;
    Ok(state.effect(38, id))
}
pub fn view(state: &ProjectData, id: Id) -> Result<(DisputeRecord, MilestoneCore)> {
    let case = state
        .disputes
        .iter()
        .find(|d| d.dispute_id == id)
        .ok_or_else(|| String::from("dispute_not_found"))?;
    Ok((
        case.clone(),
        milestone(&state.project, case.milestone_id)?.clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{answered, ANSWER_WINDOW_SECONDS};

    #[test]
    fn a_dispute_is_answered_by_a_response_or_after_three_days() {
        let opened = 1_000;
        let due = opened + ANSWER_WINDOW_SECONDS;
        assert_eq!(ANSWER_WINDOW_SECONDS, 259_200);
        assert!(!answered(false, opened, opened));
        assert!(!answered(false, opened, due - 1));
        assert!(answered(false, opened, due));
        assert!(answered(true, opened, opened));
        assert!(!answered(false, u64::MAX, u64::MAX - 1));
    }

    use super::*;
    use scale::Encode;

    fn account(byte: u8) -> AccountId {
        AccountId::from([byte; 32])
    }

    #[test]
    fn a_split_pays_each_line_its_floored_share_and_refunds_the_rest() {
        let client = account(9);
        let payments = [(account(1), 10), (account(2), 333), (account(3), 0)];
        let escrow = 343;
        assert_eq!(split(&payments, escrow, 0, client), Ok(vec![(client, 343)]));
        assert_eq!(
            split(&payments, escrow, 50, client),
            Ok(vec![(account(1), 5), (account(2), 166), (client, 172)])
        );
        assert_eq!(
            split(&payments, escrow, 33, client),
            Ok(vec![(account(1), 3), (account(2), 109), (client, 231)])
        );
        assert_eq!(
            split(&payments, escrow, 100, client),
            Ok(vec![(account(1), 10), (account(2), 333)])
        );
        for percent in 0..=100 {
            let credits = split(&payments, escrow, percent, client).unwrap();
            assert_eq!(credits.iter().map(|(_, a)| a).sum::<u64>(), escrow);
            assert!(credits.iter().all(|(_, a)| *a != 0));
        }
        assert_eq!(
            split(&payments, escrow, 101, client),
            Err(String::from("invalid_contract"))
        );
    }

    #[test]
    fn a_split_of_the_largest_amounts_is_exact() {
        let client = account(9);
        let payments = [(account(1), u64::MAX)];
        assert_eq!(
            split(&payments, u64::MAX, 99, client),
            Ok(vec![
                (account(1), 18_262_276_632_972_456_098),
                (client, 184_467_440_737_095_517)
            ])
        );
        // A line larger than the escrow can only come from inconsistent
        // terms; it fails rather than underflow.
        assert!(split(&payments, 1, 100, client).is_err());
    }

    #[test]
    fn stored_statuses_keep_their_encoding() {
        assert_eq!(DisputeStatus::Open.encode(), vec![0]);
        let statuses = [
            MilestoneStatus::NotStarted,
            MilestoneStatus::InProgress,
            MilestoneStatus::CompletionRequested,
            MilestoneStatus::Completed,
            MilestoneStatus::Disputed,
            MilestoneStatus::ChangesRequested,
            MilestoneStatus::Resolved,
        ];
        for (index, status) in statuses.iter().enumerate() {
            assert_eq!(status.encode(), vec![u8::try_from(index).unwrap()]);
        }
    }
}

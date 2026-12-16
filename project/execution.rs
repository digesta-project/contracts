//! Project-owned execution rules. Every external effect shares the parent transaction.
use crate::{project::ProjectData, types::*};
use dao::{
    assets,
    dao::{Effect, SettlementVote, WorkerMode},
    matching,
    reputation::{Contribution, VoteKind},
};
use ink::{
    codegen::Env,
    prelude::{
        collections::{BTreeMap, BTreeSet},
        string::String,
        vec::Vec,
    },
    primitives::AccountId,
};
use rand::{rngs::StdRng, Rng, SeedableRng};
fn arithmetic() -> String {
    String::from("arithmetic_or_calendar_error")
}
fn bump(revision: &mut u64) -> Result<()> {
    *revision = revision
        .checked_add(1)
        .ok_or_else(|| String::from("revision_exhausted"))?;
    Ok(())
}
pub(crate) fn milestone(project: &ProjectCore, id: Id) -> Result<&MilestoneCore> {
    project
        .proposals
        .iter()
        .flat_map(|p| &p.milestones)
        .find(|m| m.milestone_id == id)
        .ok_or_else(|| String::from("milestone_not_found"))
}
pub(crate) fn milestone_mut(project: &mut ProjectCore, id: Id) -> Result<&mut MilestoneCore> {
    project
        .proposals
        .iter_mut()
        .flat_map(|p| &mut p.milestones)
        .find(|m| m.milestone_id == id)
        .ok_or_else(|| String::from("milestone_not_found"))
}
fn pending(milestone: &MilestoneCore, id: Id) -> Result<()> {
    let current = milestone
        .submissions
        .last()
        .ok_or_else(|| String::from("submission_not_current"))?;
    require(current.submission_id == id, "submission_not_current")?;
    require(
        current.review == SubmissionReview::PendingReview,
        "submission_not_pending",
    )
}
fn current_mut(milestone: &mut MilestoneCore) -> Result<&mut CompletionSubmission> {
    milestone
        .submissions
        .last_mut()
        .ok_or_else(|| String::from("submission_not_current"))
}
/// Pay `amount` of the Project's payment asset to `account` out of its
/// escrow. An account that holds none of the asset is first given the
/// minimum by the Dao when `amount` is below it, since the chain refuses to
/// open an account with less.
pub(crate) fn pay(state: &ProjectData, account: AccountId, amount: u64) -> Result<()> {
    let payment = state
        .project
        .payment
        .ok_or_else(|| String::from("invalid_project_state"))?;
    let amount = u128::from(amount);
    if amount == 0 {
        return Ok(());
    }
    if amount < payment.minimum && assets::balance(payment.asset, account)? == 0 {
        state.dao().provide_minimum(payment, account)?;
    }
    assets::transfer(payment.asset, amount, account)
}

pub fn approve(
    state: &mut ProjectData,
    proposal_id: Id,
    expected_revision: u64,
    seed: [u8; 32],
) -> Result<Effect> {
    state.guard()?;
    state.client()?;
    require(
        state.project.planning.status == PlanningStatus::Completed
            && !state.project.planning.frozen,
        "planning_not_accepted",
    )?;
    require(
        !state
            .project
            .proposals
            .iter()
            .any(|p| p.status == ProposalStatus::Approved),
        "execution_already_approved",
    )?;
    let index = state.proposal_index(proposal_id)?;
    let mut proposal = state.project.proposals[index].clone();
    require(proposal.revision == expected_revision, "revision_conflict")?;
    require(
        proposal.status == ProposalStatus::PendingApproval,
        "proposal_not_pending",
    )?;
    let total = proposal.milestones.iter().try_fold(0u64, |sum, m| {
        sum.checked_add(m.definition.total()?)
            .ok_or_else(arithmetic)
    })?;
    let milestones = proposal
        .milestones
        .iter()
        .map(|m| matching::Milestone {
            id: m.milestone_id,
            window: m.definition.window,
            coordinator_minutes: m.definition.coordinator_minutes,
            requirements: m
                .definition
                .requirements
                .iter()
                .map(|r| matching::Requirement {
                    key: r.key,
                    role_id: r.role_id,
                    skill_ids: r.skill_ids.clone(),
                    minutes: r.minutes,
                })
                .collect(),
        })
        .collect();
    // The Dao reserves the team and names the asset; a refusal below
    // reverts the reservation.
    let (teams, payment) = state.dao().assign_project_team(
        state.project.client,
        state.project.coordinator,
        milestones,
        seed,
    )?;
    // The client calls the Project, so the extension's deposit takes the
    // escrow from the client. It keeps the minimum in the client's account.
    require(
        total == 0
            || payment.affords(
                assets::balance(payment.asset, state.project.client)?,
                u128::from(total),
            ),
        "insufficient_balance",
    )?;
    assets::deposit(payment.asset, u128::from(total))?;
    state.project.payment = Some(payment);
    for (position, milestone) in proposal.milestones.iter_mut().enumerate() {
        let assignments = teams
            .get(position)
            .ok_or_else(|| String::from("invalid_assignment_state"))?;
        milestone.assignments = assignments
            .iter()
            .map(|(key, worker)| AssignmentView {
                requirement_key: *key,
                worker: *worker,
            })
            .collect();
        milestone.status = Some(if position == 0 {
            MilestoneStatus::InProgress
        } else {
            MilestoneStatus::NotStarted
        });
    }
    proposal.status = ProposalStatus::Approved;
    bump(&mut proposal.revision)?;
    state.project.proposals[index] = proposal;
    state.project.execution_escrow = total;
    Ok(state.effect(15, proposal_id))
}
pub fn submit(
    state: &mut ProjectData,
    milestone_id: Id,
    deliverable: Option<EvidenceReference>,
    ratings: Option<Vec<WorkerRating>>,
    seed: [u8; 32],
) -> Result<Effect> {
    if let Some(votes) = &ratings {
        require(
            votes.iter().all(|r| (1..=5).contains(&r.score))
                && unique(&votes.iter().map(|r| r.worker).collect::<Vec<_>>()),
            "invalid_contract",
        )?;
    }
    state.guard()?;
    state.coordinator()?;
    let origin = state.env().caller();
    let now = state.now();
    let milestone = milestone_mut(&mut state.project, milestone_id)?;
    require(
        matches!(
            milestone.status,
            Some(MilestoneStatus::InProgress | MilestoneStatus::ChangesRequested)
        ) && !milestone.frozen,
        "invalid_milestone_state",
    )?;
    let ratings_required = ratings.is_some();
    let ratings = ratings.unwrap_or_default();
    let assigned: BTreeSet<_> = milestone.assignments.iter().map(|a| a.worker).collect();
    let rated: BTreeSet<_> = ratings.iter().map(|r| r.worker).collect();
    require(
        !ratings_required || (assigned == rated && rated.len() == ratings.len()),
        "worker_ratings_mismatch",
    )?;
    let version = u64::try_from(milestone.submissions.len())
        .map_err(|_| String::from("provider_unavailable"))?
        .checked_add(1)
        .ok_or_else(|| String::from("provider_unavailable"))?;
    let mut id = [0; 16];
    StdRng::from_seed(seed).fill_bytes(&mut id);
    milestone.submissions.push(CompletionSubmission {
        submission_id: id,
        version,
        deliverable,
        submitted_by: origin,
        submitted_at: now,
        worker_ratings: ratings.clone(),
        review: SubmissionReview::PendingReview,
    });
    milestone.worker_ratings = ratings;
    milestone.status = Some(MilestoneStatus::CompletionRequested);
    // The Dao lists a project's submissions in the order of its milestones
    // by appending each new one: a milestone starts when the one before it
    // is complete, so no later milestone has a submission yet.
    let last = state
        .project
        .proposals
        .iter()
        .flat_map(|p| &p.milestones)
        .flat_map(|m| &m.submissions)
        .last();
    require(
        last.map(|s| s.submission_id) == Some(id),
        "invalid_submission_state",
    )?;
    state.dao().record_submission(id)?;
    Ok(state.effect(22, id))
}
pub fn reject(
    state: &mut ProjectData,
    milestone_id: Id,
    submission_id: Id,
    reason: Option<EvidenceReference>,
    comment: Option<Id>,
) -> Result<Effect> {
    state.guard()?;
    state.client()?;
    let origin = state.env().caller();
    let now = state.now();
    let milestone = milestone_mut(&mut state.project, milestone_id)?;
    require(
        milestone.status == Some(MilestoneStatus::CompletionRequested) && !milestone.frozen,
        "invalid_milestone_state",
    )?;
    pending(milestone, submission_id)?;
    current_mut(milestone)?.review = match (reason, comment) {
        (Some(reason), None) => SubmissionReview::Rejected {
            reason,
            reviewed_by: origin,
            reviewed_at: now,
        },
        (None, Some(comment_id)) => SubmissionReview::RejectedWithComment {
            comment_id,
            reviewed_by: origin,
            reviewed_at: now,
        },
        _ => return Err(String::from("invalid_contract")),
    };
    milestone.status = Some(MilestoneStatus::ChangesRequested);
    require(
        now >= current_mut(milestone)?.submitted_at,
        "invalid_review_state",
    )?;
    Ok(state.effect(24, submission_id))
}
/// What a milestone's settlement pays, in order: the coordinator's fee, then
/// each requirement's budget to its assigned worker.
pub(crate) fn payment_lines(
    coordinator: AccountId,
    milestone: &MilestoneCore,
) -> Result<Vec<(AccountId, u64)>> {
    let mut payments = ink::prelude::vec![(coordinator, milestone.definition.coordinator_fee)];
    for requirement in &milestone.definition.requirements {
        let assignment = milestone
            .assignments
            .iter()
            .find(|a| a.requirement_key == requirement.key)
            .ok_or_else(|| String::from("invalid_assignment_state"))?;
        payments.push((assignment.worker, requirement.budget));
    }
    Ok(payments)
}
/// Start the milestone after `milestone_id` in its approved proposal, or
/// complete the project if it was the last one.
pub(crate) fn advance(project: &mut ProjectCore, milestone_id: Id) -> Result<()> {
    let proposal = project
        .proposals
        .iter_mut()
        .find(|p| {
            p.status == ProposalStatus::Approved
                && p.milestones.iter().any(|m| m.milestone_id == milestone_id)
        })
        .ok_or_else(|| String::from("invalid_project_state"))?;
    let index = proposal
        .milestones
        .iter()
        .position(|m| m.milestone_id == milestone_id)
        .ok_or_else(|| String::from("invalid_project_state"))?;
    if let Some(next) = index
        .checked_add(1)
        .and_then(|position| proposal.milestones.get_mut(position))
    {
        require(
            next.status == Some(MilestoneStatus::NotStarted),
            "invalid_milestone_state",
        )?;
        next.status = Some(MilestoneStatus::InProgress);
    } else {
        project.completed = true;
    }
    Ok(())
}
pub fn accept(
    state: &mut ProjectData,
    milestone_id: Id,
    submission_id: Id,
    ratings: Option<(u8, TeamRating)>,
) -> Result<Effect> {
    if let Some((coordinator, team)) = &ratings {
        require((1..=5).contains(coordinator), "invalid_contract")?;
        if let TeamRating::Client(score) = team {
            require((1..=5).contains(score), "invalid_contract")?;
        }
    }
    state.guard()?;
    state.client()?;
    let current = milestone(&state.project, milestone_id)?.clone();
    require(
        current.status == Some(MilestoneStatus::CompletionRequested) && !current.frozen,
        "invalid_milestone_state",
    )?;
    pending(&current, submission_id)?;
    let mut votes = Vec::new();
    if let Some((coordinator, team)) = ratings {
        votes.push(SettlementVote {
            account: state.project.coordinator,
            mode: WorkerMode::Coordinator,
            stars: coordinator,
            client_stars: None,
            minutes: current.definition.coordinator_minutes,
        });
        for requirement in &current.definition.requirements {
            let assigned = current
                .assignments
                .iter()
                .find(|a| a.requirement_key == requirement.key)
                .ok_or_else(|| String::from("invalid_assignment_state"))?;
            let rating = current
                .worker_ratings
                .iter()
                .find(|r| r.worker == assigned.worker)
                .ok_or_else(|| String::from("provider_unavailable"))?;
            votes.push(SettlementVote {
                account: assigned.worker,
                mode: WorkerMode::Worker,
                stars: rating.score,
                client_stars: match team {
                    TeamRating::Client(score) => Some(score),
                    TeamRating::DelegateToCoordinator => None,
                },
                minutes: requirement.minutes,
            });
        }
    }
    let total = current.definition.total()?;
    let payments = payment_lines(state.project.coordinator, &current)?;
    // The Dao applies the ratings; the payments leave this Project's escrow.
    state.dao().settle_milestone(votes)?;
    for (account, amount) in payments {
        pay(state, account, amount)?;
    }
    let origin = state.env().caller();
    let now = state.now();
    let current = milestone_mut(&mut state.project, milestone_id)?;
    current_mut(current)?.review = SubmissionReview::Accepted {
        reviewed_by: origin,
        reviewed_at: now,
    };
    current.status = Some(MilestoneStatus::Completed);
    state.project.execution_escrow = state
        .project
        .execution_escrow
        .checked_sub(total)
        .ok_or_else(arithmetic)?;
    advance(&mut state.project, milestone_id)?;
    require(
        now >= milestone(&state.project, milestone_id)?
            .submissions
            .last()
            .ok_or_else(|| String::from("invalid_submission_state"))?
            .submitted_at,
        "invalid_review_state",
    )?;
    Ok(state.effect(23, milestone_id))
}
pub fn evaluate(state: &mut ProjectData, ratings: Vec<AccountRating>) -> Result<Effect> {
    require(
        ratings.iter().all(|r| (1..=5).contains(&r.score))
            && unique(&ratings.iter().map(|r| r.account).collect::<Vec<_>>()),
        "invalid_contract",
    )?;
    state.guard()?;
    require(
        state.project.completed
            && !state.project.cancelled
            && state.project.active_dispute_id.is_none(),
        "project_not_completed",
    )?;
    let origin = state.env().caller();
    require(
        !state.project.evaluations.iter().any(|e| e.author == origin),
        "project_already_evaluated",
    )?;
    let mut minutes: BTreeMap<AccountId, u32> = BTreeMap::new();
    let mut coordinator_minutes = 0u32;
    for milestone in state
        .project
        .proposals
        .iter()
        .filter(|p| p.status == ProposalStatus::Approved)
        .flat_map(|p| &p.milestones)
    {
        coordinator_minutes = coordinator_minutes
            .checked_add(milestone.definition.coordinator_minutes)
            .ok_or_else(arithmetic)?;
        for requirement in &milestone.definition.requirements {
            let worker = milestone
                .assignments
                .iter()
                .find(|a| a.requirement_key == requirement.key)
                .ok_or_else(|| String::from("invalid_assignment_state"))?
                .worker;
            let prior = minutes.entry(worker).or_default();
            *prior = prior
                .checked_add(requirement.minutes)
                .ok_or_else(arithmetic)?;
        }
    }
    let coordinator = state.project.coordinator;
    let mut expected = if origin == coordinator {
        minutes.keys().copied().collect::<BTreeSet<_>>()
    } else {
        require(
            origin == state.project.client || minutes.contains_key(&origin),
            "project_participant_required",
        )?;
        BTreeSet::new()
    };
    expected.insert(if origin == coordinator {
        state.project.client
    } else {
        coordinator
    });
    expected.remove(&origin);
    let actual: BTreeSet<_> = ratings.iter().map(|r| r.account).collect();
    require(
        expected == actual && actual.len() == ratings.len(),
        "evaluation_participants_mismatch",
    )?;
    let mut votes = Vec::new();
    if origin != coordinator {
        let stars = ratings
            .iter()
            .find(|r| r.account == coordinator)
            .ok_or_else(|| String::from("provider_unavailable"))?
            .score;
        votes.push(Contribution {
            account: coordinator,
            kind: if origin == state.project.client {
                VoteKind::ClientToCoordinator
            } else {
                VoteKind::WorkerToCoordinator
            },
            stars,
            minutes: coordinator_minutes,
        });
    } else {
        for (worker, minutes) in minutes {
            if worker == coordinator {
                continue;
            }
            let stars = ratings
                .iter()
                .find(|r| r.account == worker)
                .ok_or_else(|| String::from("provider_unavailable"))?
                .score;
            votes.push(Contribution {
                account: worker,
                kind: VoteKind::CoordinatorToWorker,
                stars,
                minutes,
            });
        }
    }
    state
        .dao()
        .apply_reputation(state.project.project_id, origin, votes)?;
    state.project.evaluations.push(ProjectEvaluation {
        author: origin,
        submitted_at: state.now(),
        ratings,
    });
    Ok(state.effect(36, state.project.project_id))
}

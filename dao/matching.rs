//! Coordinator and team assignment policy, executed atomically with reservations.
//!
//! Coordinators need eligibility, Coordinator mode and current-week capacity.
//! Team slots require every requested skill, Worker mode and enough capacity;
//! roles are descriptive, and client/coordinator cannot fill worker slots.
//! Prefer workers from earlier milestones, then highest reputation, then seeded
//! tie-breaking. Requirements keep their declared order and use distinct workers
//! within a milestone. One RNG stream covers the entire team assignment.
//!
//! This is the source entry point for DAO-specific assignment changes. Reputation
//! weights are configured separately through Dao's authorized score policy;
//! changing this algorithm still requires a reviewed contract-code change.
use crate::assets::PaymentAsset;
use crate::calendar::{ReservationView, Week, WeekWindow};
use crate::members::{Members, WorkerRecord};
use crate::{
    dao::{require, Dao, Id, Result, WorkerMode},
    indices,
    read_cache::ReadCache,
    reputation,
};
use core::cmp::Ordering;
use ink::codegen::Env as _;
use ink::{
    prelude::{collections::BTreeSet, string::String, vec::Vec},
    primitives::AccountId,
};
use rand::{rngs::StdRng, Rng, RngExt, SeedableRng};

#[derive(Debug, Clone, scale::Encode, scale::Decode)]
#[cfg_attr(
    feature = "std",
    derive(scale_info::TypeInfo, ink::storage::traits::StorageLayout)
)]
pub struct Requirement {
    pub key: u32,
    pub role_id: u32,
    pub skill_ids: Vec<u32>,
    pub minutes: u32,
}
#[derive(Debug, Clone, scale::Encode, scale::Decode)]
#[cfg_attr(
    feature = "std",
    derive(scale_info::TypeInfo, ink::storage::traits::StorageLayout)
)]
pub struct Milestone {
    pub id: [u8; 16],
    pub window: WeekWindow,
    pub coordinator_minutes: u32,
    pub requirements: Vec<Requirement>,
}

/// The members as one selection reads them: each worker record and skill
/// index comes from storage once and from memory afterwards. It borrows the
/// members, so they cannot change while it lives.
struct MemberCache<'a> {
    members: &'a Members,
    workers: ReadCache<AccountId, WorkerRecord>,
    skill_holder_counts: ReadCache<u32, u32>,
    skill_holders: ReadCache<u32, Vec<AccountId>>,
    /// Whether an account holds a skill, for skills whose index is not read.
    has_skill: ReadCache<(u32, AccountId), bool>,
}

impl<'a> MemberCache<'a> {
    fn new(members: &'a Members) -> Self {
        Self {
            members,
            workers: ReadCache::default(),
            skill_holder_counts: ReadCache::default(),
            skill_holders: ReadCache::default(),
            has_skill: ReadCache::default(),
        }
    }

    fn worker(&mut self, account: AccountId) -> Result<&WorkerRecord> {
        let members = self.members;
        let worker = self
            .workers
            .get_or_try_insert_with(account, || members.worker(account))?;
        Ok(worker)
    }

    fn skill_holder_count(&mut self, skill: u32) -> u32 {
        let members = self.members;
        *self
            .skill_holder_counts
            .get_or_insert_with(skill, || members.skill_counts.get(skill).unwrap_or(0))
    }

    /// The accounts indexed under `skill`, in index order.
    fn skill_holders(&mut self, skill: u32) -> Result<&[AccountId]> {
        let count = self.skill_holder_count(skill);
        let members = self.members;
        let holders = self
            .skill_holders
            .get_or_try_insert_with(skill, || -> Result<_> {
                // A loop on purpose, here and below: `collect` into a `Result`
                // or a set pulls sorting code into the contract.
                let mut holders = Vec::new();
                for position in 0..count {
                    holders.push(
                        members
                            .skill_members
                            .get((skill, position))
                            .ok_or_else(|| String::from("invalid_worker_state"))?,
                    );
                }
                Ok(holders)
            })?;
        Ok(holders)
    }

    /// Whether `account` holds `skill`: from the skill's index if this
    /// selection has read it whole, and from one storage entry otherwise.
    fn has_skill(&mut self, account: AccountId, skill: u32) -> bool {
        if let Some(holders) = self.skill_holders.get(&skill) {
            return holders.contains(&account);
        }
        let members = self.members;
        *self.has_skill.get_or_insert_with((skill, account), || {
            members.skill_positions.contains((skill, account))
        })
    }

    /// The accounts that hold every one of `skills`, in account order. Reads
    /// the index of the skill with the fewest holders and checks each of its
    /// accounts for the others.
    fn accounts_with_all(&mut self, skills: &[u32]) -> Result<BTreeSet<AccountId>> {
        let rarest = skills
            .iter()
            .copied()
            .min_by_key(|skill| self.skill_holder_count(*skill))
            .ok_or_else(|| String::from("missing_skills"))?;
        let mut accounts = BTreeSet::new();
        for account in self.skill_holders(rarest)?.to_vec() {
            if skills.iter().all(|skill| self.has_skill(account, *skill)) {
                accounts.insert(account);
            }
        }
        Ok(accounts)
    }

    /// The best-rated of `candidates` in `mode`, drawing among equals.
    fn pick_best(
        &mut self,
        candidates: &[AccountId],
        mode: WorkerMode,
        rng: &mut StdRng,
    ) -> Result<AccountId> {
        let mut winners = Vec::new();
        let mut best = None;
        for account in candidates {
            let worker = self.worker(*account)?;
            let score = if mode == WorkerMode::Worker {
                &worker.worker_score
            } else {
                &worker.coordinator_score
            };
            let order = best.as_ref().map_or(Ordering::Greater, |current| {
                reputation::compare(score, current)
            });
            if order == Ordering::Greater {
                winners.clear();
                best = Some(score.clone());
            }
            if order != Ordering::Less {
                winners.push(*account);
            }
        }
        require(!winners.is_empty(), "no_available_candidate")?;
        // rand 0.10's usize sampler uses u32 for these ranges on both native
        // and WASM. A sole winner consumes no entropy, matching the reference.
        let index = if winners.len() == 1 {
            0
        } else {
            rng.random_range(0..winners.len())
        };
        Ok(winners[index])
    }
}

impl Dao {
    pub(crate) fn coordinator_selection(
        &self,
        client: AccountId,
        week: Week,
        seed: [u8; 32],
    ) -> Result<(AccountId, Id)> {
        let mut members = MemberCache::new(&self.members);
        let mut candidates = Vec::new();
        for account in indices::values(&self.members.coordinators) {
            let worker = members.worker(account)?;
            if worker.mode == WorkerMode::Coordinator
                && worker.coordinator_eligible
                && account != client
                && self.calendars.available(account, week)? != 0
            {
                candidates.push(account);
            }
        }
        let mut rng = StdRng::from_seed(seed);
        let chosen = members.pick_best(&candidates, WorkerMode::Coordinator, &mut rng)?;
        let mut id = [0; 16];
        rng.fill_bytes(&mut id);
        Ok((chosen, id))
    }
}

/// Controller hook, also used by explicit assignment fixtures.
pub(crate) fn assign_team(
    dao: &mut Dao,
    project_id: Id,
    client: AccountId,
    coordinator: AccountId,
    milestones: Vec<Milestone>,
    seed: [u8; 32],
) -> Result<Vec<Vec<(u32, AccountId)>>> {
    dao.project_controller()?;
    select_team(dao, project_id, client, coordinator, milestones, seed)
}

/// Select and reserve the team of the calling Project, and give the Project
/// the minimum of the payment asset it is approved with.
pub(crate) fn assign_project_team(
    dao: &mut Dao,
    client: AccountId,
    coordinator: AccountId,
    milestones: Vec<Milestone>,
    seed: [u8; 32],
) -> Result<(crate::dao::Teams, PaymentAsset)> {
    let project_id = dao.calling_project()?;
    let payment =
        crate::payments::payment_asset(dao).ok_or_else(|| String::from("payment_asset_missing"))?;
    let teams = select_team(dao, project_id, client, coordinator, milestones, seed)?;
    crate::payments::provide(payment, dao.env().caller())?;
    Ok((teams, payment))
}

/// All milestones share one RNG and transaction. Returning Err reverts
/// every nested Calendar reservation, including earlier slots/milestones.
fn select_team(
    dao: &mut Dao,
    project_id: Id,
    client: AccountId,
    coordinator: AccountId,
    milestones: Vec<Milestone>,
    seed: [u8; 32],
) -> Result<Vec<Vec<(u32, AccountId)>>> {
    let mut members = MemberCache::new(&dao.members);
    let mut rng = StdRng::from_seed(seed);
    dao.calendars.with_cache(|calendars| {
        let mut earlier = BTreeSet::new();
        let mut result = Vec::new();
        for milestone in milestones {
            let reference = ReservationView {
                project_id,
                milestone_id: Some(milestone.id),
                requirement_key: None,
                week: milestone.window.start(),
                minutes: 0,
            };
            calendars.reserve(
                coordinator,
                milestone.window,
                milestone.coordinator_minutes,
                reference.clone(),
            )?;
            let mut used = BTreeSet::from([client, coordinator]);
            let mut assignments = Vec::new();
            for Requirement {
                key,
                skill_ids,
                minutes,
                ..
            } in milestone.requirements
            {
                let mut available = Vec::new();
                for account in members.accounts_with_all(&skill_ids)? {
                    if used.contains(&account)
                        || members.worker(account)?.mode != WorkerMode::Worker
                    {
                        continue;
                    }
                    match calendars.allocation(account, milestone.window, minutes) {
                        Ok(_) => available.push(account),
                        Err(code) if code == "insufficient_capacity" => {}
                        Err(code) => return Err(code),
                    }
                }
                let previous: Vec<_> = available
                    .iter()
                    .copied()
                    .filter(|account| earlier.contains(account))
                    .collect();
                let chosen = members.pick_best(
                    if previous.is_empty() {
                        &available
                    } else {
                        &previous
                    },
                    WorkerMode::Worker,
                    &mut rng,
                )?;
                calendars.reserve(
                    chosen,
                    milestone.window,
                    minutes,
                    ReservationView {
                        requirement_key: Some(key),
                        ..reference.clone()
                    },
                )?;
                assignments.push((key, chosen));
                used.insert(chosen);
            }
            earlier.extend(assignments.iter().map(|(_, account)| *account));
            result.push(assignments);
        }
        Ok(result)
    })
}

/// Used by the Project factory. Captured entropy derives the same ID
/// after any tied coordinator selection, without a second host RNG.
pub(crate) fn select_coordinator(
    dao: &Dao,
    client: AccountId,
    week: Week,
    seed: [u8; 32],
) -> Result<(AccountId, Id)> {
    dao.project_controller()?;
    dao.coordinator_selection(client, week, seed)
}

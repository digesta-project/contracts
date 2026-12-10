//! DAO authorities and configurable policies.
use crate::dao::*;
use crate::reputation::ScorePolicy;
use ink::codegen::Env as _;
use ink::prelude::vec::Vec;
use ink::primitives::AccountId;
use ink::storage::{traits::ManualKey, Lazy};

#[ink::storage_item]
#[derive(Debug)]
pub(crate) struct Config {
    pub(crate) root: AccountId,
    pub(crate) reservation_controller: AccountId,
    pub(crate) reference_controller: AccountId,
    pub(crate) score_policy: ScorePolicy,
    pub(crate) compensation_percent: u8,
    /// The account that decides disputes. Until it is set, the operator does.
    pub(crate) governance: Lazy<AccountId, ManualKey<58>>,
}

impl Dao {
    pub(crate) fn root(&self) -> Result<()> {
        require(
            self.env().caller() == self.config.root,
            "system_origin_required",
        )
    }
}

/// The account that decides disputes: governance once set, the operator
/// before.
pub(crate) fn dispute_resolver(dao: &Dao) -> AccountId {
    dao.config.governance.get().unwrap_or(dao.config.root)
}

/// Make `account` the governance. The operator may set it once; after that,
/// only governance may change it. An account that cannot call, the zero
/// account or this Dao, is refused, because nothing could replace it.
pub(crate) fn set_governance(dao: &mut Dao, account: AccountId) -> Result<()> {
    require(
        dao.env().caller() == dispute_resolver(dao),
        "system_origin_required",
    )?;
    require(
        account != AccountId::from([0; 32]) && account != dao.env().account_id(),
        "invalid_contract",
    )?;
    dao.config.governance.set(&account);
    Ok(())
}

/// Record the payments of a dispute's decision for the calling Project:
/// `decider` must be the account that decides disputes or a coordinator, and
/// each credit is recorded in order. The Project refuses a decider the
/// decision pays, which excludes the project's own coordinator, and performs
/// the asset transfers.
pub(crate) fn settle_dispute(
    dao: &mut Dao,
    decider: AccountId,
    credits: Vec<(AccountId, u64)>,
) -> Result<()> {
    dao.calling_project()?;
    let coordinator = dao
        .members
        .workers
        .get(decider)
        .is_some_and(|worker| worker.mode == WorkerMode::Coordinator);
    require(
        coordinator || decider == dispute_resolver(dao),
        "dispute_resolver_required",
    )?;
    for (account, amount) in credits {
        dao.bank.credit(account, amount)?;
    }
    Ok(())
}

pub(crate) fn compensation_policy(dao: &Dao) -> u8 {
    dao.config.compensation_percent
}

pub(crate) fn set_compensation_policy(dao: &mut Dao, percent: u8) -> Result<Effect> {
    dao.root()?;
    require(percent <= 100, "invalid_contract")?;
    dao.config.compensation_percent = percent;
    Ok(Effect::new(37, None, dao.env().caller()))
}

pub(crate) fn score_policy(dao: &Dao) -> ScorePolicy {
    dao.config.score_policy
}

pub(crate) fn set_score_policy(dao: &mut Dao, policy: ScorePolicy) -> Result<Effect> {
    dao.root()?;
    dao.config.score_policy = policy;
    Ok(Effect::new(5, None, dao.env().caller()))
}

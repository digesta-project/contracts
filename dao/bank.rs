//! Money is the payment asset each account holds: Dao keeps no balances.
//! Dao gives each Project the asset's minimum, so that transfers out of its
//! escrow never close the Project's account.
use crate::assets;
use crate::dao::Dao;
use ink::codegen::Env as _;
use ink::prelude::string::String;
use ink::primitives::AccountId;

type Result<T> = core::result::Result<T, String>;

fn require(condition: bool, code: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(String::from(code))
    }
}

#[ink::storage_item]
#[derive(Default, Debug)]
pub struct Bank {
    enabled: bool,
}

impl Bank {
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn configure(&mut self) -> Result<()> {
        require(!self.enabled, "money_configuration_fixed")?;
        self.enabled = true;
        Ok(())
    }
}

/// Give `project` the asset's minimum unless it already holds some.
pub(crate) fn provision(project: AccountId) -> Result<()> {
    if assets::balance(project)? == 0 {
        assets::transfer(1, project)?;
    }
    Ok(())
}

pub(crate) fn configure_accounting(dao: &mut Dao) -> Result<()> {
    dao.root()?;
    require(dao.projects.project_code.is_some(), "project_code_missing")?;
    require(
        assets::balance(dao.env().account_id())? > 1,
        "invalid_asset_state",
    )?;
    dao.bank.configure()?;
    for (_, address) in dao.projects() {
        provision(address)?;
    }
    Ok(())
}

pub(crate) fn accounting_enabled(dao: &Dao) -> bool {
    dao.bank.enabled()
}

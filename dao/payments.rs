//! Money is the payment asset each account holds: Dao keeps no balances. The
//! Dao chooses the asset, and gives the asset's minimum to accounts the
//! Projects pay, so that a payment never fails for an account that holds none.
use crate::assets::{self, AssetId, PaymentAsset};
use crate::dao::{require, Dao, Result};
use ink::codegen::Env as _;
use ink::primitives::AccountId;

/// Root: pay new Projects in `asset`, keeping `minimum` of it in each
/// account. Approved Projects keep paying in the asset they were approved
/// with. The Dao must hold more than `minimum` of `asset`.
pub(crate) fn set_payment_asset(dao: &mut Dao, asset: AssetId, minimum: u128) -> Result<()> {
    dao.root()?;
    require(minimum > 0, "invalid_payment_asset")?;
    require(
        assets::balance(asset, dao.env().account_id())? > minimum,
        "payment_minimum_unavailable",
    )?;
    dao.config.payment.set(&PaymentAsset { asset, minimum });
    Ok(())
}

pub(crate) fn payment_asset(dao: &Dao) -> Option<PaymentAsset> {
    dao.config.payment.get()
}

/// Give `account` the minimum of `payment` unless it holds some.
pub(crate) fn provide(payment: PaymentAsset, account: AccountId) -> Result<()> {
    if assets::balance(payment.asset, account)? == 0 {
        assets::transfer(payment.asset, payment.minimum, account)
            .map_err(|_| ink::prelude::string::String::from("payment_minimum_unavailable"))?;
    }
    Ok(())
}

/// Registered-Project hook: give `account`, which the calling Project is
/// about to pay less than the minimum, the minimum of the Project's asset.
pub(crate) fn provide_minimum(dao: &Dao, payment: PaymentAsset, account: AccountId) -> Result<()> {
    dao.calling_project()?;
    provide(payment, account)
}

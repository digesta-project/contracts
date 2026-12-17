//! Kreivo extension 0, functions 0/1/2, on any asset of Kreivo's Assets
//! pallet. A deposit or transfer keeps the paying account alive (Preserve):
//! the asset's minimum stays.
#[cfg(feature = "std")]
use ink::storage::traits::StorageLayout;
use ink::{
    env::chain_extension::{ChainExtensionMethod, FromStatusCode},
    prelude::string::String,
    primitives::AccountId,
};
type Result<T> = core::result::Result<T, String>;

/// Kreivo's `FungibleAssetLocation`, in the same SCALE encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
#[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
#[allow(
    clippy::cast_possible_truncation,
    reason = "Three fixed SCALE variants."
)]
pub enum AssetId {
    #[codec(index = 0)]
    Here(u32),
    #[codec(index = 1)]
    Sibling(Para),
    #[codec(index = 2)]
    External {
        network: NetworkId,
        child: Option<Para>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
#[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
pub struct Para {
    pub id: u16,
    pub pallet: u8,
    pub index: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
#[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
#[allow(
    clippy::cast_possible_truncation,
    reason = "Three fixed SCALE variants."
)]
pub enum NetworkId {
    #[codec(index = 0)]
    Polkadot,
    #[codec(index = 1)]
    Kusama,
    #[codec(index = 2)]
    Ethereum { chain_id: u64 },
}

/// The asset money is paid in, and the amount of it an account keeps: at
/// least the asset's `min_balance`, which a contract cannot read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, scale::Encode, scale::Decode)]
#[cfg_attr(feature = "std", derive(scale_info::TypeInfo, StorageLayout))]
pub struct PaymentAsset {
    pub asset: AssetId,
    pub minimum: u128,
}

impl PaymentAsset {
    /// Whether `balance` pays `amount` and keeps the minimum.
    pub fn affords(&self, balance: u128, amount: u128) -> bool {
        amount
            .checked_add(self.minimum)
            .is_some_and(|needed| balance >= needed)
    }
}

struct Status;
impl FromStatusCode for Status {
    fn from_status_code(code: u32) -> core::result::Result<(), Self> {
        if code == 0 {
            Ok(())
        } else {
            Err(Self)
        }
    }
}
pub fn balance(asset: AssetId, account: AccountId) -> Result<u128> {
    ChainExtensionMethod::build(0)
        .input::<(AssetId, AccountId)>()
        .output::<u128, false>()
        .handle_error_code::<Status>()
        .call(&(asset, account))
        .map_err(|_| String::from("asset_transfer_failed"))
}
/// Moving nothing does nothing: the chain refuses a transfer that would leave
/// a new account below the asset's minimum, even of zero.
pub fn deposit(asset: AssetId, amount: u128) -> Result<()> {
    if amount == 0 {
        return Ok(());
    }
    let moved = ChainExtensionMethod::build(1)
        .input::<(AssetId, u128)>()
        .output::<u128, false>()
        .handle_error_code::<Status>()
        .call(&(asset, amount))
        .map_err(|_| String::from("asset_transfer_failed"))?;
    exact(moved, amount)
}
pub fn transfer(asset: AssetId, amount: u128, beneficiary: AccountId) -> Result<()> {
    if amount == 0 {
        return Ok(());
    }
    let moved = ChainExtensionMethod::build(2)
        .input::<(AssetId, u128, AccountId)>()
        .output::<u128, false>()
        .handle_error_code::<Status>()
        .call(&(asset, amount, beneficiary))
        .map_err(|_| String::from("asset_transfer_failed"))?;
    exact(moved, amount)
}
fn exact(moved: u128, expected: u128) -> Result<()> {
    if moved == expected {
        Ok(())
    } else {
        Err(String::from("asset_transfer_failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scale::Encode;

    /// The encoding Kreivo's extension decodes.
    #[test]
    fn asset_ids_encode_as_kreivos_locations() {
        assert_eq!(AssetId::Here(1).encode(), [0, 1, 0, 0, 0]);
        assert_eq!(
            AssetId::External {
                network: NetworkId::Polkadot,
                child: None
            }
            .encode(),
            [2, 0, 0]
        );
        assert_eq!(
            AssetId::Sibling(Para {
                id: 1000,
                pallet: 50,
                index: 1984
            })
            .encode(),
            [1, 0xe8, 0x03, 50, 0xc0, 0x07, 0, 0]
        );
    }

    #[test]
    fn an_account_affords_an_amount_while_keeping_the_minimum() {
        let payment = PaymentAsset {
            asset: AssetId::Here(1),
            minimum: 10,
        };
        assert!(payment.affords(110, 100));
        assert!(!payment.affords(109, 100));
        assert!(payment.affords(10, 0));
        assert!(!payment.affords(u128::MAX, u128::MAX));
    }
}

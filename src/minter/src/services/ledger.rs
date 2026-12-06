use core::fmt::Debug;

use candid::{Nat, Principal};
use ic_cdk::{
    api::time,
    call::{Call, CallErrorExt, CallFailed},
};
use icrc_ledger_types::icrc1::{
    account::Account,
    transfer::{Memo, TransferArg, TransferError},
};

use crate::model::MinterError;

/// Queries the ledger for the current balance of `account`.
///
/// Maps any inter-canister call failure into [`MinterError::LedgerError`].
pub(crate) async fn get_balance(
    ledger_id: Principal,
    account: &Account,
) -> Result<Nat, MinterError> {
    let response = Call::bounded_wait(ledger_id, "icrc1_balance_of")
        .with_args(&(account,))
        .await
        .map_err(|e| MinterError::LedgerError {
            message: format!("Balance query failed: {e:?}"),
        })?;
    let (balance,) = response
        .candid_tuple()
        .map_err(|e| MinterError::LedgerError {
            message: format!("Balance query response decode failed: {e:?}"),
        })?;
    Ok(balance)
}

/// Why a mint did not return a block index.
///
/// The two cases must never be handled alike: after `NotMinted` the caller
/// may release its lock and try again, after `OutcomeUnknown` the tokens may
/// exist on the ledger.
#[derive(Debug)]
pub(crate) enum MintError {
    /// The ledger did not mint: the call never reached it, or it answered
    /// with a `TransferError`.
    NotMinted(MinterError),
    /// The call ended without saying whether the transfer was applied; the
    /// text says how.
    OutcomeUnknown(String),
}

impl From<MintError> for MinterError {
    fn from(error: MintError) -> Self {
        match error {
            MintError::NotMinted(e) => e,
            MintError::OutcomeUnknown(cause) => MinterError::LedgerError {
                message: format!(
                    "Transfer outcome unknown, the ledger may have minted: {cause}. \
                     The reserve stays locked: check the ledger, then call \
                     release_stuck_mint_state"
                ),
            },
        }
    }
}

/// Sorts a failed `icrc1_transfer` call into [`MintError`].
///
/// Only a clean reject proves the ledger changed nothing.  Any other failure,
/// such as a ledger that trapped after it had applied the transfer, leaves the
/// outcome open.
fn transfer_call_failed(error: &CallFailed) -> MintError {
    if error.is_clean_reject() {
        MintError::NotMinted(MinterError::LedgerError {
            message: format!("Transfer call failed: {error:?}"),
        })
    } else {
        MintError::OutcomeUnknown(format!("transfer call failed: {error:?}"))
    }
}

/// Sorts the ledger's reply to `icrc1_transfer`, decoded or not, into a mint
/// outcome.
///
/// The ledger replied, so it ran the transfer code: a reply that cannot be
/// read may be a mint.  A reply that says `Duplicate` is a success (idempotent
/// replay); any other `TransferError` means the ledger refused.
fn transfer_reply_outcome<E: Debug>(
    decoded: Result<(Result<Nat, TransferError>,), E>,
) -> Result<Nat, MintError> {
    let (result,) = decoded.map_err(|e| {
        MintError::OutcomeUnknown(format!("transfer response decode failed: {e:?}"))
    })?;

    match result {
        Ok(block_index) => Ok(block_index),
        Err(TransferError::Duplicate { duplicate_of }) => Ok(duplicate_of),
        Err(e) => Err(MintError::NotMinted(MinterError::LedgerError {
            message: format!("Transfer error: {e:?}"),
        })),
    }
}

/// Mints `amount` tokens to `to` by calling `icrc1_transfer` on the ledger.
///
/// Because the minter canister *is* the ledger's minting account, this
/// transfer creates new tokens.  A `TransferError::Duplicate` is treated
/// as a success (idempotent replay).
///
/// `memo_text` is truncated to 32 bytes and attached to the transaction.
///
/// The call waits for the ledger's answer without a deadline: a call that
/// gives up waiting cannot tell whether the tokens were created.
pub(crate) async fn mint_to(
    ledger_id: Principal,
    to: &Account,
    amount: Nat,
    memo_text: &str,
) -> Result<Nat, MintError> {
    let memo_bytes: Vec<u8> = memo_text.as_bytes().iter().copied().take(32).collect();
    let arg = TransferArg {
        from_subaccount: None,
        to: *to,
        amount,
        fee: None,
        memo: Some(Memo(memo_bytes.into())),
        created_at_time: Some(time()),
    };

    let response = Call::unbounded_wait(ledger_id, "icrc1_transfer")
        .with_arg(arg)
        .await
        .map_err(|e| transfer_call_failed(&e))?;

    transfer_reply_outcome(response.candid_tuple())
}

#[cfg(test)]
mod tests {
    use candid::Nat;
    use ic_cdk::call::{CallFailed, CallPerformFailed, CallRejected, RejectCode};
    use icrc_ledger_types::icrc1::transfer::TransferError;

    use super::{transfer_call_failed, transfer_reply_outcome, MintError};

    type Decoded = Result<(Result<Nat, TransferError>,), &'static str>;

    fn rejected(code: RejectCode) -> CallFailed {
        CallFailed::CallRejected(CallRejected::with_rejection(
            code as u32,
            String::from("rejected"),
        ))
    }

    #[test]
    fn call_that_never_left_is_not_minted() {
        let failed = CallFailed::CallPerformFailed(CallPerformFailed);
        assert!(matches!(
            transfer_call_failed(&failed),
            MintError::NotMinted(_)
        ));
    }

    #[test]
    fn reject_before_the_ledger_ran_is_not_minted() {
        for code in [
            RejectCode::SysFatal,
            RejectCode::SysTransient,
            RejectCode::DestinationInvalid,
        ] {
            assert!(matches!(
                transfer_call_failed(&rejected(code)),
                MintError::NotMinted(_)
            ));
        }
    }

    #[test]
    fn reject_after_the_ledger_may_have_run_is_unknown() {
        for code in [
            RejectCode::SysUnknown,
            RejectCode::CanisterError,
            RejectCode::CanisterReject,
        ] {
            assert!(
                matches!(
                    transfer_call_failed(&rejected(code)),
                    MintError::OutcomeUnknown(_)
                ),
                "{code:?} does not say whether the transfer was applied"
            );
        }
    }

    #[test]
    fn reply_with_a_block_index_is_minted() {
        let reply: Decoded = Ok((Ok(Nat::from(12_u64)),));
        assert_eq!(transfer_reply_outcome(reply).unwrap(), Nat::from(12_u64));
    }

    #[test]
    fn duplicate_reply_returns_the_original_block() {
        let reply: Decoded = Ok((Err(TransferError::Duplicate {
            duplicate_of: Nat::from(7_u64),
        }),));
        assert_eq!(transfer_reply_outcome(reply).unwrap(), Nat::from(7_u64));
    }

    #[test]
    fn reply_with_a_transfer_error_is_not_minted() {
        let reply: Decoded = Ok((Err(TransferError::TemporarilyUnavailable),));
        assert!(matches!(
            transfer_reply_outcome(reply),
            Err(MintError::NotMinted(_))
        ));
    }

    #[test]
    fn reply_that_does_not_decode_is_unknown() {
        let reply: Decoded = Err("unexpected bytes");
        assert!(
            matches!(
                transfer_reply_outcome(reply),
                Err(MintError::OutcomeUnknown(_))
            ),
            "the ledger answered, so it may have minted"
        );
    }
}

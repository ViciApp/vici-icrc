//! What a manual top-up does to the state once the ledger has answered.

use candid::Nat;

use super::{params::ManualTopupArg, results::ManualTopupResponse};
use crate::{
    model::{IdempotencyEntry, IdempotencyRecord, MinterError},
    services::{ledger::MintError, rebalance},
    state::State,
};

/// Frees an idempotency key that is still pending for `reserve_id`, so it can be used again.
pub(super) fn drop_pending_key(state: &mut State, reserve_id: u64, idempotency_key: Option<&str>) {
    if let Some(k) = idempotency_key {
        let drop_pending = matches!(
            state.idempotency.get(k),
            Some(IdempotencyRecord::Pending {
                reserve_id: rid,
            }) if *rid == reserve_id
        );
        if drop_pending {
            state.idempotency.remove(k);
        }
    }
}

/// Applies the outcome of a manual top-up's ledger mint to the state: the reserve's lock and
/// counters (see [`rebalance::settle_mint`]) and the idempotency key of the request.
///
/// The key is freed for a retry only when the ledger did not mint.  After an unknown outcome it
/// stays pending, so the same request cannot mint a second time.
pub(super) fn settle_manual_topup(
    state: &mut State,
    arg: &ManualTopupArg,
    now_ns: u64,
    outcome: Result<Nat, MintError>,
) -> Result<ManualTopupResponse, MinterError> {
    let idempotency_key = arg.idempotency_key.as_deref();
    let key_can_be_reused = matches!(outcome, Err(MintError::NotMinted(_)));

    match rebalance::settle_mint(state, arg.reserve_id, &arg.amount, now_ns, outcome) {
        Ok(block_index) => {
            if let Some(k) = idempotency_key {
                state.idempotency.insert(
                    String::from(k),
                    IdempotencyRecord::Completed(IdempotencyEntry {
                        ledger_block_index: block_index.clone(),
                        minted_amount: arg.amount.clone(),
                        reserve_id: arg.reserve_id,
                        executed_at_ns: now_ns,
                    }),
                );
            }
            Ok(ManualTopupResponse {
                reserve_id: arg.reserve_id,
                minted_amount: arg.amount.clone(),
                ledger_block_index: block_index,
            })
        }
        Err(e) => {
            if key_can_be_reused {
                drop_pending_key(state, arg.reserve_id, idempotency_key);
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use candid::Nat;

    use super::{settle_manual_topup, ManualTopupArg};
    use crate::{
        model::{IdempotencyRecord, MinterError, ReserveRecord},
        services::{ledger::MintError, reserve::tests::sample_config},
        state::State,
    };

    const RESERVE: u64 = 7;
    const KEY: &str = "topup-2026-11";
    const NOW_NS: u64 = 1_000;

    fn topup() -> ManualTopupArg {
        ManualTopupArg {
            reserve_id: RESERVE,
            amount: Nat::from(60_u64),
            idempotency_key: Some(String::from(KEY)),
        }
    }

    /// A state with one reserve whose keyed manual top-up is waiting on the ledger.
    fn state_mid_topup() -> State {
        let mut state = State::default();
        state.reserves.insert(
            RESERVE,
            ReserveRecord {
                config: sample_config(),
                lifetime_minted: Nat::from(40_u64),
                mint_events: Vec::new(),
            },
        );
        state.reserve_mint_inflight.insert(RESERVE);
        state.idempotency.insert(
            String::from(KEY),
            IdempotencyRecord::Pending {
                reserve_id: RESERVE,
            },
        );
        state
    }

    #[test]
    fn minted_completes_the_key() {
        let mut state = state_mid_topup();

        let response =
            settle_manual_topup(&mut state, &topup(), NOW_NS, Ok(Nat::from(3_u64))).unwrap();

        assert_eq!(response.ledger_block_index, Nat::from(3_u64));
        assert_eq!(response.minted_amount, Nat::from(60_u64));
        assert_eq!(state.reserves[&RESERVE].lifetime_minted, Nat::from(100_u64));
        assert!(!state.reserve_mint_inflight.contains(&RESERVE));
        assert!(matches!(
            state.idempotency.get(KEY),
            Some(IdempotencyRecord::Completed(entry))
                if entry.ledger_block_index == 3_u64 && entry.minted_amount == 60_u64
        ));
    }

    #[test]
    fn not_minted_frees_the_key_for_a_retry() {
        let mut state = state_mid_topup();
        let not_minted = MintError::NotMinted(MinterError::LedgerError {
            message: String::from("Transfer error: TemporarilyUnavailable"),
        });

        let settled = settle_manual_topup(&mut state, &topup(), NOW_NS, Err(not_minted));

        assert!(matches!(settled, Err(MinterError::LedgerError { .. })));
        assert_eq!(state.reserves[&RESERVE].lifetime_minted, Nat::from(40_u64));
        assert!(!state.reserve_mint_inflight.contains(&RESERVE));
        assert!(!state.idempotency.contains_key(KEY));
    }

    #[test]
    fn unknown_outcome_keeps_the_key_pending_and_the_reserve_locked() {
        let mut state = state_mid_topup();
        let unknown = MintError::OutcomeUnknown(String::from("SYS_UNKNOWN"));

        let settled = settle_manual_topup(&mut state, &topup(), NOW_NS, Err(unknown));

        assert!(matches!(settled, Err(MinterError::LedgerError { .. })));
        assert!(
            matches!(
                state.idempotency.get(KEY),
                Some(IdempotencyRecord::Pending { reserve_id }) if *reserve_id == RESERVE
            ),
            "a retry with the same key must not mint a second time"
        );
        assert!(state.reserve_mint_inflight.contains(&RESERVE));
    }
}

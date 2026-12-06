use candid::Nat;
use ic_cdk::api::time;

use crate::{
    model::{MintEvent, MinterError, RebalanceAction, RebalanceResponse},
    services::{
        ledger::{self, MintError},
        reserve,
    },
    state::{State, STATE},
};

fn release_mint_lock(reserve_id: u64) {
    STATE.with_borrow_mut(|s| {
        s.reserve_mint_inflight.remove(&reserve_id);
    });
}

/// Applies the outcome of a ledger mint to the state: the mint lock, the
/// lifetime counter and the rate-limit events of the reserve.
///
/// * Minted: the amount is counted and the lock released.
/// * Not minted: nothing is counted and the lock released.
/// * Outcome unknown: nothing is counted and the lock **stays**, so nothing else mints to the
///   reserve on top of tokens that may already exist.  A controller checks the ledger and calls
///   `release_stuck_mint_state`.
///
/// Returns the ledger block index of the mint.
pub(crate) fn settle_mint(
    state: &mut State,
    reserve_id: u64,
    amount: &Nat,
    now_ns: u64,
    outcome: Result<Nat, MintError>,
) -> Result<Nat, MinterError> {
    let block_index = match outcome {
        Ok(block_index) => block_index,
        Err(e @ MintError::NotMinted(_)) => {
            state.reserve_mint_inflight.remove(&reserve_id);
            return Err(e.into());
        }
        Err(e @ MintError::OutcomeUnknown(_)) => return Err(e.into()),
    };

    state.reserve_mint_inflight.remove(&reserve_id);
    let record = state.reserves.get_mut(&reserve_id).ok_or_else(|| {
        MinterError::InternalInvariantViolated {
            reason: String::from(
                "reserve missing after successful ledger mint; \
                 call release_stuck_mint_state if needed",
            ),
        }
    })?;
    record.lifetime_minted += amount.clone();
    record.mint_events.push(MintEvent {
        timestamp_ns: now_ns,
        amount: amount.clone(),
    });
    reserve::prune_old_events(&mut record.mint_events, now_ns);
    Ok(block_index)
}

/// Rebalances a single reserve: queries its ledger balance, computes the
/// deficit, applies all caps and rate limits, and mints if needed.
///
/// Takes a per-reserve mint lock for the duration of the call.  If another
/// update is already minting to this reserve, returns
/// [`MinterError::ReserveOperationInProgress`].
#[expect(
    clippy::too_many_lines,
    reason = "baseline, pinned in scripts/lint.fn-size.sh"
)]
pub(crate) async fn rebalance_one(id: u64) -> Result<RebalanceResponse, MinterError> {
    let (ledger_id, config, lifetime_minted, mint_events, policy) =
        STATE.with_borrow_mut(|s| -> Result<_, MinterError> {
            let record = s
                .reserves
                .get(&id)
                .ok_or(MinterError::ReserveNotFound { id })?;
            if !s.reserve_mint_inflight.insert(id) {
                return Err(MinterError::ReserveOperationInProgress { id });
            }
            Ok((
                s.ledger_id,
                record.config.clone(),
                record.lifetime_minted.clone(),
                record.mint_events.clone(),
                s.global_policy.clone(),
            ))
        })?;

    let balance = match ledger::get_balance(ledger_id, &config.account).await {
        Ok(b) => b,
        Err(e) => {
            release_mint_lock(id);
            return Err(e);
        }
    };

    let computed = match reserve::compute_rebalance(&config, &balance, &lifetime_minted, &policy) {
        Ok(c) => c,
        Err(e) => {
            release_mint_lock(id);
            return Err(e);
        }
    };

    match computed.action {
        RebalanceAction::Minted => {
            let mut mint_amount = computed.mint_amount;

            let now = time();
            if let Some(budget) =
                reserve::available_mint_budget(config.rate_limits.as_ref(), &mint_events, now)
            {
                if budget == 0_u64 {
                    release_mint_lock(id);
                    return Ok(RebalanceResponse {
                        reserve_id: id,
                        action: RebalanceAction::Skipped {
                            reason: String::from("Rate limit budget exhausted"),
                        },
                        balance_before: balance,
                        minted_amount: Nat::from(0_u64),
                        ledger_block_index: None,
                    });
                }
                if mint_amount > budget {
                    mint_amount = budget;
                }
            }

            let memo = format!("rebalance:{id}");
            let minted =
                ledger::mint_to(ledger_id, &config.account, mint_amount.clone(), &memo).await;
            let block_index =
                STATE.with_borrow_mut(|s| settle_mint(s, id, &mint_amount, now, minted))?;

            Ok(RebalanceResponse {
                reserve_id: id,
                action: RebalanceAction::Minted,
                balance_before: balance,
                minted_amount: mint_amount,
                ledger_block_index: Some(block_index),
            })
        }
        action => {
            release_mint_lock(id);
            Ok(RebalanceResponse {
                reserve_id: id,
                action,
                balance_before: balance,
                minted_amount: Nat::from(0_u64),
                ledger_block_index: None,
            })
        }
    }
}

/// Rebalances every registered reserve sequentially.
///
/// Individual failures do not prevent remaining reserves from being
/// processed.
pub(crate) async fn rebalance_all() -> Vec<Result<RebalanceResponse, MinterError>> {
    let ids: Vec<u64> = STATE.with_borrow(|s| s.reserves.keys().copied().collect());
    let mut results = Vec::with_capacity(ids.len());
    for id in ids {
        results.push(rebalance_one(id).await);
    }
    results
}

#[cfg(test)]
mod tests {
    use candid::Nat;

    use super::settle_mint;
    use crate::{
        model::{MinterError, ReserveRecord},
        services::{ledger::MintError, reserve::tests::sample_config},
        state::State,
    };

    const RESERVE: u64 = 7;
    const NOW_NS: u64 = 1_000;

    /// A state with one reserve whose mint is in flight.
    fn state_mid_mint() -> State {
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
        state
    }

    fn ledger_said_no() -> MintError {
        MintError::NotMinted(MinterError::LedgerError {
            message: String::from("Transfer error: TemporarilyUnavailable"),
        })
    }

    #[test]
    fn minted_is_counted_and_unlocks() {
        let mut state = state_mid_mint();

        let settled = settle_mint(
            &mut state,
            RESERVE,
            &Nat::from(60_u64),
            NOW_NS,
            Ok(Nat::from(3_u64)),
        );

        assert_eq!(settled.unwrap(), Nat::from(3_u64));
        let record = &state.reserves[&RESERVE];
        assert_eq!(record.lifetime_minted, Nat::from(100_u64));
        assert_eq!(record.mint_events.len(), 1);
        assert_eq!(record.mint_events[0].amount, Nat::from(60_u64));
        assert_eq!(record.mint_events[0].timestamp_ns, NOW_NS);
        assert!(!state.reserve_mint_inflight.contains(&RESERVE));
    }

    #[test]
    fn not_minted_counts_nothing_and_unlocks() {
        let mut state = state_mid_mint();

        let settled = settle_mint(
            &mut state,
            RESERVE,
            &Nat::from(60_u64),
            NOW_NS,
            Err(ledger_said_no()),
        );

        assert!(matches!(settled, Err(MinterError::LedgerError { .. })));
        let record = &state.reserves[&RESERVE];
        assert_eq!(record.lifetime_minted, Nat::from(40_u64));
        assert!(record.mint_events.is_empty());
        assert!(!state.reserve_mint_inflight.contains(&RESERVE));
    }

    #[test]
    fn unknown_outcome_keeps_the_reserve_locked() {
        let mut state = state_mid_mint();

        let settled = settle_mint(
            &mut state,
            RESERVE,
            &Nat::from(60_u64),
            NOW_NS,
            Err(MintError::OutcomeUnknown(String::from("SYS_UNKNOWN"))),
        );

        assert!(matches!(settled, Err(MinterError::LedgerError { .. })));
        assert!(
            state.reserve_mint_inflight.contains(&RESERVE),
            "the ledger may have minted: nothing else may mint to this reserve \
             until a controller has checked"
        );
    }

    #[test]
    fn minted_to_a_missing_reserve_is_an_invariant_error() {
        let mut state = state_mid_mint();
        state.reserves.remove(&RESERVE);

        let settled = settle_mint(
            &mut state,
            RESERVE,
            &Nat::from(60_u64),
            NOW_NS,
            Ok(Nat::from(3_u64)),
        );

        assert!(matches!(
            settled,
            Err(MinterError::InternalInvariantViolated { .. })
        ));
    }
}

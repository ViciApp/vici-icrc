use core::{cell::RefCell, clone::Clone};
use std::collections::{BTreeMap, BTreeSet};

use candid::{CandidType, Principal};
use serde::{Deserialize, Serialize};

use crate::model::{Arg, GlobalPolicy, IdempotencyRecord, ReserveRecord};

/// The complete runtime state of the minter canister.
///
/// Serialised to stable memory on `pre_upgrade` and restored on
/// `post_upgrade` so that data survives canister code upgrades.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub struct State {
    /// Principal of the ICRC-1 ledger canister this minter operates on.
    pub ledger_id: Principal,
    /// Monotonically increasing counter used to assign unique reserve ids.
    pub next_reserve_id: u64,
    /// All registered reserves, keyed by their numeric id.
    pub reserves: BTreeMap<u64, ReserveRecord>,
    /// Canister-wide minting policy (e.g. master enable flag, per-op cap).
    pub global_policy: GlobalPolicy,
    /// Idempotency map for manual top-ups, keyed by caller-provided
    /// idempotency key.
    pub idempotency: BTreeMap<String, IdempotencyRecord>,
    /// Reserve ids currently executing a ledger mint (rebalance or manual).
    ///
    /// Prevents interleaved updates from double-minting across `await` points.
    pub reserve_mint_inflight: BTreeSet<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            ledger_id: Principal::anonymous(),
            next_reserve_id: 0,
            reserves: BTreeMap::new(),
            global_policy: GlobalPolicy::default(),
            idempotency: BTreeMap::new(),
            reserve_mint_inflight: BTreeSet::new(),
        }
    }
}

thread_local! {
    /// Global canister state, accessed via `STATE.with_borrow(|s| …)`.
    pub static STATE: RefCell<State> = RefCell::new(State::default());
}

// ---------------------------------------------------------------------------
// Stable-memory persistence (pre/post upgrade)
// ---------------------------------------------------------------------------

/// Serialises the current [`State`] into IC stable memory.
///
/// The layout is a 4-byte little-endian length prefix followed by the
/// Candid-encoded payload.  Called from the `pre_upgrade` hook.
pub fn save_state() {
    use candid::encode_one;
    use ic_cdk::stable::{stable_grow, stable_size, stable_write};

    let state = STATE.with_borrow(Clone::clone);
    #[expect(
        clippy::expect_used,
        reason = "baseline: pre_upgrade has no error channel"
    )]
    let bytes = encode_one(&state).expect("failed to encode minter state");
    #[expect(clippy::cast_possible_truncation)]
    // IC stable layout uses u32 length; payload capped by memory
    let len = bytes.len() as u32;
    let total = u64::from(len) + 4;
    let needed_pages = total.div_ceil(65536);
    let current_pages = stable_size();
    if needed_pages > current_pages {
        #[expect(
            clippy::expect_used,
            reason = "baseline: pre_upgrade has no error channel"
        )]
        stable_grow(needed_pages - current_pages).expect("failed to grow stable memory");
    }
    stable_write(0, &len.to_le_bytes());
    stable_write(4, &bytes);
}

/// What IC stable memory holds when the canister starts after an upgrade.
pub enum StoredState {
    /// Stable memory was never written: no minter ran here before.
    Empty,
    /// Stable memory holds bytes that do not decode as a [`State`].
    Unreadable,
    /// The state the previous `pre_upgrade` saved.
    Valid(Box<State>),
}

/// Reads what [`save_state`] left in IC stable memory.  Called from the
/// `post_upgrade` hook; changes nothing.
pub fn read_stored_state() -> StoredState {
    use candid::decode_one;
    use ic_cdk::stable::{stable_read, stable_size};

    let size = stable_size();
    if size == 0 {
        return StoredState::Empty;
    }
    let mut len_bytes = [0_u8; 4];
    stable_read(0, &mut len_bytes);
    let len = u32::from_le_bytes(len_bytes) as usize;
    #[expect(clippy::cast_possible_truncation)]
    // wasm32 page count × page size fits in usize on canister targets
    let max_readable = size as usize * 65536 - 4;
    if len == 0 || len > max_readable {
        return StoredState::Unreadable;
    }
    let mut bytes = vec![0_u8; len];
    stable_read(4, &mut bytes);
    match decode_one::<State>(&bytes) {
        Ok(state) => StoredState::Valid(Box::new(state)),
        Err(_) => StoredState::Unreadable,
    }
}

/// Decides which state the canister starts with after an upgrade, or why the
/// upgrade must be refused (the caller traps with the message, which rolls
/// the upgrade back).
///
/// `Arg::Init` starts a fresh state only over stable memory that was never
/// written.  Over anything else it is refused: the stored state holds the
/// reserves and their lifetime counters, which every mint cap is checked
/// against, and an install argument must never be able to discard them.
pub fn state_after_upgrade(arg: Arg, stored: StoredState) -> Result<State, &'static str> {
    match (arg, stored) {
        (Arg::Upgrade, StoredState::Valid(state)) => Ok(*state),
        (Arg::Upgrade, StoredState::Empty | StoredState::Unreadable) => {
            Err("failed to restore state from stable memory")
        }
        (Arg::Init(init_arg), StoredState::Empty) => Ok(State {
            ledger_id: init_arg.ledger_id,
            ..State::default()
        }),
        (Arg::Init(_), StoredState::Valid(_) | StoredState::Unreadable) => {
            Err("refusing the Init argument: stable memory is not empty; \
             upgrade this canister with the Upgrade argument")
        }
    }
}

#[cfg(test)]
mod tests {
    use candid::{Nat, Principal};
    use icrc_ledger_types::icrc1::account::Account;

    use super::{state_after_upgrade, State, StoredState};
    use crate::model::{Arg, InitArg, ReserveConfig, ReserveRecord};

    const OLD_LEDGER: Principal = Principal::from_slice(&[1]);
    const NEW_LEDGER: Principal = Principal::from_slice(&[2]);

    fn init_with_new_ledger() -> Arg {
        Arg::Init(InitArg {
            ledger_id: NEW_LEDGER,
        })
    }

    /// The state of a minter that has already minted to one reserve.
    fn live_state() -> State {
        let mut state = State {
            ledger_id: OLD_LEDGER,
            next_reserve_id: 1,
            ..State::default()
        };
        state.reserves.insert(
            0,
            ReserveRecord {
                config: ReserveConfig {
                    account: Account {
                        owner: Principal::from_slice(&[3]),
                        subaccount: None,
                    },
                    min_balance: Nat::from(0_u64),
                    target_balance: Nat::from(0_u64),
                    max_balance: None,
                    max_topup_per_rebalance: None,
                    lifetime_received_minimum: None,
                    lifetime_received_maximum: Some(Nat::from(1_000_u64)),
                    rate_limits: None,
                    enabled: true,
                    allow_manual_topup: true,
                    allow_auto_rebalance: false,
                    purpose: String::from("testing"),
                    label: String::from("treasury"),
                },
                lifetime_minted: Nat::from(900_u64),
                mint_events: Vec::new(),
            },
        );
        state
    }

    #[test]
    fn upgrade_restores_the_stored_state() {
        let stored = StoredState::Valid(Box::new(live_state()));

        let state = state_after_upgrade(Arg::Upgrade, stored).unwrap();

        assert_eq!(state.ledger_id, OLD_LEDGER);
        assert_eq!(state.reserves[&0].lifetime_minted, Nat::from(900_u64));
    }

    #[test]
    fn upgrade_without_a_readable_state_is_refused() {
        assert!(state_after_upgrade(Arg::Upgrade, StoredState::Empty).is_err());
        assert!(state_after_upgrade(Arg::Upgrade, StoredState::Unreadable).is_err());
    }

    #[test]
    fn init_over_empty_stable_memory_starts_fresh() {
        let state = state_after_upgrade(init_with_new_ledger(), StoredState::Empty).unwrap();

        assert_eq!(state.ledger_id, NEW_LEDGER);
        assert!(state.reserves.is_empty());
    }

    #[test]
    fn init_over_a_stored_state_is_refused() {
        let stored = StoredState::Valid(Box::new(live_state()));

        assert!(
            state_after_upgrade(init_with_new_ledger(), stored).is_err(),
            "Init must not replace the reserves and their lifetime counters"
        );
    }

    #[test]
    fn init_over_unreadable_stable_memory_is_refused() {
        assert!(
            state_after_upgrade(init_with_new_ledger(), StoredState::Unreadable).is_err(),
            "bytes that do not decode may be a state: Init must not discard them"
        );
    }
}

mod api;
mod guards;
mod model;
mod services;
mod state;

use candid::Principal;
use ic_cdk::{export_candid, init, post_upgrade, pre_upgrade, trap};

use crate::{
    api::{
        admin::{
            params::{ManualTopupArg, ReleaseStuckMintArg, UpdateReserveArg},
            results::{
                AddReserveResult, ManualTopupReserveResult, PreviewRebalanceReserveResult,
                RebalanceReserveResult, ReleaseStuckMintResult, RemoveReserveResult,
                SetGlobalPolicyResult, UpdateReserveResult,
            },
        },
        query::results::{GetReserveResult, ReserveInfo},
    },
    model::{AddReserveArg, Arg, GlobalPolicy},
    services::timer::start_rebalance_timer,
    state::{read_stored_state, save_state, state_after_upgrade, STATE},
};

/// Called when the canister is first installed.
///
/// Expects `Arg::Init` carrying the ledger principal.  Traps if
/// the `Upgrade` variant is provided during initial installation.
#[init]
fn init(arg: Arg) {
    match arg {
        Arg::Init(init_arg) => {
            STATE.with_borrow_mut(|s| s.ledger_id = init_arg.ledger_id);
        }
        Arg::Upgrade => trap("expected Init variant for canister init"),
    }

    start_rebalance_timer();
}

/// Serialises the entire canister state to stable memory before a code
/// upgrade.
#[pre_upgrade]
fn pre_upgrade() {
    save_state();
}

/// Restores canister state from stable memory after a code upgrade.
///
/// Accepts `Arg::Upgrade` (normal path).  `Arg::Init` is accepted only for
/// the first upgrade from a placeholder canister whose stable memory was
/// never written; over a stored state the upgrade traps and is rolled back,
/// see [`state_after_upgrade`].
#[post_upgrade]
fn post_upgrade(arg: Arg) {
    match state_after_upgrade(arg, read_stored_state()) {
        Ok(state) => STATE.with_borrow_mut(|s| *s = state),
        Err(reason) => trap(reason),
    }

    start_rebalance_timer();
}

export_candid!();

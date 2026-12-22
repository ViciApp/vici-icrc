use candid::{CandidType, Nat};
use serde::{Deserialize, Serialize};

use crate::{
    api::from_result,
    model::{MinterError, RebalanceAction, RebalanceResponse, ReserveConfig},
};

// ---------------------------------------------------------------------------
// Response structs (success payloads)
// ---------------------------------------------------------------------------

/// Successful response from a manual top-up operation.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub struct ManualTopupResponse {
    /// The reserve that was topped up.
    pub reserve_id: u64,
    /// Amount of tokens actually minted.
    pub minted_amount: Nat,
    /// Block index on the ledger where the mint was recorded.
    pub ledger_block_index: Nat,
}

/// Preview of what a rebalance *would* do without actually minting.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub struct PreviewRebalanceResponse {
    /// The reserve being previewed.
    pub reserve_id: u64,
    /// The action that would be taken.
    pub action: RebalanceAction,
    /// Current balance of the reserve's account on the ledger.
    pub current_balance: Nat,
    /// The configured target balance.
    pub target_balance: Nat,
    /// Shortfall relative to `target_balance` (cyclical rebalancing need).
    pub cyclical_deficit: Nat,
    /// Shortfall relative to `lifetime_received_minimum`.
    pub lifetime_deficit: Nat,
    /// Amount that would actually be minted (after all caps and rate limits).
    pub would_mint: Nat,
    /// Remaining rate-limit budget; `None` if no rate limits are configured.
    pub rate_limit_budget: Option<Nat>,
}

// ---------------------------------------------------------------------------
// Result enums
// ---------------------------------------------------------------------------

/// Outcome of registering a new reserve account.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum AddReserveResult {
    /// Successfully registered; contains the newly assigned reserve id.
    Ok(u64),
    /// Failed to register the reserve.
    Err(MinterError),
}

from_result!(AddReserveResult, u64);

/// Outcome of updating an existing reserve's configuration.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum UpdateReserveResult {
    /// Successfully updated the reserve.
    Ok,
    /// Failed to update the reserve.
    Err(MinterError),
}

from_result!(UpdateReserveResult, ());

/// Outcome of removing a reserve.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum RemoveReserveResult {
    /// Successfully removed; contains the removed reserve's configuration.
    Ok(Box<ReserveConfig>),
    /// Failed to remove the reserve.
    Err(MinterError),
}

from_result!(RemoveReserveResult, ReserveConfig);

/// Outcome of setting the global minting policy.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum SetGlobalPolicyResult {
    /// Successfully updated the global policy.
    Ok,
    /// Failed to update the global policy.
    Err(MinterError),
}

from_result!(SetGlobalPolicyResult, ());

/// Outcome of a rebalance operation on a single reserve.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum RebalanceReserveResult {
    /// Successfully executed the rebalance.
    Ok(RebalanceResponse),
    /// Failed to execute the rebalance.
    Err(MinterError),
}

from_result!(RebalanceReserveResult, RebalanceResponse);

/// Outcome of a manual top-up operation.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum ManualTopupReserveResult {
    /// Successfully minted the top-up.
    Ok(ManualTopupResponse),
    /// Failed to mint the top-up.
    Err(MinterError),
}

from_result!(ManualTopupReserveResult, ManualTopupResponse);

/// Outcome of previewing a rebalance for a single reserve.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum PreviewRebalanceReserveResult {
    /// Successfully computed the preview.
    Ok(PreviewRebalanceResponse),
    /// Failed to compute the preview.
    Err(MinterError),
}

from_result!(PreviewRebalanceReserveResult, PreviewRebalanceResponse);

/// Outcome of clearing stuck mint / idempotency state.
#[derive(CandidType, Serialize, Deserialize, Clone, Debug)]
pub enum ReleaseStuckMintResult {
    /// Locks and/or pending idempotency entries were cleared.
    Ok,
    /// Failed (e.g. idempotency key pending for another reserve).
    Err(MinterError),
}

from_result!(ReleaseStuckMintResult, ());

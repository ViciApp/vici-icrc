# Structure

One Cargo workspace with one crate, `src/minter` (a `cdylib` canister). The ledger and index canisters are declared in `dfx.json` as `custom` canisters pointing at a DFINITY release; there is no code for them here, only their init arguments in `scripts/`.

## Folder taxonomy

```
Cargo.toml                 workspace: members, shared dependency versions, lints
clippy.toml rustfmt.toml   lint and format configuration
rust-toolchain.toml        toolchain for build and clippy (fmt uses the dev-tools.json nightly)
dfx.json                   minter, ledger, index; init_arg_file + pre_install scripts
canister_ids.json          mainnet ids
dev-tools.json             pinned CLI tools, read by scripts/setup
package.json               npm scripts (the command surface) and prettier
README.md TLDR.md TOKENOMICS.md   product docs
src/minter/
  minter.did               generated Candid interface
  README.md                minter concepts, API reference, code tree
  src/
    lib.rs                 init, pre_upgrade, post_upgrade, export_candid!
    guards.rs              caller_is_controller, caller_is_not_anonymous
    model.rs               domain types, Candid arguments, MinterError, internal ComputedRebalance
    state.rs               State, the STATE thread-local, save_state / read_stored_state / state_after_upgrade (+ unit tests)
    api/
      admin/               update endpoints
        api.rs             #[update] functions and their *_impl
        manual_topup.rs    what a manual top-up writes once the ledger answered (+ unit tests)
        params.rs          argument types that are not domain types
        results.rs         response structs and one *Result enum per endpoint
        errors.rs          empty
      query/               query endpoints, same split (api.rs, results.rs; params.rs and errors.rs empty)
    services/
      reserve.rs           pure rules: validation, rate limits, compute_rebalance (+ unit tests)
      rebalance.rs         rebalance_one / rebalance_all: lock, ledger, settle_mint (+ unit tests)
      ledger.rs            ICRC-1 client: get_balance, mint_to, MintError (+ unit tests)
      timer.rs             the hourly rebalance timer
scripts/                   one script per job; see reusability.md
.github/workflows/         checks.yml (format, format-apply, lint), pr-checks.yml (org-wide
                           PR rules), release.yml (tag -> assets), apply-changes.yml
                           (lands formatting changes with the bot app)
.github/actions/           prepare (node, rust, tools), needs_success, collect-changes
docs/ai/                   these pages
```

## Where new code goes

| New thing                                              | Goes in                                                                            |
| ------------------------------------------------------ | ---------------------------------------------------------------------------------- |
| A rule or computation on plain values                  | `services/reserve.rs`, with unit tests in its `mod tests`                          |
| A flow that reads state, calls the ledger, commits     | `services/` (one file per flow, like `rebalance.rs`)                               |
| A call to another canister                             | a client function in `services/` (`ledger.rs` for the ledger)                      |
| A controller-only method                               | `api/admin/api.rs`, arguments in `params.rs`, result in `results.rs`               |
| A read-only method                                     | `api/query/api.rs` and `results.rs`                                                |
| A type stored in `State` or shared by api and services | `model.rs`                                                                         |
| A type only one endpoint returns                       | that area's `results.rs`                                                           |
| A new caller check                                     | `guards.rs`                                                                        |
| A periodic job                                         | `services/timer.rs`, armed from `init` and `post_upgrade`                          |
| A build, lint or deploy step                           | a new `scripts/<verb>.<object>.sh`, wired from `package.json` or `scripts/lint.sh` |

A new module, a new crate in the workspace or a new canister in `dfx.json` is an ask first (rule 7, respect the structure).

## Dependency direction

```
lib.rs -> api/* -> services/* -> model, state
                \-> guards
services/reserve.rs -> model only (pure)
services/ledger.rs  -> model only (+ ic_cdk call)
```

- `api/**` may use `services`, `state`, `guards`, `model`; `services` never import from `api`.
- `services/reserve.rs` imports only `model` and `candid::Nat`: no `STATE`, no `time()`, no `ic_cdk`.
- `services/ledger.rs` is the only file that calls another canister.
- `model.rs` imports nothing from the crate.
- `api/admin/params.rs` re-exports `AddReserveArg` from `model` so the endpoint signatures read from one place.

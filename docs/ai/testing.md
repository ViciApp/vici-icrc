# Testing

## Where tests live

- **Unit tests** sit in a `#[cfg(test)] mod tests` at the bottom of the file they test. Today: `services/reserve.rs` (validation, rate limits, pruning, `compute_rebalance`), `services/ledger.rs` (which failed calls and which replies mean "minted", "not minted" or "unknown"), `services/rebalance.rs` and `api/admin/manual_topup.rs` (what each mint outcome does to the lock, the counters and the idempotency key), `api/admin/params.rs` (`UpdateReserveArg::apply_to`), `api/admin/api.rs` (`update_reserve_impl` against `STATE`), and `state.rs` (what an upgrade does for each argument and each content of stable memory).
- **No integration tests yet.** `pocket-ic` is a dev-dependency of the minter, but no test uses it. The ledger call itself, the lock-and-snapshot step of each flow (`services/rebalance.rs`, the manual top-up in `api/admin/api.rs`), the guards and the reading and writing of stable memory (`state.rs`, `lib.rs`) have no automated test today. A change there is proven by hand on a local replica and says so in the PR.

## How they are written

Copy the style of `services/reserve.rs`:

- One behaviour per `#[test]`, named for the behaviour in snake case with no `test_` prefix (`redundant_test_prefix` is denied): `caps_at_max_topup_per_rebalance`, `rejects_empty_label`.
- Fixtures are small builder functions in the test module (`sample_config`, `sample_policy`, `services/reserve.rs:433`); a test mutates the field it is about. `sample_config` (`services::reserve::tests`) and `no_changes` (`api::admin::params::tests`) are `pub(crate)` so the other test modules build from them instead of writing a second one.
- Time is a parameter: pass `now_ns` built from the window constants (`NANOS_PER_HOUR * 2`, or the test module's `NANOS_PER_DAY` and `NANOS_PER_WEEK`), never call `time()`.
- Amounts are `Nat::from(1000_u64)` style literals in base units, with the suffix separated (`unseparated_literal_suffix` is denied).
- Assert the outcome a caller sees: the `RebalanceAction`, the `mint_amount`, or `matches!(r, Err(MinterError::RateLimitExceeded { .. }))`.
- `unwrap()` is fine in tests; keep it out of production code (rule 6).

## What a money change must test

A change to a rule in [`domain.md`](./domain.md) comes with tests for:

- the boundary on both sides (an amount equal to the cap passes, one base unit more does not);
- zero, and a value far above any real supply (the whole supply is `10^17` base units; `Nat` does not overflow, the test proves the rule does not assume it would);
- each cap being the one that binds, and the order when two bind at once;
- the same input run twice giving the same answer (the rules are pure; a test that needs state belongs in an integration test).

## Where a new test goes

| What you changed                                  | Test it                                                                                                                                |
| ------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| A rule in `services/reserve.rs`                   | a unit test in its `mod tests`                                                                                                         |
| New logic in a flow                               | extract the decision into a pure function in `reserve.rs` and unit-test that                                                           |
| A sync `*_impl` that reads and writes `STATE`     | a test in its file's `mod tests` that seeds `STATE` directly and checks what was stored (no ledger call, no `time()`)                  |
| What a flow writes after an `await`               | a function that takes `&mut State` and the result of the call, like `settle_mint`, with one test per outcome                           |
| Locking, idempotency, upgrade or ledger behaviour | a PocketIC integration test under `src/minter/tests/` (ask first: it is the first one, and needs the ledger wasm from `npm run build`) |

## Commands

```bash
cargo test --locked -p minter     # all unit tests, native target
npm run lint                      # clippy also checks the test code (--tests)
```

CI does not run `cargo test` (see [pr-and-ci.md](./pr-and-ci.md)): run it before every PR that touches `src/minter/`.

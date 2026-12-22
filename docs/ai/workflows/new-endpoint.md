# Workflow: add or change a minter endpoint

For a new Candid method on the minter, or a change to the arguments or result of an existing one. Removing or renaming a method, field or `MinterError` variant is an ask first: vici-app installs the minter from this repo's release and other tools call it.

1. **Pick the area.** Writes and anything that mints go in `src/minter/src/api/admin/`; reads in `api/query/`. A read that calls the ledger is still an `#[update]` (like the previews).
2. **Decide who may call it, before writing it.** Anything that writes state or can lead to a mint is `caller_is_controller`. So is anything that makes the minter call another canister, like the previews: the minter pays for that call with its own cycles, and a caller who is not a controller could repeat it without limit. Only a read of the minter's own state is `caller_is_not_anonymous`.
3. **Types.** The argument goes in that area's `params.rs`, unless it is a domain type already in `model.rs` (check [reusability.md](../reusability.md)). The success payload goes in `results.rs`.
4. **Result enum, if it can fail.** Add `<Method>Result { Ok(T), Err(MinterError) }` followed by `from_result!(<Method>Result, T);`, next to the others in `results.rs`, and box a large `Ok` payload. A method that cannot fail returns its payload directly, like `list_reserves`.
5. **Logic.** Write `fn <method>_impl(...) -> Result<T, MinterError>`. If it mints, it is a flow: put it in `services/`, follow [the mint pattern](../patterns.md#mint), and check it against every rule of [`domain.md`](../domain.md); that makes the PR High risk and an ask first. Rules on plain values go in `services/reserve.rs` with unit tests.
6. **Endpoint.** A thin `#[update(guard = "caller_is_controller")]` or `#[query(guard = "caller_is_not_anonymous")]` function with a `///` doc comment that returns `<method>_impl(arg).into()`, or `<method>_impl(arg).await.into()` for an `async fn` that calls the ledger (`rebalance_reserve`, `api/admin/api.rs:284-287`).
7. **Errors.** Reuse a `MinterError` variant if one fits; a new variant goes at the end of the enum, with a doc comment.
8. **Candid.** Run `npm run did` and commit `src/minter/minter.did`. The diff must show only your method and types; `lint.did.sh` rejects `Result` names.
9. **Docs.** Add the method to the API reference in `src/minter/README.md`, and new shared types to [reusability.md](../reusability.md).
10. **Gates.** `npm run format`, `npm run lint`, `cargo test --locked -p minter`. PR title `feat(minter): ...`.

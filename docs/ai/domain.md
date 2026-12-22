# Domain: the money rules

What must stay true about VICI supply, and how the code keeps it true today. Read this before touching an amount, a cap, a fee, the mint path, a ledger call or an upgrade. The product view is in [`TOKENOMICS.md`](../../TOKENOMICS.md) and [`src/minter/README.md`](../../src/minter/README.md); this page is the engineering contract. Paths are relative to `src/minter/src/` unless they start with `scripts/` or a file at the root.

A change that would break a rule here is not a refactor: stop and ask the owner. A suspected break already in the code is reported in the open, as an issue or a PR, as [governance](./governance.md) says.

## The invariants

1. **Only the minter mints.** The ledger's minting account is the minter canister, never a person (`scripts/build.ledger.args.sh` refuses the deploying identity), and the ledger starts with `initial_balances = vec {}`. Every VICI in existence came from `ledger::mint_to` (`services/ledger.rs:113`).
2. **The minter mints only to registered reserves.** `mint_to` is called from two places, the rebalance (`services/rebalance.rs:135`) and the manual top-up (`api/admin/api.rs:446`), both with the account of a `ReserveRecord`. There is no endpoint that mints to an arbitrary account, and a reserve's account never changes after `add_reserve`.
3. **Every mint is counted.** A successful mint adds its exact amount to the reserve's `lifetime_minted` and pushes a `MintEvent`, in one place that both flows call: `rebalance::settle_mint` (`services/rebalance.rs:29`). The caps and rate limits below are only as good as these two counters: they must equal what the ledger really minted to that reserve. When the ledger's answer does not say whether it minted, nothing is counted and the reserve stays locked until a controller has checked the ledger: see [the three outcomes of a mint](#the-three-outcomes-of-a-mint).
4. **No reserve receives more than its `lifetime_received_maximum`.** Checked before every mint against `lifetime_minted` (`services/reserve.rs:337-353`, `api/admin/api.rs:345-353`).
5. **The 1,000,000,000 VICI commitment is the sum of those maximums.** The minter does not check the sum: `scripts/init.reserves.sh` does, once, when the reserves are registered. `remove_reserve` discards a reserve's counters, and `update_reserve` can raise or clear a maximum, so both are owner decisions about supply, not housekeeping.
6. **One mint at a time per reserve.** `reserve_mint_inflight` holds the reserve id from before the first `await` until the commit (see [the mint pattern](./patterns.md#mint)).
7. **Only a controller can cause a mint or change a rule.** Every update that writes or mints is `guard = "caller_is_controller"`; the hourly timer is the only other source of mints.

## Units

- **Amounts are base units in a `candid::Nat`**, end to end: arguments, state, ledger calls, results. The minter never sees whole tokens and never reads the decimals; every threshold and cap in a `ReserveConfig` is already in base units.
- **One VICI is `10^8` base units.** The decimals are set once, when the ledger is installed (`DECIMALS=8` in `scripts/build.ledger.args.sh`), and are the default of `scripts/init.reserves.sh`, which turns whole tokens into base units with `MULT = 10^DECIMALS`. The whole supply is `10^17` base units.
- **Shell arithmetic is signed 64-bit.** `10^17` fits; the same script with 10 or more decimals would overflow silently. Any number added to a script is checked against that bound.
- **Time is nanoseconds in a `u64`**, from `ic_cdk::api::time()`, in fields named `_ns`. A month is 30 days and a year 365 days (`WINDOWS`, `services/reserve.rs:41-47`).

## Fees

- **A mint pays no fee.** `mint_to` sends `fee: None` (`services/ledger.rs:124`): a transfer from the minting account creates tokens and the reserve receives exactly `amount`. That equality is what lets `lifetime_minted` count ledger supply; never add a fee to a mint or subtract one from the amount recorded.
- **The ledger's transfer fee is `100_000` base units** (0.001 VICI), `TRANSFER_FEE` in `scripts/build.ledger.args.sh`, sent at install and again in every ledger upgrade argument. It applies to transfers between accounts; the minter never pays or collects it and holds no balance.
- **The minter does no burn accounting.** For the ledger a transfer to the minting account is a burn; `lifetime_minted` is gross and never goes down.

## Rounding

There is none, and it must stay that way.

- The Rust code never divides an amount. Deficits and budgets are sums, differences and comparisons of `Nat`.
- A `Nat` subtraction that would go negative panics, so every subtraction sits behind a `>` check on the same two values (`services/reserve.rs:175-179`, `:287-295`, `:320-321`, `:338-339`).
- Rates are compared by cross-multiplying, `limit_large * hours_small < limit_small * hours_large`, never by dividing a limit by a duration (`services/reserve.rs:79-82`).
- The scripts only multiply integers. Fractions of a token are written as whole tokens before the multiplication (`112500000`, not 112.5 million times something).

A rule that needs a ratio (a percentage, a pro-rata share) is a new kind of rule here: say which way it rounds and who gets the remainder, in the PR, before writing it.

## Order of operations

### Rebalance (`services/rebalance.rs:73`)

1. **Lock and snapshot**, one borrow: the reserve exists, its id goes into `reserve_mint_inflight` (already there: `ReserveOperationInProgress`), and the flow clones the ledger id, the config, `lifetime_minted`, `mint_events` and the global policy (`:74-90`).
2. **Read the balance** from the ledger (`:92`).
3. **Compute** with `reserve::compute_rebalance` (`services/reserve.rs:253`): `MintingDisabled` is an error; a disabled reserve or one with `allow_auto_rebalance = false` is `Skipped`; the raw amount is the larger of the cyclical deficit `target_balance - balance` and the lifetime deficit `lifetime_received_minimum - lifetime_minted`; then the caps, in this order: `max_topup_per_rebalance`, room under `max_balance`, room under `lifetime_received_maximum`, the global `max_mint_per_operation`.
4. **Rate limits, as a soft cap**: read `now`, shrink the amount to `available_mint_budget`, skip if the budget is zero (`:112-131`).
5. **Mint** with memo `rebalance:{id}` (`:133-135`).
6. **Settle**, one borrow, with `settle_mint` (`:29`, called at `:137`): what happens to the lock and the counters depends on [the outcome of the mint](#the-three-outcomes-of-a-mint). After a mint: release the lock, add the amount to `lifetime_minted`, push a `MintEvent` stamped with the `now` of step 4, prune events older than a year.

An error in steps 2 to 4 releases the lock and records nothing.

### Manual top-up (`api/admin/api.rs:367`)

1. **Idempotency, lock and snapshot**, one borrow: a `Completed` key returns the stored response without minting; a `Pending` key is `IdempotencyOperationInProgress`; then the reserve exists, the lock is taken and the key is stored as `Pending` (`:372-416`).
2. **Validate**, same message, no `await` before it: minting enabled, reserve enabled, `allow_manual_topup`, the global `max_mint_per_operation`, `lifetime_minted + amount <= lifetime_received_maximum`, and the rate limits as a hard check (`validate_manual_topup_inputs`, `:317`). The amount is exact: this path rejects, it never shrinks. It does not read the ledger balance.
3. **Mint** with memo `topup:{id}:{key}`, or `topup:{id}` without a key (`:440-446`).
4. **Settle**, one borrow, with `settle_manual_topup` (`api/admin/manual_topup.rs:32`): the lock and the counters through `settle_mint`, as the rebalance does, and the key by the outcome. After a mint the key is stored as `Completed` with the block index.

A failed validation calls `rollback_manual_mint_begin` (`:264`): lock released, `Pending` key dropped.

### The three outcomes of a mint

`ledger::mint_to` returns `Result<Nat, MintError>` (`services/ledger.rs:113`), and the two settle functions give every outcome an answer for the lock, the counters and the key:

| Outcome                     | When                                                                                                                         | Lock     | Counters                   | Manual key                    |
| --------------------------- | ---------------------------------------------------------------------------------------------------------------------------- | -------- | -------------------------- | ----------------------------- |
| Minted (`Ok`)               | The ledger answered with a block index, or with `Duplicate`                                                                  | Released | Amount added, event pushed | `Completed`                   |
| `MintError::NotMinted`      | The call never left or was rejected before the ledger ran (`is_clean_reject`), or the ledger answered with a `TransferError` | Released | Unchanged                  | Dropped, a retry may reuse it |
| `MintError::OutcomeUnknown` | Any other failed call (the ledger trapped or stopped, an unknown system error) or a reply that does not decode               | **Kept** | Unchanged                  | **Kept `Pending`**            |

After an unknown outcome the tokens may exist. The reserve stays locked, so nothing can mint to it against counters that may be short, and a retry with the same key cannot mint twice. A controller reads the ledger (the memo names the operation), then calls `release_stuck_mint_state`. The steps for the operator are in [`src/minter/README.md`](../../src/minter/README.md). Sorting a new kind of failure into the wrong row is a money bug: when in doubt it is `OutcomeUnknown`.

### What a change here must keep

- The counters move only in the commit, and only by the amount handed to `mint_to`.
- Nothing between the lock and the commit trusts state read before an `await` to still be current, except the snapshot it took on purpose. The config and policy a mint uses are the ones read at the lock.
- Every way out of the flow, including every way the ledger call can end, has a decided answer for the lock, the counters and the idempotency key. Write those answers in the PR.

## Rate limits

- Five optional rolling windows per reserve: hour, day (24 h), week (7 d), month (30 d), year (365 d). Usage in a window is the sum of the `MintEvent`s with `timestamp_ns >= now - window` (`services/reserve.rs:148`).
- A config is valid only if each larger configured window allows a strictly lower rate than the next smaller one (`validate_rate_limits`, `services/reserve.rs:69`).
- The rebalance shrinks to the tightest remaining budget; the manual top-up fails with `RateLimitExceeded`.
- Events older than a year are pruned after each mint, so no window can be longer than a year without changing `prune_old_events`.

## Calls to other canisters

- The minter calls one canister, the ledger in `State.ledger_id`, with two methods, both in `services/ledger.rs`, with no cycles attached: `icrc1_balance_of` with `Call::bounded_wait`, because a read that times out is safe to drop, and `icrc1_transfer` with `Call::unbounded_wait`, because the minter must learn what the ledger did with a mint. A new call goes in that file, or in a sibling client for another canister, never inline in a flow.
- `ledger_id` is set at install and is never changed by an endpoint.
- A failed balance read becomes `MinterError::LedgerError` with the context in the message (`services/ledger.rs:22-32`). A failed transfer call is sorted into `NotMinted` or `OutcomeUnknown` by `transfer_call_failed` (`:71`), and the ledger's reply, decoded or not, by `transfer_reply_outcome` (`:87`); only at the edge of the API does a `MintError` become a `MinterError` (`:51`). A ledger `TransferError::Duplicate` is returned as success with the original block (`:96`).
- The memo is cut to 32 bytes, the ledger's default memo limit (`services/ledger.rs:119`), and `created_at_time` is the minter's `time()` at the call (`:126`).
- No `STATE` borrow is held across an `await`, and the canister keeps running other messages while it waits: that is why the lock exists.

## Upgrades

- `pre_upgrade` Candid-encodes the whole `State` and writes it to stable memory as a 4-byte little-endian length followed by the payload (`state.rs:58`). If it traps, the upgrade is cancelled and the old code keeps running.
- What an upgrade does to the state is decided in one pure function, `state::state_after_upgrade(arg, stored)` (`state.rs:130`), from the argument and from what `read_stored_state` found in stable memory: `Empty` (never written), `Unreadable` or `Valid` (`state.rs:86`, `:97`). `post_upgrade` only applies the answer or traps with it (`lib.rs:56-64`), and a trap cancels the upgrade: the canister keeps its old code and its state.

  | Argument  | Stable memory           | Result                                                                                 |
  | --------- | ----------------------- | -------------------------------------------------------------------------------------- |
  | `Upgrade` | `Valid`                 | the stored state is restored                                                           |
  | `Upgrade` | `Empty` or `Unreadable` | trap                                                                                   |
  | `Init`    | `Empty`                 | a fresh state with the given ledger id (the first install over a placeholder canister) |
  | `Init`    | `Valid` or `Unreadable` | trap: `Init` never discards a state                                                    |

- An upgrade of a live minter always carries `Upgrade`, and the generated `out/build.minter.args.did` is read before any deploy. Bytes that do not decode are treated as a state, not as nothing: they may be a state a type change made unreadable. Starting over on purpose is a reinstall, never an argument.
- Every type reachable from `State` is a stored format; see [stable state](./patterns.md#stable-state) and the [persisted-type recipe](./workflows/change-persisted-type.md).
- The locks (`reserve_mint_inflight`) and the `Pending` idempotency keys are part of `State` and survive an upgrade. A minter upgraded while a mint is waiting on the ledger comes back with that lock set; `release_stuck_mint_state` clears it, after the owner has checked on the ledger what was minted.
- Timers do not survive: `init` and `post_upgrade` both arm the hourly rebalance (`services/timer.rs:18`), so the first automatic rebalance is one interval after an upgrade.
- A reinstall is not an upgrade. `reinstall:minter:prod` resets the counters; `reinstall:ledger:prod` erases every balance and the whole history. Never run them.
- On the ledger, the decimals and the minting account are install-time only; the symbol, the name, the fee, the logo and the feature flags are sent again with every upgrade (`scripts/build.ledger.args.sh`).

## Numbers that are decisions

Reserve caps and daily budgets (`scripts/init.reserves.sh`), the token's decimals and fee (`scripts/build.ledger.args.sh`), `REBALANCE_INTERVAL` (`services/timer.rs:8`), the window lengths (`WINDOWS`, `services/reserve.rs:41-47`) and the defaults of `GlobalPolicy` (`model.rs:177`) move supply or its pace. An agent proposes a change to one of them and the owner picks; see [governance](./governance.md#never-without-an-explicit-ask).

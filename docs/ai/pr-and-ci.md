# PRs and CI

## Scope

One purpose per PR, each opened from `main` and mergeable in any order; stack only when one PR needs the other's code. These are rules [2 (scoped)](./code-standard.md#2-scoped) and [3 (parallel, not stacked)](./code-standard.md#3-parallel-not-stacked) of the code standard.

## Title

Conventional commits: `type(scope): description`, lowercase, imperative, no trailing period. The scope is required: the `pr-checks` title check rejects a title without one. The PR is squashed, so its title becomes the commit on `main`.

- Types the check accepts: `feat`, `fix`, `perf`, `deps`, `revert`, `docs`, `style`, `chore`, `refactor`, `test`, `build`, `ci`.
- Scopes seen: `scripts`, `deps`, `pr-checks`, and Dependabot's `cargo-deps`, `cargo-deps-dev`, `npm-deps-dev`, `rust`, `github-actions`. Use `minter` for canister code, `scripts` for scripts, `ai` for agent docs.
- Examples from the history: `fix(scripts): never use the deploying identity as the ledger minting account`, `ci(pr-checks): run the org-wide pull request checks`.

## Body

Fill the sections of [`.github/pull_request_template.md`](../../.github/pull_request_template.md): Summary, Risk Classification, Linked Artifacts, Checklist, Evidence of Verification.

- Risk follows [the scale in governance.md](./governance.md#risk-levels): any change under `src/minter/src/` is at least Medium; a change to minting, locks, idempotency, caps, guards or persisted types is High.
- A High change says, rule by rule, what it does to the invariants of [`domain.md`](./domain.md).
- Linked Artifacts holds real links (an issue, the PR this one follows) or the word "None". The template's `file:///` placeholders never stay in.
- Evidence lists the commands run and their result (`cargo test`: 42 passed), and for an API change the `minter.did` diff.
- Call out any protected path touched (see [governance.md](./governance.md)).
- No AI attribution lines. Do not start a body line with `Test:` or `Fix:`.
- A security or money finding is written like any other defect, in the open; see [governance](./governance.md) for the one case that waits for its fix.

## Local gates

Run before opening a PR:

```bash
npm ci
npm run format                  # then commit what it changed
npm run lint                    # prettier check, workspace deps, did, zizmor, clippy, shellcheck
cargo test --locked -p minter   # not in CI
npm run did                     # when an endpoint or a Candid type changed; commit minter.did
npm run build                   # when Cargo.toml, Cargo.lock or the build scripts changed
```

`npm run format` needs the nightly in `dev-tools.json` (rustfmt runs with unstable options), cargo-sort and shfmt; `npm run lint` needs yq, zizmor and shellcheck; `npm run did` needs candid-extractor. `scripts/setup <tool>` installs each at its pinned version.

## Quality gate

`npm run lint` fails on size and smell, not only on style. Each limit for new code lives in one place; read the number there:

| Check                                         | Limit lives in                                                               |
| --------------------------------------------- | ---------------------------------------------------------------------------- |
| Lines per function                            | `clippy.toml` `too-many-lines-threshold`                                     |
| Cognitive complexity per function             | `clippy.toml` `cognitive-complexity-threshold`                               |
| Arguments per function                        | `clippy.toml` `too-many-arguments-threshold`                                 |
| Block nesting                                 | `clippy.toml` `excessive-nesting-threshold`                                  |
| No `unwrap`, `expect`, `panic!` outside tests | `Cargo.toml` `[workspace.lints.clippy]`, `allow-*-in-tests` in `clippy.toml` |
| Lines per `.rs` file                          | `MAX_LINES` in `scripts/lint.file-size.sh`                                   |
| Size of each pinned function                  | `BASELINE` in `scripts/lint.fn-size.sh`                                      |

Code that was over a limit when the gate was added is pinned, and the pins only go down:

- A pinned function carries `#[expect(clippy::<lint>, reason = "baseline, pinned in scripts/lint.fn-size.sh")]`, and its measured value is a row of `BASELINE` in `scripts/lint.fn-size.sh`. The script measures each pinned function with clippy and fails if the value grew (split the function) or shrank (lower the pin). Once a function is under the limit, clippy no longer fires and the `expect` fails the build: delete it and its `BASELINE` rows in the same PR.
- A file over `MAX_LINES` is a row of `BASELINE` in `scripts/lint.file-size.sh`, with its size when the gate was added rounded up to the next 50. The script fails if the file grows past its cap, if the cap is 50 or more above the file (lower it), or if the file is back under `MAX_LINES` (remove the row).
- Never raise a limit, add an `expect` for these lints or add a baseline row to get a PR green: split the function or the file (rule 11, respect CI).

## CI

- `.github/workflows/checks.yml` on every PR, push to `main`, `v*` tag and merge group:
  - `format`: runs `npm run format`; on a PR where the release bot token is available it commits what changed (`🤖 Apply formatting changes`); without the token (fork PRs, missing variable or secret) or outside a PR it fails if any file changed.
  - `lint`: runs `npm run lint`. It restores `~/.cargo/registry`, `~/.cargo/git` and `target` (key: `Cargo.lock`, every `Cargo.toml` and `rust-toolchain.toml`, so a feature change that leaves `Cargo.lock` alone still saves a new cache) so clippy does not rebuild every dependency, and only a push to `main` saves them (`actions/cache/restore` and `actions/cache/save`, as in icdc-core): no pull request, merge queue or tag run can write a cache that a later run restores.
  - `checks-pass`: fails unless both jobs succeeded. The repository's `checks` ruleset requires it.
- `.github/workflows/pr-checks.yml` on every PR and merge group: calls the org-wide pull request rules in `ViciApp/.github` (`.github/workflows/pull-request.yml`, the one copy every ViciApp repository runs): a Conventional Commit title with a scope, and no empty change, checked again for each merge queue entry. The org `baseline` ruleset requires its `pr-checks / pass`, a pull request for every change to `main`, and a Copilot review.
- `main` merges by squash through the merge queue (this repo's `merge-queue` ruleset). Queuing a PR is merging it: only the owner does it, and an agent never enables auto-merge.
- Not in CI: `cargo test`, `npm run build`, and a check that `minter.did` matches the code. Those are on you.
- `.github/workflows/release.yml` on a `v*` tag or a published release: builds the minter wasm, downloads ledger and index, and attaches the wasm and `.did` files to the GitHub release that vici-app pins.
- Nothing deploys from CI. An agent opens the PR and stops there.

## After CI fails

- `format` failed: run `npm run format` locally, commit the result.
- `lint` failed: fix the code. Never add `#[allow]`, never relax `[workspace.lints]` or a script to get green (rule 11, respect CI).
- `pr-checks` failed: fix the title, or the PR has become empty against `main`.

## Updating a PR

Add commits; never force-push, amend or rebase a pushed branch. Bring `main` in with a merge. Answer every review comment, Copilot's included: fix it, or say why not, then resolve the thread.

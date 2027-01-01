# Contributing to ThinkWatch Core

## Open PRs against `main`

```bash
gh pr create --base main --head your-branch
```

`main` is the only long-lived branch. Every PR lands on it, and a
release is a tagged commit on it rather than a separate line, so the
base GitHub pre-fills is the one you want.

There used to be a `dev` branch in between, and a bot that asked you to
retarget onto it. Both are gone. With one branch there is nothing to
keep in sync and no window in which a fix is merged but not yet
releasable; the `dev` branch's last act was to sit still for five days
while thirty-five commits landed on `main` without it.

## Sign the Contributor License Agreement once

Your first pull request to this repository gets a comment from a bot
asking you to sign the [Contributor License Agreement](CLA.md)
([Chinese translation](CLA.zh-CN.md)). Read it, then reply on the pull
request with exactly:

```text
I have read the CLA Document and I hereby sign the CLA
```

That is the only time. The signature is recorded in this repository and
covers all your later pull requests here. If the check stays red after
you sign, comment `recheck`.

You keep the copyright in your contribution; the agreement grants the
project the right to license it under any terms, including commercial
ones.

## What this repository is

A set of crates, and the `twcore` binary built from them. `bin/twcore` is
a complete gateway and the thing to run when you want to see behavior:

```bash
cargo run -p twcore -- init     # write an initial config.yaml
cargo run -p twcore -- check    # validate only, don't start
cargo run -p twcore -- serve    # start the gateway and control plane
```

Two products are built on these crates.
[ThinkWatch Lite](https://github.com/ThinkWatchProject/ThinkWatch-Lite),
the desktop app, bundles `twcore` as its gateway and can also connect to
one running on a server.
[ThinkWatch Enterprise](https://github.com/ThinkWatchProject/ThinkWatch)
depends on exactly four of the crates, `tw-dialect`, `tw-guard`,
`tw-breaker` and `tw-bedrock`, and CI checks that it still compiles against
every change to them. A change here reaches every installation of the app and
every server running `twcore`, and a change to those four crates reaches
ThinkWatch Enterprise as well, so "it works for my case" is not the bar.

What is *not* here: adopting AI clients, editing their MCP servers and
scanning their configuration. Those change files on the machine the
desktop app runs on, so they live in the desktop app (its `tw-adopt` and
`tw-scan` crates), and the only control-plane endpoint they use is
`POST /clients/{id}/key`, which issues a client its own gateway key.

## Runtime text

Core-authored runtime text is written in English. Use a stable message
code and named arguments for messages the clients translate. Built-in
security rules expose stable IDs, group slugs, and English display text.
Client applications own the translations for those IDs and slugs. Rule
patterns, user-supplied names, and upstream text retain their original
language.

## Commit messages

Conventional Commits (`fix(scope): subject`), in **English** — this is a
public repository and the history is documentation.

Say *why* in the body, not just *what*; the diff already shows what
changed. A commit explaining the reasoning behind a non-obvious choice
saves the next person from re-deriving it or "fixing" it back.

## Before you open the PR

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
./scripts/smoke.sh
```

Building `tw-plugin` needs an LLVM clang that targets WebAssembly; the README's
"Build and test" says how to install one. If you changed
`crates/tw-plugin/guest`, which is not a workspace member, check it on its own
as well (on macOS with Homebrew's LLVM):

```bash
cargo fmt --manifest-path crates/tw-plugin/guest/Cargo.toml -- --check
CC_wasm32_unknown_unknown="$(brew --prefix llvm)/bin/clang" \
AR_wasm32_unknown_unknown="$(brew --prefix llvm)/bin/llvm-ar" \
  cargo clippy --manifest-path crates/tw-plugin/guest/Cargo.toml --target wasm32-unknown-unknown \
  --target-dir target/tw-plugin-guest -- -D warnings
```

Warnings are errors, and relaxing that on CI is the same as removing it.
The toolchain is `stable`, so a newer stable than your local one can
surface lints you cannot reproduce — `rustup update stable` before
blaming CI.

A change to a `Cargo.toml` or to `Cargo.lock` also runs the Audit
workflow: `cargo deny check advisories`, configured in `deny.toml`, fails
on any RustSec advisory against a crate in the lock file. It runs daily
on `main` as well, so an advisory published against a dependency that is
already shipped turns up without anyone touching the dependencies.

`scripts/smoke.sh` runs the real binary against a real socket and a real
data plane, talking to the control plane through `twcore call` (every
control connection starts with a Noise handshake, so curl cannot). **It catches what unit tests structurally cannot** — file
permissions, socket path limits, an endpoint that simply isn't
registered, a config field silently swallowed. This project's first four
real bugs were all in those seams. Tests that hit the live network are
marked `#[ignore]` and don't run in CI.

### Rerunning CI

Linux runs every package. The platform-independent packages in `ONCE`
in `scripts/ci_reuse.py` run there once. Keep packages with platform
behavior off this list. All three platforms run Clippy on all targets,
separate gateway and control-plane suites, and a workspace job that
includes CLI handover tests and a real binary smoke test. New packages
run on all three by default. The required `check` job
collects the results. Use `gh run rerun <run-id> --failed` after diagnosing
a transient failure. A successful group keeps its result.

PRs always run the full suite. On a push, CI can reuse the platform and source checks
of a successful PR from this repository merged into `main` in the last
24 hours. It checks the merge commit and the Git tree recorded by the PR
runner. Missing evidence or a changed pricing snapshot runs every group.
Run CI manually to force fresh checks and refresh main's dependency caches.
The enterprise compatibility job has separate inputs. The release audit,
native builds and self-tests always run.

## Things that are load-bearing

A PR that breaks one of these will be asked to change, regardless of how
clean the diff is:

- **Never echo a real secret** — not in the UI, a diff, a log, an event,
  a diagnostic bundle, or a test fixture. Masking happens before it
  leaves the process.
- **Never present an estimate as exact.** Cost is three states —
  measured, estimated, and no price at all. Treating the third as 0
  makes a total quietly wrong with nothing to signal it.
- **Observation must never block forwarding**. Storage, pricing,
  and scanning run off bounded channels; a full channel drops the
  observation rather than delaying the request.
- **Report, never auto-delete**. The scanner has no write path,
  and there's a test that reads the product code to prove it.
- **Anything that bypasses the main pipeline re-applies its
  protections.** Replay came close to being a legitimate way around
  redaction.
- **One door into the control plane.** Every transport (unix socket,
  Windows loopback port, and the remote control port) hands its
  connections to the same handshake before HTTP. The control key never
  leaves through the control plane and cannot be changed through it.

## The plugin sandbox

Script plugins run in `tw-plugin`: QuickJS-ng, from the pinned `rquickjs-sys`
crate, compiled to `wasm32-unknown-unknown` and run by Wasmtime. Its
`build.rs` does three things on every build, and nothing is committed or
downloaded:

1. **Compile the guest** (`crates/tw-plugin/guest`, outside the workspace,
   with its own `Cargo.lock`) with the clang it finds. The module may import
   two functions, a log line and the clock; the build fails if it imports
   anything else.
2. **Snapshot it.** It runs the bridge script (`src/bridge.js`) once inside the
   module and writes the initialized memory back into it, so every sandbox
   starts with QuickJS already set up.
3. **Precompile it** with Cranelift for the target being built, cross targets
   included. The binary embeds the result and contains only Wasmtime's
   runtime, no compiler.

Wasmtime is pinned to one exact version both as a dependency and as a
build-dependency: a precompiled module only loads in the Wasmtime version, and
with the settings (`src/engine.rs`), it was compiled with. Upgrade both
together.

Only `tw-gateway` and `twcore` may depend on `tw-plugin`.
`crates/tw-plugin/tests/boundary.rs` fails when a crate that Lite or
Enterprise builds reaches it, because their builds would suddenly need clang.

## The configuration reference

`docs/config.md` and `docs/config.zh-CN.md` are written by hand, except the
field tables and the built-in rule lists: everything between
`<!-- generated: … -->` and `<!-- /generated -->` is rendered from
`crates/tw-config/tests/manual/schema.rs`, and
`cargo test -p tw-config --test manual` fails when the two differ.

That file declares every section of `config.yaml` against its Rust type, and
the test checks the declaration against the code rather than trusting it:

- **Field names** come from serde itself (a probe deserializer records the
  names a derived `Deserialize` asks for), so a field added to a config
  type and not to the manual fails with the field's name.
- **Defaults are proven.** A declared default is written into a minimal
  section and parsed; it has to mean the same as leaving the field out. A
  field marked required has to fail without it.
- **Enum values** (`protocol`, `mode`, `type` …) are read from serde, not
  copied.
- **Examples** in the manuals are parsed as configuration.

When you change a config type, add or change its row (English and Chinese),
then regenerate:

```bash
UPDATE_CONFIG_DOCS=1 cargo test -p tw-config --test manual
```

A section that is designed but not in the code yet is declared as
`Ty::Pending`: it is rendered, and the test fails as soon as the code starts
reading that field, so the declaration gets switched to the real type.

## The price list

Prices come in two layers.

- **The default price table** is LiteLLM's public dataset. A pinned
  snapshot is embedded in `crates/tw-pricing`, so a fresh install and an
  offline machine have one. Update steps are in
  `crates/tw-pricing/data/PROVENANCE.md`, and a CI test compares the
  snapshot against the hand-checked `data/verified.yaml` row by row. At
  runtime the control plane refreshes the table once a day (unless
  `pricing.auto_update: false`) and saves it as `model_prices.json` beside
  `config.yaml`. Whichever of the two is newer prices requests.
- **Price sheets** live in `config.yaml` under `pricing.sheets`: a
  multiplier over the default table, plus per-model overrides with every
  field written out (dollars per million tokens; nothing is inferred at
  pricing time). An upstream picks a sheet with `pricing:`. Without one,
  the default table applies.

A refresh or an edited sheet changes the price of requests from then on,
never of the ones already recorded. Each request stores its cost and where
the price came from: the default table and its date, a sheet's multiplier,
or a sheet's override. "Yesterday's number doesn't match today's" is then
answered on the request itself.

## Cutting a release

After a successful release of the current `main` commit, a separate workflow
warms five native caches for the next release. It can also run manually.
Only its trusted default-branch builds save dependencies. Changes to the
warmup workflow or shared build action also exercise it on PRs, read-only.
Tags always compile the actual workspace against the refreshed pricing
snapshot, even on a cache hit. A missing cache just means a cold build.
The warmup has no publication step and never gates a release.

`twcore` ships inside the desktop app, and on its own for servers, so
"which build is in there" has to be a fact somebody can check rather than
whatever sat in a `target/` directory that afternoon.

1. Bump `version` in the workspace `Cargo.toml`, add
   `release-notes/X.Y.Z.md` if the release page should carry a summary
   (see below), and land both on `main`.
2. Tag that commit `vX.Y.Z` and push the tag.
3. `release.yml` runs Core CI and the dependency audit for the tagged
   commit. CI and the release binaries use the same refreshed pricing
   snapshot. It builds `twcore` for every target below and checks that
   each binary is built for its target and, where the runner can execute
   it, that it starts and reports the version on the tag. The Windows
   arm64 binary is cross-compiled on an x64 runner, so only the machine
   field in its PE header is checked. The Linux binaries are also checked
   to need glibc 2.35 at most (Ubuntu 22.04). Once every target has
   built and CI and the audit have passed, a single job attaches the
   binaries to a GitHub Release, each with a `.sha256` (`<sha>  <file>`).

| Target | Files |
|---|---|
| `aarch64-apple-darwin` | `twcore-aarch64-apple-darwin` |
| `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | `twcore-<target>.exe` |
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | `twcore-<target>`, and `twcore-<target>.tar.gz` holding the binary, `twcore.service` and `LICENSE` |

The bare binaries are what the desktop app's pipeline bundles and what
`twcore upgrade` downloads. The Linux tarballs are what
`scripts/install.sh` installs on a server; they carry the systemd unit so
the unit and the binary come from the same commit. The file names are a
contract with both: `twcore upgrade` has a test that reads `release.yml`.

The release is titled `ThinkWatch Core X.Y.Z`. Its text, in English, is
written by `scripts/release_notes.py` in this order:

1. `release-notes/X.Y.Z.md`, when that file exists: a summary of the
   release in paragraphs or lists, without a top-level heading. It goes
   in with the version bump, because the tag fixes what the tree
   contains.
2. A table of the files for each platform.
3. The commands that install this version on a server and switch an
   existing installation to it.
4. How to verify a download against its `.sha256`.
5. GitHub's list of the pull requests merged since the previous release.

The text is written when the release is created. A release that already
exists keeps its text, so re-running the job does not add to it, and a
correction after publishing is made on the release page itself. CI runs
`python3 scripts/release_notes_test.py`, which checks the script against
`release.yml` and renders every file in `release-notes/`.

To try a change to `release.yml` without publishing, run it by hand on
your branch (`gh workflow run release.yml --ref <branch>`): it builds and
checks everything, leaves the files as the run's artifacts, shows the
release text in the run's summary, and publishes nothing.

The desktop app pins `tw-api` (and the few other crates it uses:
`tw-types`, `tw-yaml`, `tw-guard`, `tw-watch`, `tw-link`) to the same tag
and bundles the binary from that release. Those two have to come from one
commit: the binary speaks a protocol, and the app compiles a mirror of it.

On macOS, Apple silicon only, deliberately. An Intel user downloading a
file that will not open is worse served than one who finds no download
at all; supporting them means a universal binary, which is its own
decision.

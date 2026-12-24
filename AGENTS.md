# Agent guide: avatar-generator

Self-hosted RoboHash avatar generator. Axum 0.8 + Leptos SSR
(`crates/avatar-leptos/`), SeaORM + PostgreSQL for avatar metadata and PNG
bytes, server-rendered HTML, static files in `static/`. One binary; the
optional hydration bundle is the only WASM.

## Stack policy (owner, 2026-12-24)

- This app uses Leptos + Axum + SeaORM + PostgreSQL.
  `crates/avatar-workers/` is a separate Cloudflare Workers/R2 deployment and
  does not use PostgreSQL or SeaORM.
- Do not add another storage backend or start a front-end rewrite on your own.
  A migration lands as vertical slices with the same routes, tests and coverage
  gate green.
- TypeScript over JavaScript for new front-end code outside Rust; prefer
  server-side HTML over a new `.js` file. Never PHP.

## Layout

The root `Cargo.toml` is a virtual workspace. All Rust crates live as siblings
under `crates/` and are named after their package; the Worker keeps its own
workspace and is excluded from the root one.

- `crates/avatar-generator/src/main.rs` process bootstrap; `src/lib.rs` router
  and shared state.
- `crates/avatar-generator/src/handlers.rs` HTTP handlers; keep them thin:
  parse, call a pure function, map the result to a status.
- `crates/avatar-generator/src/api.rs` public `/api/v1` handlers, parsing,
  cache, JSON error mapping and `utoipa`/`utoipa-axum` OpenAPI generation.
- `crates/avatar-generator/src/tls.rs` installs the rustls aws-lc-rs provider
  with `X25519MLKEM768` preferred; `LICENSE` is the MITNC-1.0 license.
- `crates/avatar-e2e/` separate Rust workspace with the end-to-end suite
  against the real server, PostgreSQL and a mock RoboHash upstream; it drives
  headless Chromium over CDP and enforces 100% line coverage for
  `static/app.js` and `static/hydrate.js`. `make e2e` builds the app and
  Leptos bundle first.
- `crates/avatar-generator/src/models.rs` pure validation, limits and view
  models.
- `crates/avatar-generator/src/store.rs` PostgreSQL store through SeaORM;
  `src/entity/` entities and `src/migration/` migrations; `src/upstream.rs`
  RoboHash client; `src/security.rs` headers middleware; `src/rate.rs` limiter;
  `src/proxy.rs` trusted-proxy parsing; `src/config.rs` env config;
  `tests/` HTTP-level tests backed by PostgreSQL (`public_api.rs` covers the
  public API).
- `compose.yaml` runs PostgreSQL 17 and the app for local development or tests.
- `crates/avatar-leptos/` `avatar-leptos` workspace crate: SSR index page, page
  copy, the generate server function, hydration entry and the `/__leptos` slice
  page. The root app renders `/` through it and serves `/pkg` when
  `cargo leptos build` has produced the bundle.
- `crates/avatar-workers/` Cloudflare Workers deployment (Rust, R2 + metadata
  session records, own cargo workspace): `crates/avatar-workers/README.md` has
  the bindings, `crates/avatar-workers/ACCEPTANCE.md` the checklist and its
  divergences. Its checks are separate from this ladder.
- `static/` shared by the app and the Worker build and served as-is.
- `rust-toolchain.toml` pins the stable Rust toolchain, rustfmt, Clippy and
  the wasm32 target.
- `Makefile` has `check` (complexity, format, Clippy, tests), `complexity`
  (cyclomatic limit via `rust-code-analysis-cli`), `coverage` (100% Rust line
  gate), `e2e` (Rust browser and HTTP flows plus 100% JS line gate) and
  `coverage-all` (both).
  `clippy.toml` sets the Clippy cognitive complexity (20) and function length
  (100) thresholds; `.githooks/pre-commit` runs `make complexity`.

## Validation ladder

Run the cheapest rung that proves the change, in this order:

Tests and coverage need PostgreSQL: `docker compose up -d db` and
`export DATABASE_URL=postgres://avatar:avatar@localhost:5432/avatar_generator`
(or point at a disposable test database).

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `make complexity`, which fails when any Rust function exceeds cyclomatic
   complexity 10 (override with `COMPLEXITY_MAX=5`; Rust counts `?` and
   `match` arms, so Radon rank A is not a practical Rust ceiling)
4. The test that covers the change, then `cargo test --workspace --all-targets`
   (`cargo nextest run --workspace` when installed)
5. Coverage: `make coverage` runs `cargo llvm-cov` for both crates and fails
   on any `DA:<line>,0` outside `src/main.rs` and `/registry/`. `make check`
   runs 1 to 4. E2E: `make e2e` requires PostgreSQL, `cargo-leptos`, and
   Chromium or Google Chrome (`E2E_CHROME` overrides detection); `make
   coverage-all` runs Rust and E2E coverage gates.
   After switching Rust toolchains, remove `target/llvm-cov-target` first;
   `cargo-llvm-cov` 0.9.1 can mix binaries from the old cargo build layout.

Clippy's `all`, `pedantic`, `nursery` and `cargo` groups are denied in
`Cargo.toml` for both workspaces. Refactor the finding instead of adding an
allow; the only exception is `multiple_crate_versions`, which tracks upstream
duplicate dependency versions. `clippy::restriction` is not enabled as a group
because Clippy itself warns that it is not meant to be used that way.
`cognitive_complexity` and `too_many_lines` are enabled individually with the
thresholds in `clippy.toml`.

CI runs fmt, clippy, the complexity gate, the full suite, the 100% line
coverage gate, the Leptos and Worker builds, and `cargo audit`. Install tools
with `cargo binstall cargo-nextest cargo-llvm-cov cargo-audit
rust-code-analysis-cli` instead of compiling them.

Optional linker speed-up on Linux, only where `mold` is installed; never commit
a linker the machine does not have:

```toml
[target.x86_64-unknown-linux-gnu]
rustflags = ["-C", "link-arg=-fuse-ld=mold"]
```

## Code rules

- Typed errors: `ParseError` and `ValidationError` in
  `crates/avatar-generator/src/models.rs`. Add a variant instead of a new
  `String` error. The HTTP layer converts to text and keeps the
  `{"error": "..."}` body, so messages are part of the contract.
- No `unwrap()` or `expect()` outside `#[cfg(test)]`. Use `?` with a typed
  error or handle the case.
- One rule, one implementation: bounds live in
  `crates/avatar-generator/src/models.rs` constants
  (`MIN_COUNT`, `MAX_COUNT`, `VALID_SIZES`, `MAX_SEED_LEN`, `MAX_TTL_DAYS`);
  handlers and pages reuse them.
- Fail closed and never leak paths, upstream URLs or secrets in a response.
- Small vertical slices: model, handler, page and tests in one pull request.
- Refactor any function above cyclomatic complexity 10 before committing:
  `make complexity` fails on it, and `.githooks/pre-commit` runs the same
  gate when `core.hooksPath` points to `.githooks`.

## Tests

- Unit tests sit next to the code under `#[cfg(test)]`; HTTP behaviour goes in
  `crates/avatar-generator/tests/integration.rs`.
- Coverage must be 100% of measured lines: `make coverage` fails on any
  `DA:<line>,0` in the lcov export outside the process bootstrap `src/main.rs`
  and third-party `/registry/` paths. Never lower the floor, declare a residual
  or add an exclusion to go green. New code ships with a test that would fail
  before the change.
- Tests connect to `DATABASE_URL` and create a unique schema per test, so point
  them at a disposable database.
- E2E tests live in `crates/avatar-e2e/tests` and drive the real binary through headless
  Chromium over CDP; `make e2e` enforces 100% line coverage of `static/app.js`
  and `static/hydrate.js`. The Cloudflare Worker remains a separate workspace
  and check ladder.
- Assert behaviour, not source text.

## Do not touch without the owner

- `.github/workflows/*` secrets, the Docker base image and the CI provider.
- DNS, Caddy and Cloudflare: deploy config lives in `unchain0/vps-light-stack`.
- Generated files: `Cargo.lock` only through `cargo`, `lcov.info` only through
  `cargo llvm-cov`.
- Commits keep the author `unchain0`; no AI attribution trailers.

## Deploy contract

The image is published per commit and pinned by digest; the unit is a quadlet on
the host. Two environment facts make or break rate limiting, so a deploy that
changes them is a behavior change, not a rollout:

- The app's peer is the Caddy process on loopback. Set
  `TRUSTED_PROXY_CIDRS=127.0.0.1/32` and nothing else. With it empty, every
  visitor shares one bucket, because the key becomes the loopback address.
- Cloudflare ranges belong in Caddy (`trusted_proxies` plus
  `trusted_proxies_strict`), never in the app: the app trusts exactly one hop,
  and Caddy is that hop. `TRUST_PROXY` no longer exists in the code.

Rollback is the previous image digest, recorded in `/opt/vps-light-stack`.

After a deploy, prove it from outside: `/healthz` 200, the session cookie carries
`Secure`, the form caps the days at `7`, a second session gets 404 on
`/avatar/{id}` and `/download/{id}`, and `Shared/avatar-rate-spoof-probe.sh`
(with `AVATAR_PROBE=1`) still returns 429 for a request that forges
`X-Forwarded-For`.

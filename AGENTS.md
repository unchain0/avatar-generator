# Agent guide: avatar-generator

Self-hosted RoboHash avatar generator. Axum 0.7 + Askama, server-rendered HTML,
static files in `static/`, avatars and the session index on disk under
`DATA_DIR`. No database, no WASM, one binary.

## Stack policy (owner, 2026-12-09)

- Target stack for Rust web apps is Leptos + Axum + SQLx (Postgres) + Tailwind;
  Dioxus + Axum for web/desktop/mobile; Loco.rs for quick prototypes.
- This app stays on Axum + Askama until a migration is scoped and approved. Do
  not start a front-end rewrite or add SQLx on your own. A migration lands as
  vertical slices (one screen at a time) with the same routes, tests and
  coverage gate green.
- TypeScript over JavaScript for new front-end code outside Rust; prefer
  server-side HTML over a new `.js` file. Never PHP.

## Layout

- `src/main.rs` process bootstrap; `src/lib.rs` router and shared state.
- `src/handlers.rs` HTTP handlers; keep them thin: parse, call a pure function,
  map the result to a status.
- `src/models.rs` pure validation, limits and view models.
- `src/store.rs` disk index; `src/upstream.rs` RoboHash client; `src/security.rs`
  headers middleware; `src/rate.rs` limiter; `src/config.rs` env config.
- `templates/` Askama templates; `static/` served as-is; `tests/integration.rs`
  HTTP-level tests.
- `leptos-slice/` isolated Leptos SSR crate; the app mounts its static page at
  `GET /__leptos` without changing the existing screens.
- `workers/` Cloudflare Workers deployment (Rust, R2 + KV, own cargo
  workspace): `workers/README.md` has the bindings, `workers/ACCEPTANCE.md`
  the checklist and its divergences. Its checks are separate from this ladder.

## Validation ladder

Run the cheapest rung that proves the change, in this order:

1. `cargo fmt --all -- --check`
2. `cargo clippy --all-targets -- -D warnings`
3. The test that covers the change, then `cargo test --all-targets`
   (`cargo nextest run` when installed)
4. `scripts/check.sh` runs 1 to 3 in one go.

CI runs fmt, clippy, the full suite, the coverage gate and `cargo audit`.
Install tools with `cargo binstall cargo-nextest cargo-llvm-cov cargo-audit`
instead of compiling them.

Optional linker speed-up on Linux, only where `mold` is installed; never commit
a linker the machine does not have:

```toml
[target.x86_64-unknown-linux-gnu]
rustflags = ["-C", "link-arg=-fuse-ld=mold"]
```

## Code rules

- Typed errors: `ParseError` and `ValidationError` in `src/models.rs`. Add a
  variant instead of a new `String` error. The HTTP layer converts to text and
  keeps the `{"error": "..."}` body, so messages are part of the contract.
- No `unwrap()` or `expect()` outside `#[cfg(test)]`. Use `?` with a typed
  error or handle the case.
- One rule, one implementation: bounds live in `src/models.rs` constants
  (`MIN_COUNT`, `MAX_COUNT`, `VALID_SIZES`, `MAX_SEED_LEN`, `MAX_TTL_DAYS`);
  handlers and templates reuse them.
- Fail closed and never leak paths, upstream URLs or secrets in a response.
- Small vertical slices: model, handler, template and tests in one pull request.

## Tests

- Unit tests sit next to the code under `#[cfg(test)]`; HTTP behaviour goes in
  `tests/integration.rs`.
- Coverage must be 100% of measured lines: `scripts/coverage-gate.py` fails on
  any line without a test (`docs/coverage-policy.md`). Never lower the floor,
  declare a residual or add an exclusion to go green. New code ships with a
  test that would fail before the change.
- Assert behaviour, not source text.

## Do not touch without the owner

- `.github/workflows/*` secrets, the Docker base image and the CI provider.
- DNS, Caddy and Cloudflare: deploy config lives in `unchain0/vps-light-stack`.
- Generated files: `Cargo.lock` only through `cargo`, `lcov.info` only
  through `cargo llvm-cov`.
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
`Secure`, the form caps the days at `7`, a second session gets 404 on `/avatar/:id`
and `/download/:id`, and `Shared/avatar-rate-spoof-probe.sh` (with
`AVATAR_PROBE=1`) still returns 429 for a request that forges `X-Forwarded-For`.

# Avatar generator on Cloudflare Workers

Rust Worker (`workers-rs`) for the session UI HTTP contract of the Axum
deployment. The `/api/v1` public API is served by the Axum app only:
`/healthz`, `/`, `/generate`, `/preview`, `/avatar/:id`, `/download/:id`,
`/download-all`, `/clear-all`, `/static/*`, `/favicon.ico`, plus a `*/10` cron.

## Layout

- `src/contract.rs`: bounds, validation, seed derivation, records, messages.
  Matches `crates/avatar-generator/src/models.rs`; tests pin the seed vector and
  the upstream URL.
- `src/budget.rs`: `MAX_SUBREQUESTS` accounting and the typed 503.
- `src/waves.rs`: batches split into waves of at most six.
- `src/zipstream.rs`: ZIP built as a stream (stored entries, data descriptors,
  CRC32 computed as bytes pass).
- `src/html.rs`, `src/texts.rs`: the index document and copy, same markup as
  `crates/avatar-leptos/`.
- `src/app.rs`: wasm-only: R2, rate limiters, fetch and cron handlers.

## Bindings

| Binding | Type | Purpose |
| --- | --- | --- |
| `AVATARS` | R2 bucket | PNG bytes at `avatars/<session>/<id>.png` with the session record in the object metadata (≤100 per session); preview cache at `preview/...` |
| `RATE_LIMITER` | Rate Limiting | 60/min per IP on `/generate` |
| `PREVIEW_RATE_LIMITER` | Rate Limiting | 240/min per IP on `/preview` |
| `ARCHIVE_RATE_LIMITER` | Rate Limiting | 10/min per IP on `/download-all` |
| `MAX_SUBREQUESTS` | var | committed as `50` for the Free account; set `10000` on Paid |
| `MAX_UPSTREAM_CONCURRENCY` | var | may lower the hard ceiling of 6 |
| `ROBOHASH_BASE_URL` | secret | upstream renderer; set with `wrangler secret put`, never as a `[vars]` entry (a variable and a secret with the same name fail the deploy with Cloudflare 10053) |
| `TTL_DAYS` | var | default retention, clamped 1..=7 |

Before the first deploy:

```bash
npx wrangler r2 bucket create avatar-avatars   # enable R2 in the dashboard first
npx wrangler secret put ROBOHASH_BASE_URL      # renderer URL, e.g. https://robohash.org
```

Deploy: `npx wrangler deploy` (or `npm run deploy`). Local development:
`npx wrangler dev` after installing `worker-build`
(`cargo install worker-build --locked`).

## Limits the code enforces

- At most six upstream requests in flight; a batch of 25 runs as five waves
  (6+6+6+6+1).
- On the Free plan the working batch is 25 avatars: each one costs a fetch plus
  an R2 put, so `2 × 25 = 50` fits the 50-subrequest budget. The form, the hint
  and the invalid-count message say 25 in both languages.
- A batch is refused before the first fetch when `2 × count` exceeds
  `MAX_SUBREQUESTS`; asking for 50 on Free answers `503` with
  `{"error": "batch needs 100 subrequests but the invocation budget is 50"}`.
- The ZIP never materialises: chunks come from R2 and the central directory is
  written last. Peak memory is one chunk.
- The gallery lists one session prefix (≤100 objects) and reads each record from
  the object metadata, never a global index.
- A generate writes the PNG and nothing else. There is no second store to keep
  in step, so a burst cannot exhaust a per-key write quota (KV Free allows 1,000
  writes a day per account; the Worker previously wrote one index key per
  generate and answered `503` once that quota was spent). A listing failure
  answers `503` with `Retry-After: 1` and logs the error. A `[[kv_namespaces]]`
  entry coming back to `wrangler.toml` fails `cargo test`.
- Objects written before the key change (`avatars/<id>.png`, no `record`
  metadata) are not listed under any session; the cron still removes them at
  their `expires_at`.

## Validation

```bash
cd crates/avatar-workers
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --target wasm32-unknown-unknown --lib -- -D warnings
cargo test --all-targets
cargo check --target wasm32-unknown-unknown --release
worker-build --release
```

The CI job `workers` runs these. `ACCEPTANCE.md` records the checklist, the
divergences and which items remain BLOCKED until the Worker is published.

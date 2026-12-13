# Avatar generator on Cloudflare Workers

Rust Worker (`workers-rs`) for the same HTTP contract as the Axum deployment:
`/healthz`, `/`, `/generate`, `/preview`, `/avatar/:id`, `/download/:id`,
`/download-all`, `/clear-all`, `/static/*`, `/favicon.ico`, plus a `*/10` cron.

## Layout

- `src/contract.rs` — bounds, validation, seed derivation, records, messages.
  Matches `src/models.rs`; tests pin the seed vector and the upstream URL.
- `src/budget.rs` — `MAX_SUBREQUESTS` accounting and the typed 503.
- `src/waves.rs` — batches split into waves of at most six.
- `src/zipstream.rs` — ZIP built as a stream (stored entries, data descriptors,
  CRC32 computed as bytes pass).
- `src/html.rs`, `src/texts.rs` — the index document and copy, same markup as
  `leptos-slice/`.
- `src/app.rs` — wasm-only: R2, KV, rate limiters, fetch and cron handlers.

## Bindings

| Binding | Type | Purpose |
| --- | --- | --- |
| `AVATARS` | R2 bucket | PNG bytes at `avatars/<id>.png`; preview cache at `preview/...` |
| `SESSIONS` | KV namespace | `session:<id>` index, at most 100 records |
| `RATE_LIMITER` | Rate Limiting | 60/min per IP on `/generate` |
| `PREVIEW_RATE_LIMITER` | Rate Limiting | 240/min per IP on `/preview` |
| `ARCHIVE_RATE_LIMITER` | Rate Limiting | 10/min per IP on `/download-all` |
| `MAX_SUBREQUESTS` | var | committed as `50` for the Free account; set `10000` on Paid |
| `MAX_UPSTREAM_CONCURRENCY` | var | may lower the hard ceiling of 6 |
| `ROBOHASH_BASE_URL` | var | upstream renderer |
| `TTL_DAYS` | var | default retention, clamped 1..=7 |

`wrangler.toml` uses the KV id created for the deployment account. On a new
account, create your own and replace it. Before the first deploy:

```bash
npx wrangler r2 bucket create avatar-avatars   # enable R2 in the dashboard first
npx wrangler kv namespace create SESSIONS      # replace the id in wrangler.toml
npx wrangler secret list                    # no secret is required today
```

Deploy: `npx wrangler deploy` (or `npm run deploy`). Local development:
`npx wrangler dev` after installing `worker-build`
(`cargo install worker-build --locked`).

## Limits the code enforces

- At most six upstream requests in flight; a batch of 50 runs as 6×8 + 2.
- A batch is refused before the first fetch when `2 × count` exceeds
  `MAX_SUBREQUESTS`; the answer is `503` with
  `{"error": "batch needs 100 subrequests but the invocation budget is 50"}`.
- The ZIP never materialises: chunks come from R2 and the central directory is
  written last. Peak memory is one chunk.
- The gallery reads one KV key per session (≤100 records), never a global index.

## Validation

```bash
cd workers
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --target wasm32-unknown-unknown --lib -- -D warnings
cargo test --all-targets
cargo check --target wasm32-unknown-unknown --release
worker-build --release
```

The CI job `workers` runs these. `ACCEPTANCE.md` records the checklist, the
divergences and which items remain BLOCKED until the Worker is published.

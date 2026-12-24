# Avatar Generator

Self-hosted RoboHash avatar generator. Public deployment: <https://avatar.unchain0.com>

It generates seeded robot avatars through a RoboHash-compatible renderer and
serves them from your domain.

The Axum server renders the gallery with Leptos SSR (`crates/avatar-leptos/`),
hydrates it with the cargo-leptos bundle at `/pkg` when present, and persists
avatar metadata and PNG bytes in PostgreSQL through SeaORM
(`crates/avatar-generator/src/entity/` and `src/migration/`). There is no CDN
asset. The interface ships in Portuguese (pt-BR, default) and English (en).

## Features

- 1 to 50 avatars per batch from a custom seed or a random UUID seed, with
  per-avatar seeds derived by SHA-256.
- RoboHash sets `set1` to `set5`, backgrounds `bg1`, `bg2` or none, and the
  allowed sizes from 50 to 1024 px.
- A gallery per browser session with single download, single delete, ZIP
  download and clear-all.
- Server-side proxy and cache for generated avatars and live previews.
- Public versioned API under `/api/v1`: RoboHash-compatible URLs, any square
  size from 16 to 1024 px, SHA-256 metadata and ETags, deterministic batches
  and an OpenAPI 3.1 document.
- Per-batch expiry from 1 to 7 days, with cleanup every 10 minutes.
- Per-IP rate limits, global avatar and storage caps, and an archive size cap.
- PostgreSQL persistence through SeaORM migrations applied on startup.
- CSP, HSTS, `X-Content-Type-Options`, `Referrer-Policy`,
  `Permissions-Policy` and `X-Frame-Options: DENY` on responses.
- `GET /healthz` returns `200 ok` for probes.

## Requirements

### Runtime

- Rust 1.100 or newer (stable, pinned by `rust-toolchain.toml`; edition 2024).
- PostgreSQL 15 or newer reachable at runtime. Migrations apply when the
  store connects.
- A RoboHash-compatible renderer reachable at runtime. `ROBOHASH_BASE_URL`
  defaults to `https://robohash.org`; the official container
  `ghcr.io/e1ven/robohash` serves the same artwork on a private network.

### Development and deployment tooling

- Optional: `cargo-llvm-cov` for `make coverage`, and `cargo-leptos` 0.3.10
  with the `wasm32-unknown-unknown` target to rebuild the hydration bundle.
- `rust-code-analysis-cli` for `make complexity` and `make check`; install
  with `cargo binstall rust-code-analysis-cli`.
- `cmake` and a C compiler for the `aws-lc-rs` provider used by post-quantum
  TLS; the Docker build installs both in its builder stage.
- Chromium or Google Chrome for `make e2e`; `E2E_CHROME` overrides the
  browser binary detected from the system paths.
- Optional: Docker for the container image. Worker deployment tooling is
  listed in `crates/avatar-workers/README.md`.

## Run locally

```bash
docker compose up -d db
export DATABASE_URL=postgres://avatar:avatar@localhost:5432/avatar_generator
PORT=8080 RUST_LOG=info cargo run -p avatar-generator
```

Open <http://localhost:8080> and press **Gerar**. Migrations run when the app
connects, and the default `DATABASE_URL` matches `compose.yaml`. Run the
command from the repository root so the default `STATIC_DIR=./static` resolves.

## Configuration

All settings come from the environment.

| Variable | Default | Description |
| --- | --- | --- |
| `PORT` | `8080` | HTTP listen port. |
| `DATABASE_URL` | `postgres://avatar:avatar@localhost:5432/avatar_generator` | PostgreSQL connection used by SeaORM; migrations apply on startup. |
| `STATIC_DIR` | `./static` | Directory served under `/static`. |
| `LEPTOS_SITE_ROOT` | `target/site` | Directory whose `pkg/` subdirectory is served under `/pkg`. |
| `ROBOHASH_BASE_URL` | `https://robohash.org` | Upstream avatar renderer base URL. |
| `TTL_DAYS` | `1` | Default avatar lifetime in days, clamped to 1..=7. |
| `TRUSTED_PROXY_CIDRS` | _(empty)_ | Comma-separated peer IPs or CIDRs whose `X-Forwarded-For` is trusted. Empty trusts no forwarded header. The VPS deploy sets the loopback Caddy peer, `127.0.0.1/32`. A malformed list stops boot with the variable named. |
| `RUST_LOG` | `error` | `tracing` filter, for example `info,avatar_generator=debug`. The Docker image sets `info`. |
| `MAX_TOTAL_AVATARS` | `10000` | Global avatar cap enforced by the store. |
| `MAX_TOTAL_BYTES` | `1073741824` | Global PNG byte cap (1 GiB) enforced by the store. |
| `ARCHIVE_LIMIT_PER_MINUTE` | `10` | Per-IP rate limit for `/download-all`. |

## Limits

- Batch size is 1 to 50 avatars. A session holds at most 100 avatars and the
  store holds at most 10,000 avatars or 1 GiB in total.
- Generation is limited to 60 units per minute per IP, with each requested
  avatar costing one unit. Previews are limited to 240 requests per minute per
  IP and `/download-all` to 10 requests per minute, one archive at a time.
- The public API shares the 240 requests per minute preview budget per IP; a
  batch costs its `count` in units before any avatar is rendered.
- A ZIP archive is capped at 100 MiB. Upstream requests time out after 10
  seconds, with at most 10 in flight.
- `ttl_days` must be 1 to 7. Expired avatars stop appearing immediately and
  their files are deleted by a task that runs every 10 minutes.
- Records belong to the `avatar_session_id` cookie. Another session gets `404`
  on `/avatar/{id}` and `/download/{id}`.

## API

JSON error responses use `{"error": "..."}`. `GET /` and `POST /generate` set
the `avatar_session_id` cookie when it is missing.

### Web and session endpoints

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/healthz` | Liveness probe, returns `ok`. |
| `GET` | `/` | Gallery for the current session. |
| `POST` | `/generate` | Generate a batch. JSON body: `count`, `seed`, `set`, `background`, `size`, `ttl_days`. Returns `{"count", "avatars"}`, where each avatar has `id`, `seed`, `seed_short`, `set`, `background`, `size` and `expires_at`. |
| `GET` | `/preview` | Live PNG preview. Query: `set`, `background`, `size` (16 to 1024, default 300). |
| `GET` | `/avatar/{id}` | Cached PNG owned by the session. |
| `DELETE` | `/avatar/{id}` | Delete an avatar owned by the session. |
| `GET` | `/download/{id}` | Download one PNG. |
| `GET` | `/download-all` | ZIP of the session avatars. |
| `POST` | `/clear-all` | Delete every avatar in the session. |
| `GET` | `/static/{*path}` | File from `STATIC_DIR`. |
| `GET` | `/pkg/{*path}` | cargo-leptos hydration bundle; `404` when not built. |
| `GET` | `/__leptos` | Static page rendered by the Leptos migration slice. |
| `POST` | `/__leptos/api/generate` | Server function used by the hydrated form; same generation core as `/generate`. |

```bash
curl -c cookies.txt -X POST http://localhost:8080/generate \
  -H 'content-type: application/json' \
  -d '{"count":3,"seed":"hello","set":"set2","background":"bg1","size":200,"ttl_days":1}'
curl -b cookies.txt http://localhost:8080/
```

### Public API

The `/api/v1` endpoints are sessionless, deterministic and rate limited per
client IP. Errors are JSON with `{"error": "...", "code": "..."}` and stable
codes such as `invalid_size`, `invalid_seed`, `rate_limited`,
`renderer_unavailable`, `renderer_busy` and `renderer_misconfigured`. The full
contract is served at `GET /api/v1/openapi.json` and indexed at `GET /api/v1`.

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/api/v1` | API index with links and endpoint list. |
| `GET` | `/api/v1/openapi.json` | OpenAPI 3.1 document. |
| `GET` | `/api/v1/avatars/{seed}` | PNG avatar. Query: `set` (`set1`..`set5`), `bg` (`bg1`, `bg2`, `none`; aliases `bgset`, `background`), `size` (16 to 1024, default 300; accepts `N` or `NxN` with equal sides). Headers: `ETag`, `Cache-Control`, `X-Avatar-Sha256`, `X-Avatar-Set`, `X-Avatar-Background`, `X-Avatar-Size`. Conditional `If-None-Match` returns `304`. |
| `GET` | `/api/v1/avatars/{seed}/metadata` | Renders the avatar and returns JSON with `seed`, `set`, `background`, `size`, `width`, `height`, `content_type`, `bytes`, `sha256`, `etag` and canonical `url`. |
| `POST` | `/api/v1/batches` | Deterministic batch. JSON body: optional `seed` (random UUID v7 when omitted or blank), `count` 1..50 (default 1), `set`, `background` (aliases `bg`, `bgset`), `size` (integer or `NxN` string). Returns `base_seed`, `count`, `set`, `background`, `size` and `avatars`. |

```bash
curl -o avatar.png 'http://localhost:8080/api/v1/avatars/hello?set=set2&bg=bg1&size=200'
curl 'http://localhost:8080/api/v1/avatars/hello/metadata?size=200'
curl -X POST http://localhost:8080/api/v1/batches \
  -H 'content-type: application/json' \
  -d '{"seed":"team","count":3,"set":"set3","background":"bg2","size":120}'
```

Public renders are cached in process for one hour (up to 256 entries) and
reused across requests and repeated batch seeds.

The OpenAPI 3.1 document is generated from the handlers and schemas in
`crates/avatar-generator/src/api.rs` with `utoipa` and `utoipa-axum`.

## Project layout

The root `Cargo.toml` is a virtual workspace. All Rust crates live under
`crates/` and keep the package name.

```text
crates/avatar-generator/   Axum app: src/ (public API, entities, migrations, store), tests/
crates/avatar-leptos/      Leptos SSR page, copy, generate server function
crates/avatar-workers/     Cloudflare Workers deployment (own Cargo workspace)
crates/avatar-e2e/          Rust browser and HTTP end-to-end tests
static/                    CSS, JS and favicons served under /static
compose.yaml               PostgreSQL and the app for local development
Makefile                   check, complexity, coverage, e2e targets
rust-toolchain.toml        Stable toolchain, rustfmt, Clippy and wasm32 target
```

`crates/avatar-workers` keeps its own workspace because it builds for wasm32
with `worker-build` and deploys with Wrangler. `crates/avatar-e2e` is also a
separate workspace so its Chromium driver stays out of the application
dependency graph. Both deployments use the shared `static/` directory; the
Worker embeds it at build time. The Worker does not use PostgreSQL or SeaORM.

## Development

Tests and coverage need PostgreSQL:

```bash
docker compose up -d db
export DATABASE_URL=postgres://avatar:avatar@localhost:5432/avatar_generator
```

```bash
make check
make complexity
make coverage
make e2e
make coverage-all
cargo audit
cargo leptos build -p avatar-leptos
```

### Checks and coverage

`make check` runs the complexity gate, format check, Clippy and the test suite
for both workspace crates. `make coverage` runs `cargo llvm-cov` for the app and
for `avatar-leptos` and fails on any `DA:<line>,0` record outside the process
entrypoints (`src/main.rs`) and third-party `/registry/` paths, so coverage
stays at 100% of measured lines. CI enforces the same gate. After switching Rust
toolchains, remove `target/llvm-cov-target` before running coverage;
`cargo-llvm-cov` 0.9.1 can otherwise mix binaries from the old cargo build
layout and report false uncovered lines.

### Browser tests

`make e2e` builds the app and Leptos hydration bundle, starts the real server
against PostgreSQL and a mock RoboHash upstream, runs the Rust browser and HTTP
end-to-end flows in `crates/avatar-e2e/`, and enforces 100% line coverage for `static/app.js`
and `static/hydrate.js`. `make coverage-all` runs both the Rust and browser
coverage gates. The E2E suite requires PostgreSQL, `cargo-leptos`, and Chromium
or Google Chrome; set `E2E_CHROME` to override the browser binary.

### Complexity and pre-commit

`make complexity` runs `rust-code-analysis-cli` over every Rust source file
under `crates/` and fails when any function exceeds cyclomatic complexity 10
(`make complexity COMPLEXITY_MAX=5` to tighten it). Rust counts `?` and every
`match` arm, so the Python Radon rank A ceiling of 5 flags ordinary enum
dispatch and error propagation; 10 is the enforced ceiling here. Clippy also
denies `cognitive_complexity` above 20 and `too_many_lines` above 100 through
`clippy.toml`.

The repository hook `.githooks/pre-commit` runs `make complexity` before each
commit. Enable it with `git config core.hooksPath .githooks`; if your machine
already sets a global hooks path, call `make complexity` from that hook or
merge the two.

### CI and conventions

Clippy enables the `all`, `pedantic`, `nursery` and `cargo` groups at deny
level in `Cargo.toml`; `AGENTS.md` lists the repository conventions. CI also
runs `cargo audit`, the Leptos wasm build and the Worker checks in
`crates/avatar-workers/README.md`.

### Tests

Unit tests live beside the code under `#[cfg(test)]`. Integration tests drive
the real Axum router against a `wiremock` fake upstream and a PostgreSQL
database from `DATABASE_URL`; each test creates its own schema, so point the
tests at a disposable database. Tests never call RoboHash.

## Deployment

### Docker

```bash
docker compose up --build
```

This starts PostgreSQL 17 and the app on <http://localhost:8080>; the app
applies migrations on startup. To run the image separately, build it and pass
`-e DATABASE_URL=...` pointing at a reachable PostgreSQL instance:

```bash
docker build -t avatar-generator .
docker run --rm -p 8080:8080 -e DATABASE_URL="$DATABASE_URL" avatar-generator
```

The image builds with `cargo-chef`, runs as UID 10001, includes
`ca-certificates` and exposes port `8080`.

### Cloudflare Workers

`crates/avatar-workers/` serves the UI and session HTTP contract on Cloudflare
Workers with R2 for PNG bytes and session records, Rate Limiting bindings and a
`*/10` cron for expiry. It sends upstream requests in waves of at most six and
refuses a batch that does not fit `MAX_SUBREQUESTS` with a typed 503. The
`/api/v1` public API is served by the Axum app only.

Bindings, deploy steps and Free plan limits are in
`crates/avatar-workers/README.md`. The QA checklist and the differences from
the app are in `crates/avatar-workers/ACCEPTANCE.md`. The Worker does not use
PostgreSQL or SeaORM.

## Post-quantum cryptography

Outbound TLS in the app uses rustls with the aws-lc-rs provider and
`prefer-post-quantum`, so TLS 1.3 prefers the hybrid `X25519MLKEM768`
key exchange (ML-KEM-768 plus X25519) for RoboHash upstream requests and
PostgreSQL TLS connections. Older peers can still negotiate a classical
fallback.

TLS for the public listener is terminated outside this repository by the
edge proxy (Caddy/Cloudflare). Enable and verify `X25519MLKEM768` there as
well; the app's HTTP listener is plain HTTP behind that proxy. There is no
application-level key exchange or at-rest encryption: PNGs and metadata are
public, and SHA-256 is used for deterministic seed derivation.

## License

This project is licensed under the MIT + NO CLAUDE License (MITNC-1.0),
SPDX `LicenseRef-MITNC-1.0`. See [LICENSE](LICENSE).

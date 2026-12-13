# Avatar Generator

**Objective:** Self-hosted robot avatar generator using RoboHash with session galleries, downloads, and expiry.

**Status:** Active

**Public URL:** https://avatar.unchain0.com

---

A fullstack Rust web app that generates seeded robot avatars from the
[RoboHash](https://robohash.org/) library and serves them from your own domain.

The server renders the gallery with [askama](https://crates.io/crates/askama),
proxies and caches every avatar under `DATA_DIR`, and never loads assets from a
CDN. The UI ships in Portuguese (pt-BR, default) and English (en).

## Features

- Generate 1 to 50 avatars per batch from a custom seed or a random SHA-256 seed.
- Choose the RoboHash set (`set1`..`set5`), background (`bg1`, `bg2`, or none),
  and size (50 to 1024).
- Gallery per browser session, with per-avatar download and a "download all" ZIP.
- Per-session "clear all" and per-avatar delete.
- Server-side proxy and cache with an upstream timeout and a concurrency limit.
- Per-IP rate limit on generation.
- Expiring avatars: each batch gets a TTL in days; a background task deletes
  expired files every 10 minutes.
- `GET /healthz` returns `200 ok` for probes.

## Standards

- CI runs `cargo fmt`, `clippy -D warnings`, the full test suite, `cargo audit`,
  and coverage gated at **100% of measured lines**: `scripts/coverage-gate.py`
  fails on any line with a zero hit count and never tolerates a residual.
  Regions are printed but do not gate, because their count changes with the
  LLVM version. The only file exclusion is the process bootstrap in
  `src/main.rs`; see `docs/coverage-policy.md`.
- HTTP responses include CSP, HSTS, `X-Content-Type-Options`, `Referrer-Policy`,
  and `frame-ancestors 'none'` (plus `X-Frame-Options: DENY`). Covered by unit
  and integration tests under `src/security.rs` and `tests/integration.rs`.
- `scripts/check.sh` runs the local ladder (format, `clippy -D warnings`, tests)
  before a push; `AGENTS.md` has the repo rules for agents: layout, typed
  errors, the stack policy and the files not to touch.

## Requirements

- Rust stable (1.88+).
- Network access to a RoboHash-compatible server at runtime. Point
  `ROBOHASH_BASE_URL` at a local renderer rather than the public service: the
  official image `ghcr.io/e1ven/robohash` serves the same artwork on the private
  network, so generation keeps working when `robohash.org` is down.

## Run locally

```bash
PORT=8080 DATA_DIR=./data RUST_LOG=info cargo run
```

Open <http://localhost:8080>, pick your options, and press **Gerar**.

## Configuration

All configuration is read from the environment.

| Variable | Default | Description |
| --- | --- | --- |
| `PORT` | `8080` | HTTP listen port. |
| `DATA_DIR` | `./data` | Directory for cached avatars and the session index. |
| `STATIC_DIR` | `./static` | Directory served under `/static`. |
| `ROBOHASH_BASE_URL` | `https://robohash.org` | Upstream avatar base URL. |
| `TTL_DAYS` | `1` | Default avatar lifetime in days (1..30). |
| `RUST_LOG` | `info` | `tracing` filter, for example `avatar_generator=debug`. |
| `TRUSTED_PROXY_CIDRS` | _(empty)_ | Comma-separated proxies whose `X-Forwarded-For` is believed, for example the Cloudflare ranges. Empty charges every request to its own peer address, so a forged header buys nothing. A malformed list stops the boot with the variable named. |

## Docker

```bash
mkdir -p $PWD/data
# chown requires host root privileges (uses sudo, or initialize inside the container)
sudo chown 10001:10001 $PWD/data
docker run --rm -p 8080:8080 -v "$PWD/data:/data" avatar-generator
```

The image builds with `cargo-chef`, runs as a non-root user (UID 10001), ships
`ca-certificates`, and exposes port `8080`. Creating the directory beforehand
and chowning it to the image's user ensures the first `Store::save` can create
the PNG and `index.json` without a 502 error. If you do not have host root,
use `sudo` for the `chown` step or initialize the mount inside a throwaway
root container before starting the server:

```bash
docker run --rm -v "$PWD/data:/data" busybox sh -c 'chown 10001:10001 /data'
docker run --rm -p 8080:8080 -v "$PWD/data:/data" avatar-generator
```

Alternatively, a named volume can be used:

```bash
docker run --rm -p 8080:8080 -v avatar-generator-data:/data avatar-generator
```

## API

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/healthz` | Liveness probe, returns `ok`. |
| `GET` | `/__leptos` | Static page rendered by Leptos SSR (migration slice). |
| `GET` | `/` | Rendered gallery for the current session. |
| `GET` | `/preview` | PNG preview for the UI. Query: `set`, `background`, `size`. |
| `POST` | `/generate` | Generate a batch. JSON: `count`, `seed`, `set`, `background`, `size`, `ttl_days`. |
| `GET` | `/avatar/:id` | Cached PNG for an avatar. |
| `GET` | `/download/:id` | Download a single PNG. |
| `DELETE` | `/avatar/:id` | Delete an avatar owned by the session. |
| `GET` | `/download-all` | ZIP of the session's avatars. |
| `POST` | `/clear-all` | Delete every avatar in the session. |

Example:

```bash
curl -X POST http://localhost:8080/generate \
  -H 'content-type: application/json' \
  -d '{"count":3,"seed":"hello","set":"set2","background":"bg1","size":200,"ttl_days":1}'
```


## Cloudflare Workers

`workers/` is a Rust Worker that serves the same HTTP contract with R2 for
PNG bytes, KV for the session index, rate limiting bindings and a `*/10` cron
for expiry. It runs in waves of at most six upstream requests and refuses a
batch that does not fit `MAX_SUBREQUESTS` with a typed 503. See
`workers/README.md` for bindings and deploy, and `workers/ACCEPTANCE.md` for
the checklist and the differences from this server.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo audit
cargo llvm-cov --all-targets --fail-under-lines 90 --fail-under-regions 90
```

Unit tests cover seed hashing, request validation, and expiry cleanup with a
temporary directory. Integration tests drive the real Axum router against a
`wiremock` fake upstream, so tests never call RoboHash.

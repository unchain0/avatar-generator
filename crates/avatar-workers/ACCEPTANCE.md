# Acceptance checklist: avatars on Workers

This file covers the `crates/avatar-workers/` version of the repository. The 36-item list
comes from the QA inbox (`ACCEPTANCE.md`, 2026-12-12). The rule stands: each
item is executed on the published Worker URL, in a clean tab, with evidence;
an item that was not executed is **BLOCKED**, never PASS.

## Status

The Worker is published on the `avatar.unchain0.com/*` route (version
`7576320a`, code `4b8a139`). QA ran the checklist on the route on 2026-12-13,
02:18 to 02:22 UTC: **24 PASS, 0 FAIL**. The per-item evidence lives under
`migration/avatars-workers-2026-12-12/evidence/prod-route-2026-12-13/`.

Plan: **Free** Workers (US$ 0), by owner decision. The budget is 50
subrequests per invocation and each avatar costs 2 (one fetch plus one R2
write), so the largest batch that fits is **25**. The form, the hint and the
error message say 25; `count=26` costs 52 and `count=50` costs 100, both answer
the typed 503 (`batch needs N subrequests but the invocation budget is 50`).
This is the behavior accepted on Free, not a blocked item.

Target account: `839e08c476ea2fb576b88a2f69545a4b` (subdomain
`cloudflare-0m09l`), zone `unchain0.com` active, R2 bucket `avatar-avatars`.
The BLOCKED markers below come from the earlier local plan before the deploy;
where execution on the route exists, that execution takes precedence.

## A. Availability and edge

1. `GET /healthz` -> 200, body `ok`. BLOCKED
2. `GET /` -> 200 `text/html; charset=utf-8`, CSP, HSTS, `X-Frame-Options: DENY`,
   `Referrer-Policy`, `Permissions-Policy` present (same values as the VPS). BLOCKED
3. `GET /` without a cookie -> `Set-Cookie: avatar_session_id=...; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=604800`. BLOCKED.
   The checklist's `6048` is not the VPS value:
   `crates/avatar-generator/src/handlers.rs` computes
   `MAX_TTL_DAYS * 24 * 60 * 60` = 604800, and the Worker uses the same calculation.
4. `GET /static/style.css` and `GET /static/app.js` -> 200 with the same
   sha256 as the VPS. BLOCKED
5. `GET /favicon.ico` -> 200. BLOCKED
6. No request to an external CDN while loading the page (only `'self'`). BLOCKED

## B. Generation

7. `POST /generate` count=3, fixed seed, set1, bg none, size 200 -> 200 JSON
   with 3 avatars, `id` UUIDv7, `seed` 64 hex chars sha256, `expires_at` = now
   + 1 day. BLOCKED
8. Same fixed seed in two calls -> same derived `seed` values (same determinism
   as the VPS). BLOCKED
9. PASS (Free, 12 Dec): count=25 -> 200 in 10.2 s, no 1102/1101 and at most 6
   upstream fetches in flight; count=26 -> 503 `batch needs 52 subrequests but
   the invocation budget is 50`; count=50 -> 503 `batch needs 100 subrequests
   but the invocation budget is 50`; count=0 and count=51 -> 400 with a
   readable `error`.
10. size outside {50,100,200,300,400,500,640,800,1024} -> 400. BLOCKED
11. seed with 129 chars -> 400; set `set9` -> 400; background `bg9` -> 400. BLOCKED
12. 61 POSTs in the same minute from the same IP -> the 61st answers 429
    (`rate limit exceeded`). BLOCKED
13. Session limit: 101 avatars in the same session -> 400 with the limit
    message. BLOCKED

## C. Gallery and files

14. `GET /` after generating 3 -> HTML contains the session's 3 cards, in the
    VPS order. BLOCKED
15. `GET /avatar/<id>` -> 200 `image/png`, bytes identical to the R2 object,
    `immutable` cache like the VPS. BLOCKED
16. `GET /avatar/<id>` from another session -> 404 (does not confirm
    existence). BLOCKED
17. `GET /download/<id>` -> 200 `image/png` with `Content-Disposition: attachment`. BLOCKED
18. `GET /download-all` with 3 avatars -> 200 `application/zip`, name
    `avatars.zip`, valid zip (`unzip -t`), 3 PNGs inside, bytes equal to the
    individual ones. BLOCKED
19. `DELETE /avatar/<id>` -> card disappears from the HTML and the object
    leaves R2; a second call -> 404. BLOCKED
20. `POST /clear-all` -> empty gallery in the HTML and 0 objects for the
    session in R2. BLOCKED
21. `GET /preview?set=set1&background=none&size=300` -> 200 `image/png`, and
    the same URL repeated does not hit the upstream (R2 cache). BLOCKED

## D. Expiry and persistence

22. Avatar with `ttl_days=1` -> correct `expires_at`; cron `*/10` removes the
    object after expiry (proof: an object created with `expires_at` in the past
    disappears on the next tick; Worker log without errors). BLOCKED
23. Worker recycled (new isolate) -> the session gallery remains in the HTML
    (state in R2, not memory). BLOCKED
24. `wrangler tail` during the whole checklist: no unhandled exception, no
    runtime `500`, no binding error. BLOCKED

## E. UI and accessibility (perceived parity)

25. Clean tab, screenshot: same visual structure as the VPS (side by side with
    `baseline-vps/root.png`), PT-BR by default. BLOCKED
26. Generate through the form (Gerar button) -> cards appear after the reload,
    no console error. BLOCKED
27. Delete a card via the button -> confirm + card removed; Limpar tudo ->
    empty gallery. BLOCKED
28. "Baixar todos" -> file downloads with the correct PNGs. BLOCKED
29. Switch language PT/EN -> texts change and persist across reload (`lang`
    cookie). BLOCKED
30. Keyboard: Tab to Gerar, Enter generates; visible focus; axe-core 0
    violations. BLOCKED
31. 320 px wide: no horizontal overflow (reflow 305/305). BLOCKED

## F. Performance and cutover

32. TTFB of `GET /` <= 400 ms (p95 of 10 samples, from outside, no cache). BLOCKED
33. ZIP of the 100 MiB maximum is streamed: no `1102` from memory (128 MB/isolate). BLOCKED
34. DNS for `avatar.unchain0.com` points to the Worker; `dig` and `curl` agree. BLOCKED
35. Rollback rehearsed: previous record documented and reversible in < 1 min. BLOCKED
36. Repository CI green with the new `crates/avatar-workers/` directory (lint, typecheck,
    HTTP contract tests) and the old Docker job still passing. BLOCKED

## Implementation divergences (decided in code)

| Area | VPS (baseline) | Workers | Reason |
| --- | --- | --- | --- |
| Bytes and index | PostgreSQL (`avatars` metadata and `avatar_images` PNG bytes) | R2 `avatars/<session>/<id>.png`; the session record lives in the object's own metadata and the view is a prefix `list` (<=100) | 128 MB/isolate and QA item 3: the gallery reads only the session; without an index document there is no second write per generation |
| Global quotas | 10,000 avatars / 1 GiB in the index | not applied; the 100-per-session cap remains | no global index; the per-session cap is the hot path |
| Expiry | in-process task every 10 min | cron `*/10` lists `avatars/` in R2 and deletes what expired; the session prunes on read | no long-lived process in the Worker |
| Rate limit | 60/min per IP, weighted by `count` | Rate Limiting binding: 60/min per IP, 1 per request (no weight); preview 240/min; ZIP 10/min | the binding API takes no `delta`; the session cap and the budget bound the batch |
| Subrequests | no platform limit | `MAX_SUBREQUESTS` (committed as 50) charges `fetch` + R2 `put` (2 per avatar); the session prefix `list` is not charged; the batch that fits on Free is 25 | the arithmetic accepted in item 9 |
| Session index | in-process mutex; atomic read-write | derived from R2: a `list` of the session prefix, each record read from the object metadata; the 100 cap is checked before the render; two concurrent generations in the same session can exceed the cap by a few units, and the UI disables the button while submitting | there is no index document to lose a write; a Durable Object per session remains the next step if the strict cap under concurrency matters |
| Index lifetime | local file | no separate index: the object expires in R2 and the cron `*/10` deletes it; reads stop serving what expired | no orphan key to expire; `ExpiresAt` is the only source |
| ZIP | whole buffer in memory | stream: header, chunks from R2, descriptor, central directory at the end | items 18 and 33; never `arrayBuffer` the whole file |
| Hydration | Leptos bundle in `/pkg` + `hydrate.js` | server HTML + `app.js`; no bundle | Leptos SSR requires a native/Axum runtime, incompatible with the Worker's wasm32 |
| Concurrency | semaphore of 10 | waves of at most 6, fixed ceiling in the code and a binding that can only lower it | documented limit of 6 connections per invocation |
| CSP | `script-src 'self'` on the VPS | same value; the `'wasm-unsafe-eval'` the Axum app uses for the Leptos bundle is gone | the Worker page instantiates no wasm, and the published value is the VPS one |
| Language | VPS `app.js` handles the PT/EN buttons | the same handler came back to the repository `app.js`, guarded by `data-server-fn` | without the Leptos bundle, the language button would be dead on the Worker |
| Public API | `/api/v1` index, OpenAPI document, avatar, metadata and batch endpoints | not exposed on this deployment | the API is implemented in the Axum app with its own cache and rate-limit contract; the Worker keeps the session UI contract |

## Local evidence (does not replace the published URL)

`cd crates/avatar-workers && cargo test`: 38 tests, all passing:

- `waves::tests::fifty_against_six_is_nine_waves_with_no_more_than_six_in_flight`
  proves item 9's concurrency part (waves 6x8 + 2).
- `budget::tests::a_batch_of_fifty_does_not_fit_the_free_budget` proves the
  typed 503 when the batch does not fit in 50; `..._fits_the_paid_budget`
  proves 10,000.
- `budget::tests::the_renderer_url_is_a_secret_not_a_committed_variable` fails
  if `ROBOHASH_BASE_URL` returns to `[vars]` (Cloudflare 10053 on deploy).
- `html::tests::the_count_copy_matches_the_free_batch_cap` pins the cap of 25
  in the form, hint and error message, in PT and EN.
- `zipstream::tests::streamed_archive_unzips_with_every_entry_intact` builds
  the ZIP in chunks, imposes a chunk cap and opens the result with the `zip`
  crate.
- `contract::tests::session_index_prunes_expired_keeps_order_and_caps_at_one_hundred`
  proves the cap of 100 and the gallery order (items 13 and 14).
- `contract::tests::a_session_admits_batches_until_the_cap` proves the batch is
  refused with `400` when it would pass 100, before any render.
- `contract::tests::record_metadata_round_trips_through_r2` proves the session
  record comes back from the object metadata with the same fields.
- `contract::tests::object_keys_stay_inside_the_session_prefix` proves the key
  stays inside the session prefix and that a hostile cookie is discarded.
- `contract::tests::derive_seed_matches_the_axum_deployment` pins the VPS
  derivation (item 8); `upstream_url_matches_the_axum_deployment` pins the
  upstream URL.

`cargo check --target wasm32-unknown-unknown` compiles the bindings;
`worker-build` is the CI bundle gate. None of this opens a tab on the published
URL.

## Local run (wrangler dev, 2026-12-13)

Environment: Wrangler 4.173.1 + local workerd, local R2/KV/Rate Limiting. Two
upstreams, both outside the Worker: the VPS's `avatar-robohash` mirror
(`127.0.0.1:18081`, ~3.8 s per render) behind a proxy that counts in-flight
requests (`:18082`), and an instant PNG (`:18083`) only to measure the Worker's
own cost. `https://robohash.org` answered `502` (Cloudflare) from 00:20 to
00:29 UTC from this host for any path, while the mirror answered `200
image/png`; the published build still points at `https://robohash.org`. This
is a real run of the Worker, but **not** the published URL: the items remain
BLOCKED until deployment.

These local runs used the default budget of 10,000 (the `wrangler.toml` did
not yet pin 50); with the committed value, `count=50` answers the typed 503.

QA contract (`contract.sh`): light `PASS 20/20`; heavy `PASS 21, FAIL 1`, and
the only FAIL was the harness assumption that the first member of the ZIP is
the first id of the last `/generate`. With 54 avatars in the session the ZIP
comes from newest to oldest, same as the VPS (checked in production: 2 ids,
ZIP inverted). Own check: 100 members, each sha256 equal to the corresponding
`GET /avatar/<id>`.

| Item | Local result |
| --- | --- |
| 1 | `200`, body `ok` |
| 2 | `200 text/html; charset=utf-8`; CSP now identical to the VPS (`script-src 'self'`), HSTS, `X-Frame-Options: DENY`, `Referrer-Policy`, `Permissions-Policy` |
| 3 | `Set-Cookie: avatar_session_id=...; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=604800` (the list says 6048; the real VPS value is 604800) |
| 4 | `style.css` sha256 equal to the VPS; `app.js` with the added language handler |
| 5 | `200 image/x-icon` and `200 image/svg+xml` |
| 6 | 0 external assets in the HTML |
| 7 | `count=3` -> 3 UUIDv7; 64-hex seed; `expires_at` = now + 1 day |
| 8 | same fixed seed in two calls -> same derived seed |
| 9 | `count=50` -> 50 avatars; peak of 6 requests in flight measured at the upstream; **0.67 s** with an instant upstream; 31.8 s against the mirror, whose render takes 3.8 s; no 1102/1101 |
| 10, 11 | `400` with the same VPS messages (size, set9, bg9, seed 129, count 0/51) |
| 12 | 429 on the 61st generation of the minute (3 previous + 58th of the series) |
| 13 | 54 avatars in the session; batch of 50 -> `400` with the limit message |
| 14 | HTML with 3 cards, newest first |
| 15, 16 | `200 image/png` 23,883 B `Cache-Control: immutable`; another session -> `404` |
| 17, 18 | download with `attachment` and the same bytes; valid ZIP with 100 members, each byte-identical to the individual one |
| 19, 20 | delete `200`, second call `404`, card gone; clear `200`, HTML without cards |
| 21 | preview `200 image/png`; second call in 0.014 s without touching the upstream (R2 cache) |
| 22 | object with `expires_at` forced to the past -> cron `/cdn-cgi/local/scheduled` `200` -> `GET /avatar/<id>` `404` and line removed from R2; the live object still `200` |
| 23 | `wrangler dev` stopped and started again, same cookie: 2 cards and 2 `GET`s `200` (state in R2, not memory) |
| 24 | 62 log lines in `wrangler dev`: zero `500`, zero unhandled exception |
| 25 | screenshot 1365x768 in PT-BR, same structure as `baseline-vps/root.png` |
| 26 | Gerar button -> 3 cards, status "Avatares gerados.", `window.__errs` empty |
| 27 | Excluir with confirm -> 2 cards, status "Avatar excluído."; Limpar tudo covered by item 20 of the contract |
| 28 | Baixar ZIP -> `avatars.zip` 18,951 B, `unzip -t` ok, 3 PNGs |
| 29 | EN -> `lang=en`, "RoboHash avatar generator", persists after reload; back to PT works |
| 30 | 3 Tab stops to Gerar, Enter -> `POST /generate` `200`; axe 4.10.2 -> 2 `label-content-name-mismatch` violations on the PT/EN buttons, **identical on the VPS** (pre-existing; the item passes on neither surface) |
| 31 | 320 px: `scrollWidth` 320, no horizontal overflow |
| 33 | stream proven in the native test; 100 MiB ZIP not executed |

Not executed: 6 (local assets only), 32 (TTFB from outside), 34-35 (DNS and
rollback), 36 (the push was not verified: `gh` is not installed and there is
no token) and the 100 MiB ZIP.

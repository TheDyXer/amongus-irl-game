# Phase 1 (Rust server, cameras, pairing, GM setup) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** A deployed server that relays up to four DroidCam phones to paired Security and Spectator screens, with a PIN-protected GM console for setup, written in Rust with the existing React front end finished.

**Architecture:** One Rust process (tokio + axum) with two listeners: the LAN listener serves everything, the loopback "public" listener serves only the player allow-list for the https tunnel. Each phone has exactly one relay task that publishes JPEG frames into a per-slot watch channel; screens receive them as binary WebSocket messages paced per connection. All UI state is a full view pushed per client over `/ws`.

**Tech Stack:** Rust stable (edition 2024), axum 0.8, tokio 1, reqwest 0.13, mdns-sd 0.23, rusqlite 0.44 (bundled), argon2 0.6, ts-rs 12; React 19, TypeScript 5.9, Vite 8; Docker Compose on the devserver.

**Spec:** `docs/CONTRACT.md` (v3; binding, read it completely before any task) and `docs/DECISIONS.md`. Front-end module briefs that still apply: `docs/handoff/phase1-build-workflow.js` (the `FE_STYLE` block and the `theme`, `monitor` and `shell-gm` prompts).

## Global Constraints

- Work in the repo root on branch `dev`. Never run `git checkout`, `git switch`, `git reset`, `git stash` or `git push`. Stage only your task's files by path, one commit per task.
- Every cargo command takes `-j 2` (the PC also runs a local model).
- A task is done when `cargo fmt --check`, `cargo clippy --all-targets -j 2 -- -D warnings` and `cargo test -j 2` are clean, and for front-end tasks also `npm run typecheck`, `npm test` and `npm run build` in `frontend/` (from Task 11 on; before that, `npm test` only).
- Dependencies: only those named in CONTRACT §10, in `frontend/package.json`, or in the task. Before using a crate's API, fetch its current docs with `npx ctx7@latest library <name> "<question>"` then `npx ctx7@latest docs <id> "<question>"`; do not write crate APIs from memory.
- The repo is public: no host names, no IP addresses other than example values (`192.168.1.x`, loopback), no user names, passwords or tokens in any file. The public address appears only as `AUI_PUBLIC_URL`.
- No deploy, no SSH and no browser automation unless the task says so.
- Wire shapes belong to `server/src/wire.rs`. A task that must change one changes it there, re-runs `node scripts/gen-types.mjs`, and reports it.
- A deviation from the contract is kept minimal, gets a one-line comment at the spot, and is reported.
- Front end: the `FE_STYLE` block is binding. Every visible string goes through i18n with English and Hungarian.
- Review: one review per task and one round of fixes. Smaller findings are appended to `docs/superpowers/plans/followups.md`.

## Review Focus

1. A phone answers the video URL with something unexpected (an HTML error page, an empty 200, a redirect, a 404): the relay goes to `Backoff` with an `err.cam_*` code and keeps retrying; it never panics or hangs. Test in Task 4.
2. A GM tab stays open past the session's lifetime: its socket is closed with 4401 and the page returns to the login. Test in Task 7.
3. Two screens are paired one after the other from the same IP address (two browser profiles on one PC): the second is not blocked by the first. Test in Task 3.
4. The server restarts in the middle of a party: paired devices and slot assignments are back without re-pairing, relays start again, and a torch left on is switched off. Test in Task 5.
5. A slow TV stops reading its camera socket: the server closes it after the blocked-send time, and the other screens keep their frame rate. Test in Task 8.

## File structure

```
Cargo.toml, .cargo/config.toml          workspace; ts-rs export settings
server/src/main.rs, lib.rs              binary; App, build, routers, run, shutdown
server/src/config.rs, error.rs, time.rs configuration; ActionError; Wall
server/src/wire.rs                      every wire type
server/src/storage.rs, auth.rs          SQLite; tokens, pairing, PIN, sessions
server/src/cams/…                       buffer, mjpeg, droidcam, relay, signal, discovery, manager, torch
server/src/http.rs                      handlers, origin rules, static files
server/src/hub.rs, hub/cams.rs          sockets, coalescing, reauth; camera sender and pacer
server/src/views.rs, actions.rs         view rendering; action dispatch
server/tests/…                          tests that use sockets or start the app
tools/fake-droidcam/                    fake phone: library and binary
scripts/gen-types.mjs                   exports and checks the TypeScript types
frontend/…                              unchanged layout; api/gen/ is generated
Dockerfile, compose.yaml, deploy/, scripts/{bundle,deploy,check_deploy}.py
```

Removed in Task 1: `backend/` (the Python foundation), `scripts/gen_types.py`, `frontend/src/api/types.gen.ts`.

---

### Task 1: Workspace, wire types and TypeScript export

**Files:**
- Create: `Cargo.toml`, `.cargo/config.toml`, `server/Cargo.toml`, `server/src/{lib.rs,main.rs,error.rs,wire.rs}`, `scripts/gen-types.mjs`, `frontend/src/api/gen/*` (generated)
- Modify: `frontend/src/api/types.ts`, `frontend/package.json`, `.gitignore` (add `target/`), `.dockerignore`
- Delete: `backend/`, `scripts/gen_types.py`, `frontend/src/api/types.gen.ts`

**Interfaces:**
- Consumes: `backend/app/models.py` (read it before deleting; it is the complete list of v2 wire types and bounds).
- Produces: everything CONTRACT §10 lists under `error.rs` and `wire.rs`. In TypeScript the Rust `Event` enum is exported as `ServerEvent` (`#[ts(rename = "ServerEvent")]`); every other type keeps its Rust name. `frontend/src/api/types.ts` becomes `export type * from './gen';` plus the existing `parseCamFrame` code. `node scripts/gen-types.mjs` runs `cargo test -j 2 -p aui-server export_bindings` and writes `frontend/src/api/gen/index.ts` (one `export type * from './<Name>';` line per generated file, sorted); with `--check` it then fails when `git status --porcelain frontend/src/api/gen` prints anything.

- [x] **Step 1: Write the failing tests** in `server/src/wire.rs`:
  - `state_msg_shape`: `ServerMsg::State { now: 5, v: View::Hello(HelloView { lang: Lang::En }) }` serializes to exactly `{"t":"state","now":5,"v":{"kind":"hello","lang":"en"}}`.
  - `act_msg_parses`: `{"t":"act","id":"a1","a":{"type":"assign_cam","slot":2,"phone_id":"mdns:x"}}` parses to an `Act` whose action is `AssignCam { slot: 2, .. }`.
  - `unknown_field_rejected`: `{"t":"act","a":{"type":"use_open","x":1}}` fails to parse.
  - `bounds`: `validate()` returns `err.bad_request` for slot 0 and 5, volume 101, a 17-character room, PINs `12345` and `123456789`, pair code `ABCD` (B is not in the alphabet), a 25-character device name, `seconds` 9 and 301; `max_fps` 12 fails to parse.
  - `pack_frame_layout`: `pack_frame(3, 0x0102, 0x01020304, 7, &[0xFF, 0xD8])` equals `[1, 3, 1, 2, 1, 2, 3, 4, 0, 0, 0, 7, 0xFF, 0xD8]`.
  - `screen_body_tag`: a `ScreenBody::Security` serializes with `"view":"security"`.
  - `every_action_roundtrips`: for each of the 18 v2 action types, one JSON sample → `Action` → JSON is unchanged.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server wire` — expected: compile errors (types missing).
- [x] **Step 3: Implement** the workspace, `error.rs` and `wire.rs` per CONTRACT §10. Port every model of `models.py` 1:1; field names stay snake_case.
- [x] **Step 4: Run** `cargo test -j 2 -p aui-server` — expected: PASS.
- [x] **Step 5: Export the types.** Write `scripts/gen-types.mjs`, run it, fix `types.ts`, remove `json-schema-to-typescript` from `package.json`, add the scripts `"gen:types": "node ../scripts/gen-types.mjs"` and `"check:types": "node ../scripts/gen-types.mjs --check"`. Run `npm install` then `npm test` in `frontend/` — expected: the five existing test files pass. (`npm run typecheck` still fails on files later tasks write; that is expected.)
- [x] **Step 6: Delete** the Python files listed above. Run `cargo clippy --all-targets -j 2 -- -D warnings` and `cargo fmt --check`.
- [x] **Step 7: Commit** `feat: Rust workspace, wire types and TypeScript export`.

### Task 2: Configuration, wall clock and storage

**Files:**
- Create: `server/src/{config.rs,time.rs,storage.rs}`
- Modify: `server/src/lib.rs`, `server/Cargo.toml`

**Interfaces:**
- Consumes: `wire::{Settings, SetSettings, UpdateDevice, ViewName}`.
- Produces: CONTRACT §10 `config.rs`, `time.rs`, `storage.rs`, exactly.

- [x] **Step 1: Write the failing tests:**
  - `config::defaults`: `from_vars` with only `AUI_DATA_DIR` and `AUI_STATIC_DIR` set gives `lan_bind` `0.0.0.0:8740`, `public_bind` `Some(127.0.0.1:8741)`, `relay_mode` `Fake`, `lan_cidr` `(192.168.1.0, 24)`, `video_size` `"640x480"`.
  - `config::public_off`: `AUI_PUBLIC_BIND=off` gives `public_bind == None`.
  - `config::bad_value_names_variable`: `AUI_LAN_CIDR=nonsense` gives `Err` containing `AUI_LAN_CIDR`.
  - `config::lists`: `AUI_ALLOWED_HOSTS=a.example, b.example` gives two trimmed entries.
  - `time::ms_at_is_monotonic`: `wall.ms_at(t + 1500 ms) - wall.ms_at(t) == 1500`.
  - `storage::settings_defaults`: `lang` en, `volume` 70, `cams_enabled` true, `torch_blink` true.
  - `storage::pin_set_once`: `set_pin_hash_if_absent` returns true, then false, and the first hash stays.
  - `storage::slots_always_four`: a fresh database lists slots 1–4 with no phone and an empty room.
  - `storage::device_roundtrip`, `storage::phone_upsert`, `storage::torch_flag`, `storage::json_roundtrip`.
  - `storage::gm_session_expiry`: `gm_session(hash, now)` is `None` when `now >= expires_at`.
  - `storage::delete_sessions_except`: returns the ended ids and leaves the one kept.
  - `storage::reopen_keeps_data`: write, drop, open the same file, read the same values.
  - `storage::migrations_idempotent`: after two opens, `PRAGMA user_version == MIGRATIONS.len()`.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server config time storage` — expected: FAIL.
- [x] **Step 3: Implement.** Storage: one `rusqlite::Connection` in a `Mutex`, `journal_mode=WAL`, migrations applied in order from `user_version`; JSON values in a `kv (key TEXT PRIMARY KEY, value TEXT)` table.
- [x] **Step 4: Run** the full done-check of Global Constraints — expected: clean.
- [x] **Step 5: Commit** `feat: configuration, wall clock and SQLite storage`.

### Task 3: Auth

**Files:**
- Create: `server/src/auth.rs`
- Modify: `server/src/lib.rs`, `server/Cargo.toml`

**Interfaces:**
- Consumes: `Storage`, `Config`, `Wall`, `wire::{LoginFailures, ViewName, PAIR_ALPHABET}`.
- Produces: CONTRACT §10 `auth.rs`, exactly. Behaviour: CONTRACT §2 (Pairing, GM PIN).

- [x] **Step 1: Write the failing tests:**
  - `pairing::closed_by_default`: `start` returns `Closed`.
  - `pairing::code_shape_and_reuse`: after `open_window(300, now)`, `start` returns `Pending` with a 4-letter code from `PAIR_ALPHABET`; the same token hash again returns the same code.
  - `pairing::cap_eight`: eight different cookies and addresses are pending; the ninth gets `Full`.
  - `pairing::same_ip_replaces`: a second cookie from the same address replaces the first request; `pending().len()` stays 1.
  - `pairing::second_screen_from_same_ip_after_approval` (Review Focus 3): cookie A is taken (approved); cookie B from the same address then gets `Pending`.
  - `pairing::reject_blocks_until_window_closes`, `pairing::expires_without_keep_alive` (after `pairing_ttl`), `pairing::keep_alive_renews`, `pairing::window_closes_itself` (`expire` returns true and `pending()` is empty at `window_until`).
  - `pairing::rate_limit`: the eleventh `start` within a minute from one address returns `RateLimited`.
  - `limiter::per_ip`: five `fail` calls within a minute make `check` return `err.rate_limited` for that address and `Ok` for another.
  - `limiter::global_lock`: ten failures within ten minutes make `check` return `err.login_locked` for every address until five minutes later.
  - `auth::setup_token_created`: with no PIN, `setup_token()` is 8 letters of the alphabet and `data_dir/setup-token` holds it.
  - `auth::setup_rules`: a wrong token gives `err.bad_setup_token`; the right one returns a session and deletes the file; a second setup gives `err.pin_exists`.
  - `auth::setup_is_atomic`: two `setup_pin` calls joined together give exactly one `Ok`.
  - `auth::login_rules`: a wrong PIN gives `err.pin_wrong` and counts as a failure; PIN `12345` gives `err.bad_request` without touching argon2.
  - `auth::change_pin_ends_other_sessions`: returns the other session ids; they no longer resolve.
  - `auth::approve_names`: approving as `security` with no name twice gives `Security 1` then `Security 2`; the cookie token that was used at `start` resolves through `device_for_token` after the approval and not before.
  - `auth::hints`: user agents for Android TV, an Android phone, Windows, an iPhone, a Mac and Linux map to the six hints; anything else to `Browser`.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server auth pairing limiter` — expected: FAIL.
- [x] **Step 3: Implement.** argon2 runs in `spawn_blocking`; the limiter is checked first.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: pairing book, PIN login and GM sessions`.

### Task 4: Camera I/O and the fake DroidCam

**Files:**
- Create: `server/src/cams/{mod.rs,buffer.rs,mjpeg.rs,droidcam.rs,relay.rs}`, `tools/fake-droidcam/{Cargo.toml,src/lib.rs,src/main.rs}`, `server/tests/relay.rs`
- Modify: `Cargo.toml` (workspace member), `server/Cargo.toml` (dev-dependency), `server/src/lib.rs`

**Interfaces:**
- Consumes: `Config`, `Timings`.
- Produces: CONTRACT §10 `buffer.rs`, `mjpeg.rs`, `droidcam.rs`, `relay.rs` and `fake-droidcam`, exactly. Behaviour: CONTRACT §6 (DroidCam facts, Relay).
- The fake serves `GET /video/<size>` as `multipart/x-mixed-replace; boundary=--dcmjpeg` with a `Content-Length` per part, frames from the `image` crate (a coloured background from the name's hash and a block that moves each frame). A second video client, or `set_busy(true)`, gets HTTP 200 `text/html` containing `droidcam_busy`. `set_stalled(true)` stops sending frames but keeps the socket open. Control endpoints: `GET /v1/phone/name`, `GET /v1/phone/battery_info` (`{"level":…,"amps":…}`), `GET /v1/camera/info` (includes the torch state), `PUT /v1/camera/torch_toggle` (`Torch::Pro` → 550, `Torch::None` → 404). Binary flags: `--port --name --fps --mdns --type --real-type --busy --torch --battery`.

- [x] **Step 1: Write the failing tests:**
  - `mjpeg::any_chunking`: a stream of three parts fed one byte at a time, and in every two-way split, yields the same three JPEGs.
  - `mjpeg::no_content_length`, `mjpeg::quoted_boundary` (`boundary="--dcmjpeg"`), `mjpeg::garbage_between_parts`, `mjpeg::not_a_jpeg_dropped` (a part without `FFD8…FFD9`).
  - `mjpeg::oversize_part`: a part over 1 MiB gives no frame, `errors == 1`, and the next part parses.
  - `mjpeg::busy_page`: `is_busy_page("text/html", b"…droidcam_busy…")` is true; an `image/jpeg` type is false.
  - `buffer::seq_never_resets`: publish, `bump_gen`, publish → `seq` 1 then 2, `gen` 0 then 1, and `latest()` is `None` right after the bump.
  - `buffer::subscriber_sees_latest_only`: ten publishes without awaiting, then the receiver's value has `seq == 10`.
  - `droidcam::battery_and_torch` against the fake: battery `(80, true)` when amps > 0; `Torch::Pro` → `ProRequired`; `Torch::None` → `Unsupported`.
  - `droidcam::timeout_does_not_panic`: against a listener that accepts and never answers, `torch_toggle` returns `Timeout` in under 3 s.
  - `relay::frames_arrive`, `relay::busy` (`Link::Busy`, error `err.cam_busy`), `relay::self_busy_stays_connecting` (busy within `self_busy_window` of our own stream → `Connecting`, `err.cam_releasing`).
  - `relay::stall_reconnects`: with `frame_watchdog` 300 ms, `set_stalled(true)` leads to a second connection.
  - `relay::backoff_grows_and_resets`.
  - `relay::rebind_without_reconnect`: `bind(None)`, then `bind(Some(other))`; the fake has seen exactly one video connection and frames reach `other`.
  - `relay::one_connection_invariant`: 30 random `bind` / `retarget` / `stop` / `spawn` cycles; `max_concurrent_video_clients() == 1`.
  - `relay::unexpected_answers` (Review Focus 1): a raw listener answers, in turn, an HTML error page, an empty 200, a 302 and a 404; each time the link becomes `Backoff` with `err.cam_http` or `err.cam_bad_stream`, and the relay connects again afterwards.
- [x] **Step 2: Run** `cargo test -j 2 mjpeg buffer droidcam relay` — expected: FAIL.
- [x] **Step 3: Implement.** The relay tests run in real time with short `Timings`.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: camera relay, MJPEG parser and fake DroidCam`.

### Task 5: Signal, camera manager, torch and discovery

**Files:**
- Create: `server/src/cams/{signal.rs,manager.rs,torch.rs,discovery.rs}`, `server/tests/manager.rs`
- Modify: `server/src/cams/mod.rs`

**Interfaces:**
- Consumes: Task 4's `PhoneRelay`, `FrameBuffer`, `droidcam::*`, `FakeDroidCam`; `Storage`; `wire::{CamTile, CamSlot, KnownPhone}`.
- Produces: CONTRACT §10 `signal.rs`, `discovery.rs`, `manager.rs`, exactly. Behaviour: CONTRACT §6 (Phones/endpoints/slots, Status model, Torch).

- [x] **Step 1: Write the failing tests:**
  - `signal::table`: age < 2 s → `Live`; 2–12 s → `Lost`; over 12 s → `Offline`.
  - `signal::hysteresis`: `Lost → Live` needs two frames within 1 s; a tile stays `Lost` at least 1 s; `Offline → Live` needs 2 s of steady frames.
  - `manager::assign_shows_tile`: a tile `(slot 1, status Live)` with the room upper-cased.
  - `manager::move_rebinds`: moving the phone from slot 1 to slot 2 bumps both gens; the fake has seen exactly one video connection.
  - `manager::unassign_removes_tile_at_once`.
  - `manager::disable_and_enable`: `set_enabled(false)` → no tiles, link `disabled`, no video client on the fake; `true` → streaming again.
  - `manager::manual_host_rules`: with `relay_mode` `Real`, `8.8.8.8`, `127.0.0.1`, `169.254.1.1`, the gateway `.1` and the server's own address give `err.bad_host`; with `Off`, `127.0.0.1` is accepted.
  - `manager::endpoint_dedupe`: adding the endpoint of a known phone returns that phone's id.
  - `manager::forget_unassigns_first`.
  - `manager::tiles_change_notified_once`: two seconds of steady frames produce exactly one `ChangeKind::Tiles` call.
  - `torch::probe_at_assign`: `Torch::Ready` → `ready`, `Pro` → `pro_required`, `None` → `unsupported`.
  - `torch::blinks_while_watching_and_ends_off`: with `torch_period` 50 ms, 400 ms of watching gives 6–10 toggles; after `set_watching(false)` the fake's torch is off.
  - `torch::unknown_after_timeout`: a toggle that times out sets `torch_state` unknown and stops further toggles until `test_torch` or `torch_fix`.
  - `manager::restart_restores` (Review Focus 4): assign, set the stored torch flag on, stop, build a new manager on the same storage → the slot streams again without a new `assign`, and the fake's torch was toggled off.
  - `discovery::phone_from_service`: instance `Pixel` → id `mdns:Pixel`; a second `Pixel` → name `Pixel #2`; an address outside `lan_cidr` → `None`.
  - `manager::address_change_waits_for_reconnect`: `phone_seen` with a new address during a live stream keeps the stream, and after the next reconnect the notice `gm.notice.cam_moved` is emitted once.
  - `manager::gone_only_flips_online`: `phone_gone` never stops a relay.
- [x] **Step 2: Run** `cargo test -j 2 signal manager torch discovery` — expected: FAIL.
- [x] **Step 3: Implement.** Relays are keyed by endpoint with a per-endpoint async mutex. Discovery uses `mdns-sd` (`_droidcamobs._tcp.local.` for `Real`, `_auifakecam._tcp.local.` for `Fake`, nothing for `Off`).
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: camera manager, signal hysteresis, torch and discovery`.

### Task 6: HTTP surface and the two listeners

**Files:**
- Create: `server/src/http.rs`, `server/src/hub.rs` (only `Hub::new`, `notify`, `admit`, `close_all`, `watching`, `device_online` for now), `server/tests/common/mod.rs`, `server/tests/http.rs`
- Modify: `server/src/{lib.rs,main.rs}`

**Interfaces:**
- Consumes: Tasks 2–5.
- Produces: `App`, `Ctx`, `build`, `lan_router`, `public_router`, `run`, `shutdown`, `http::{Listener, check_origin, client_address}` per CONTRACT §10; the test helpers of CONTRACT §13; the `set-pin` and `health` subcommands. Behaviour: CONTRACT §1, §2 (origin checks), §3.

- [x] **Step 1: Write the failing tests:**
  - `origin::lan_table`: `(Host 192.168.1.220:8740, Origin http://192.168.1.220:8740)` → true; `Origin http://evil:8000` → false; no Origin → false; `Host example.com` with a matching Origin → false; a host listed in `allowed_hosts` → true; an origin listed in `allowed_origins` → true.
  - `origin::public_table`: an Origin equal to `public_url` → true; `http://192.168.1.220:8741` → false.
  - `address::public_uses_cf_header`, `address::lan_ignores_cf_header`.
  - `http::health_and_public`: `GET /api/health` → `{"ok":true,"version":…}`; `GET /api/public` → `{"lang":"en","volume":70}`.
  - `http::post_rules`: a POST with a bad Origin → 403 `{"detail":"err.bad_origin"}`; a POST without `Content-Type: application/json` → 400 `{"detail":"err.bad_request"}`.
  - `http::pair_start_closed`: `{"status":"closed"}` and an `aui_dev` cookie with `HttpOnly`, `SameSite=Lax`, `Max-Age=31536000`.
  - `http::gm_flow`: status `pin_set:false` → setup with the token → cookie `aui_gm` with `HttpOnly`, `SameSite=Strict`, `Max-Age=86400` → status `logged_in:true` → logout → `logged_in:false`.
  - `http::login_errors`: a wrong PIN → 401 `err.pin_wrong`; the sixth failure within a minute → 429 `err.rate_limited`.
  - `http::static_fallback`: `GET /gm/anything` → `index.html`; `GET /api/nope` → 404; a file in `static_dir` is served.
  - `http::public_allow_list`: on the public listener `/gm`, `/api/gm/status`, `/api/pair/start`, `/cam/1.mjpg`, `/ws/cams` and `/ws?as=gm` answer 404 whatever the `Host` header; `/` → 302 to `/play`; `/join`, `/play`, `/b/x`, `/t/x` → `index.html`; `/api/health` → 200.
  - `main::set_pin`: mismatching entries fail; matching ones change the PIN and delete every GM session.
- [x] **Step 2: Run** `cargo test -j 2 --test http origin address` — expected: FAIL.
- [x] **Step 3: Implement.** Both listeners are separate `axum::serve` calls on separate routers; peer addresses come from `into_make_service_with_connect_info`.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: HTTP endpoints, origin rules and the LAN and public listeners`.

### Task 7: Hub: the `/ws` socket, views and actions

**Files:**
- Create: `server/src/{views.rs,actions.rs}`, `server/tests/ws.rs`
- Modify: `server/src/{hub.rs,http.rs}`

**Interfaces:**
- Consumes: Tasks 2–6.
- Produces: the rest of `Hub` except `serve_cams`, `views::render`, `actions::dispatch`, the `GET /ws` route on the LAN router. Behaviour: CONTRACT §2 (Live enforcement, Authorization matrix), §4, §7, §9, §12.

- [x] **Step 1: Write the failing tests** (`server/tests/ws.rs`, real sockets, short `Timings`):
  - `ws::bad_origin_refused_before_upgrade`: HTTP 403.
  - `ws::anon_gets_hello_then_idle_close`: `?as=gm` without a session → a `hello` view; closed after `anon_idle`.
  - `ws::pairing_end_to_end`: the device starts pairing → the GM sends `set_pairing_open` → the code is in `GmView.pending` → `approve_pairing` as `spectator` → the device receives a `screen` view with a `spectator` body, and then a `paired` event.
  - `ws::revoke_falls_back_to_pairing`: `revoke_device` → the device's socket stays open and receives `{"kind":"pairing","status":"closed",…}`.
  - `ws::view_change_pushed`: `update_device` to `comms` pushes a `comms` body.
  - `ws::newer_replaces_older`: a second `/ws` for the same device closes the first with 4409.
  - `ws::ping_pong_and_timeout`: `ping` → `pong` with `now`; silence for `ws_ping_timeout` → close 4408.
  - `ws::limits`: 21 messages within a second → close 1008; a 70 KiB message → closed; malformed JSON → close 4400; the ninth socket from one address is refused.
  - `ws::forbidden_action`: a spectator sends `assign_cam` with id `x1` → `{"t":"error","code":"err.forbidden","ref":"x1"}` and the socket stays open.
  - `ws::coalescing`: 20 `notify` calls within 10 ms produce at most 2 state messages; a `notify` that changes nothing produces none.
  - `ws::state_before_event`.
  - `ws::gm_camera_actions`: `add_manual_phone` (a fake camera) with a slot, `set_room`, `unassign_cam` are reflected in `GmView.cams`.
  - `ws::settings_reach_everyone`: `set_settings {lang: "hu"}` → every connected view carries `lang: "hu"`.
  - `ws::change_pin_closes_other_gm_sockets` (4401), `ws::logout_sessions`, `ws::dismiss_notice`.
  - `ws::using_and_watching`: `use_open` → `using: true` and `watching: true` on every screen; `use_close` → `watching: false` after `watch_off_debounce`; no keepalive for `use_timeout` → `using: false`.
  - `ws::gm_session_expiry_closes_socket` (Review Focus 2): with `gm_session_ttl` 300 ms, an idle GM socket is closed with 4401.
- [x] **Step 2: Run** `cargo test -j 2 --test ws` — expected: FAIL.
- [x] **Step 3: Implement.** One task per connection; views are rendered at send time; `ActionError` becomes an `error` message with `ref` = the act id.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: hub with per-client views, actions and live re-authorisation`.

### Task 8: The `/ws/cams` sender and the debug stream

**Files:**
- Create: `server/src/hub/cams.rs`, `server/tests/cams_ws.rs`
- Modify: `server/src/{hub.rs,http.rs}`

**Interfaces:**
- Consumes: `FrameBuffer::subscribe`, `wire::pack_frame`, Task 7's hub.
- Produces: `Pacer`, `Decision`, `FrameMeta`, `Hub::serve_cams`, the routes `GET /ws/cams` and `GET /cam/{slot}.mjpg`. Behaviour: CONTRACT §5.

- [x] **Step 1: Write the failing tests:**
  - `pacer::deadline_pacing`: at 15 fps, sends are at least 66 ms apart and average 15 per second over 2 s of simulated time.
  - `pacer::resync_when_behind`: after a 1 s gap it sends one frame, not fifteen.
  - `pacer::round_robin`: with four subscribed slots that always have a new frame, no slot is served twice before every other is served once.
  - `pacer::never_twice`: the same `(gen, seq)` is never sent twice.
  - `pacer::never_stale`: a frame older than 2 s gives `Idle`.
  - `pacer::immediate_on_sub`: after `set_sub`, the first `next` returns `Send` for a subscribed slot whose frame is under 2 s old.
  - `cams::spectator_gets_frames`: binary messages with version 1, the right slot and gen, rising `seq`, `age_ms < 2000`.
  - `cams::security_only_while_using`: no frames before `use_open`; frames after it; none 500 ms after `use_close`.
  - `cams::who_is_refused`: a comms device → close 4403; no cookie → 401 before the upgrade; the GM gets frames.
  - `cams::sub_rules`: `slots: []` pauses; a malformed `sub` → close 4400; an `hb` text message arrives every `cams_hb`.
  - `cams::latest_only`: ten frames published in a burst → the client receives only the newest.
  - `cams::revoke_closes_within_a_second`: close 4403, and the device's `/ws` shows the pairing view.
  - `cams::max_fps_respected`: with `max_fps` 5, between 8 and 12 frames arrive in 2 s.
  - `cams::slow_client_is_cut` (Review Focus 5): a client that never reads is closed after `blocked_send`; a second client receives at least 80 % of its expected frames meanwhile.
  - `cams::newer_replaces_older` (4409); `cams::cams_off_stops_frames`.
  - `mjpg::gm_only`: `GET /cam/1.mjpg` → 401 without a GM session; with one, a multipart stream whose parts are the buffer's frames.
- [x] **Step 2: Run** `cargo test -j 2 pacer` and `cargo test -j 2 --test cams_ws` — expected: FAIL.
- [x] **Step 3: Implement.** One sender task per connection drives the `Pacer`; the relay never awaits a client.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: paced camera frames over WebSocket and the GM debug stream`.

### Task 9: Theme: finish and test

**Files:**
- Create: `frontend/src/i18n/i18n.test.ts`
- Modify: `frontend/src/{theme,components,sound,i18n}/*` as review finds necessary

**Interfaces:**
- Consumes: the `theme` prompt of `docs/handoff/phase1-build-workflow.js` (lines 85–92) and `FE_STYLE` (lines 32–38); CONTRACT §8 and §11. The existing files were written in one pass and never reviewed or run: review and complete them, do not start over.
- Produces: the components, `sound` and `i18n` APIs of CONTRACT §11.

- [x] **Step 1: Write** `i18n.test.ts`: `parity` (every en namespace file has exactly the keys of its hu file), `interpolation` (`t('common.x', {name: 'A'})`), `plurals` (`key_one` / `key_other` through `Intl.PluralRules`), `fallback` (a key missing in hu falls back to en, a key missing everywhere returns the key), `glyphs` (`hasGlyphsOutsideLatin1('ő')` is true and `'é'` is false).
- [x] **Step 2: Run** `npm test` in `frontend/` — expected: the new test file fails or passes depending on the existing code; make every case pass.
- [x] **Step 3: Apply the look of 2026-12-22**, which overrides the September prompt wherever that describes the look: the character component is `components/CrewBot.tsx` (the three drawings of `design/mockups/Crew.dc.html`, viewBox `0 0 100 124`; `dead` wins over `ghost`); the role and accent tokens are `--c-saboteur` (`#FF4D6D`), `--c-accent` (`#6CF0B0`), `--c-accent-ink`, `--c-accent-bg`, and the Button/Pill tone is `'accent'`; the page title and every visible app name are `Sus House`; the page background is the `.backdrop` dot grid; the sounds are the game's own short blips. Done 2026-12-22: the old-look word search (kept in the build ledger) prints nothing for `frontend/`.
- [x] **Step 3b: Review** each theme file against its brief: the other token names exactly as in `FE_STYLE`, `.font-splash` with the `'Luckiest Guy', 'Lilita One', sans-serif` stack, the `CrewBot` drawing copied from the new mock-up (`Crew.dc.html`: alive, switched off, ghost), the colours and words of `docs/DECISIONS.md` (the look of 2026-12-22), sounds safe before unlock. Fix what is wrong.
- [x] **Step 4: Run** `npm test` and `npx tsc --noEmit -p frontend 2>&1` — expected: tests pass; type errors only in files of Tasks 10 and 11.
- [x] **Step 5: Commit** `feat: theme, components, sounds and i18n reviewed and tested`.

### Task 10: Monitor and kiosk views

**Files:**
- Create: `frontend/src/monitor/{Monitor.tsx,Feed.tsx,monitor.css}`, `frontend/src/views/{Security.tsx,Spectator.tsx,Kiosk.tsx,kiosk.css}`, `frontend/src/i18n/{en,hu}/monitor.json`
- Modify: `frontend/src/api/cams.ts`, `frontend/src/monitor/{layout.ts,tiles.ts}` as review finds necessary

**Interfaces:**
- Consumes: the `monitor` prompt (lines 96–105) and `FE_STYLE`, where the mock-ups win over the prompt's words (the corner button says `WATCH`, the character is `CrewBot`); `design/mockups/Main.dc.html` and `Spectator.dc.html`; Task 9's components; CONTRACT §5 (client decode rules), §8.
- Produces: default exports `Security({ view })`, `Spectator({ view })`, `Kiosk({ children, lowMotion })`, and `Monitor` with the props `monitor`, `watching`, `lowMotion`, `lang`. All four `Monitor.mode` values are built now.

- [x] **Step 1: Extend the tests** `cams.test.ts` and `layout.test.ts` where the existing ones miss a rule: a frame whose `gen` differs from the tile's is dropped; a `seq` not above the last drawn is dropped; `layoutFor(3)` is two cells on top and one centred below; reconnect delays stay within 0.5–8 s with ±30 % jitter.
- [x] **Step 2: Run** `npm test` — expected: new cases fail where the code is missing.
- [x] **Step 3: Implement** the missing components and review the existing `api/cams.ts`, `layout.ts`, `tiles.ts` against the brief.
- [x] **Step 4: Run** `npm test` — expected: PASS.
- [x] **Step 5: Commit** `feat: camera monitor with Security, Spectator and kiosk views`.

### Task 11: Shell and GM console

**Files:**
- Create: `frontend/src/views/gm/{ScreensPanel.tsx,SecurityPanel.tsx,NoticesPanel.tsx,gm.css}`, `frontend/src/i18n/{en,hu}/{pairing,gm}.json`
- Modify: `frontend/src/{main.tsx,App.tsx}`, `frontend/src/api/{state.ts,http.ts}`, `frontend/src/views/{Pairing.tsx,ComingSoon.tsx}`, `frontend/src/views/gm/*` as review finds necessary

**Interfaces:**
- Consumes: the `shell-gm` prompt (lines 109–123) and `FE_STYLE`, where the mock-up wins over the prompt's words; `design/mockups/GM.dc.html`; Tasks 9 and 10; CONTRACT §8, §11.
- Produces: the complete app for Phase 1. On `/join`, `/play`, `/b/*`, `/t/*` it renders `ComingSoon`.

- [x] **Step 1: Extend** `state.test.ts` and `views/gm/logic.test.ts` where a rule is untested: no reconnect after close 4401 and 4409; the backoff resets after 10 s connected; the reducer keeps the last view when an `error` message arrives.
- [x] **Step 2: Run** `npm test` — expected: new cases fail where code is missing.
- [x] **Step 3: Implement** the missing panels and the CSS; check that the set-PIN and login screens in `GmApp.tsx` are complete; review every existing file of this module against the brief.
- [x] **Step 4: Run** `npm run typecheck`, `npm test`, `npm run build` — expected: all clean, for the first time in this plan.
- [x] **Step 5: Commit** `feat: GM console and app shell complete`.

### Task 12: Deploy files and documentation

**Files:**
- Create: `Dockerfile`, `compose.yaml`, `deploy/build.sh`, `scripts/{bundle.py,deploy.py,check_deploy.py}`
- Modify: `.dockerignore`, `README.md`, `docs/SETUP.md`

**Interfaces:**
- Consumes: the `deploy` prompt (lines 127–135) for the scripts, with these changes: the image is built in three stages (`node:22-bookworm-slim` builds `frontend/dist`; `rust:1-bookworm` runs `cargo build --release -p aui-server` with BuildKit cache mounts for the cargo registry and `target/`, then copies the binary out of the cache mount; `debian:bookworm-slim` runs it as uid 10001 with `/app/data` and `/app/static`). The bundle holds `Cargo.toml`, `Cargo.lock`, `.cargo/`, `server/`, `tools/`, the front-end sources, `Dockerfile`, `compose.yaml`, `.dockerignore`, `deploy/`.
- `compose.yaml`: project `amongus-irl`, `network_mode: host`, `restart: unless-stopped`, `env_file: .env` (created on the server, never in the repo; it holds `AUI_PUBLIC_URL`, `AUI_VAPID_SUBJECT` and the real `AUI_LAN_CIDR`, because the built-in default is an example range), environment `AUI_RELAY_MODE=real`, `AUI_DATA_DIR=/app/data`, `AUI_STATIC_DIR=/app/static`, `AUI_LAN_BIND=0.0.0.0:8740`, `AUI_PUBLIC_BIND=127.0.0.1:8741`; volume `data`; `no-new-privileges`, `cap_drop: [ALL]`, `mem_limit: 256m`, json-file logs 5 MB × 3; health check `["CMD", "/app/aui-server", "health"]`.
- `deploy/build.sh` adds the ufw rule for port 8740 from the `AUI_LAN_CIDR` of the server's `.env` only (it refuses to run without one); it adds no rule for 8741.
- Produces: `python scripts/check_deploy.py` and `python scripts/deploy.py --dry-run` exit 0.

- [x] **Step 1: Write** `scripts/check_deploy.py` first: it fails unless the Dockerfile has the three stages and a non-root user, and `compose.yaml` has host networking, both bind variables, the health check, the hardening keys, and no value containing a host name.
- [x] **Step 2: Run** `python scripts/check_deploy.py` — expected: FAIL (files missing).
- [x] **Step 3: Write** the Dockerfile, `compose.yaml`, `deploy/build.sh`, `scripts/bundle.py`, `scripts/deploy.py` (copy the pattern of the two scripts the brief names; the server's address and login come from the private access file outside the repo; the password is read from the access file, written to the remote sudo's stdin, and never printed or logged).
- [x] **Step 4: Run** `python scripts/check_deploy.py` and `python scripts/deploy.py --dry-run` — expected: both exit 0.
- [x] **Step 5: Update** `README.md` (status, Rust server, the two listeners, how to run locally: `cargo run -j 2 -p aui-server`, `cargo run -j 2 -p fake-droidcam -- --port 4801`, `npm run dev`) and `docs/SETUP.md` (phones reach the game through the public address; screens through the LAN address).
- [x] **Step 6: Commit** `feat: Docker image, compose file and deploy scripts`.

### Task 13: End-to-end test and visual check

**Files:**
- Create: `server/tests/e2e_smoke.rs`
- Modify: whatever the checks show to be wrong

**Interfaces:**
- Consumes: everything above. This task may edit any file.

- [x] **Step 1: Write** `e2e_smoke.rs`: start the app with two fake cameras; set the PIN with the setup token; as GM add both cameras to slots 1 and 2 with rooms; open pairing; pair a second client as `spectator`; assert binary frames for slots 1 and 2 with rising `seq`; stop camera 2 and assert its tile becomes `lost` and then disappears; revoke the device and assert `/ws/cams` closes with 4403 and `/ws` shows the pairing view; assert `GET /` serves `index.html`.
- [x] **Step 2: Run** `cargo test -j 2 --test e2e_smoke` — expected: PASS after fixing what it finds.
- [x] **Step 3: Run the app locally** (server with `AUI_RELAY_MODE=off` and `AUI_STATIC_DIR=frontend/dist`, two fake cameras on ports 4801 and 4802). With the Playwright browser tools, take screenshots at 1920×1080 and 1280×720 of: pairing, Security idle, the monitor with 1, 2, 3 and 4 cameras, a lost feed, the Spectator wall, and the GM console (also at 390×844). Compare each with its mock-up in `design/mockups/` and with `docs/images/`; fix differences in layout, colours, outlines and spacing.
- [x] **Step 4: Run** a Lighthouse audit (Chrome DevTools tools) on `/` and `/gm`; fix accessibility findings and anything that blocks rendering.
- [x] **Step 5: Run** the full done-check, front end included — expected: clean.
- [x] **Step 6: Commit** `test: end-to-end smoke test and visual fixes`.

### Task 14: Deploy to the devserver and connect the tunnel

Run by the orchestrating session, not by an implementer agent: it uses the saved server login and changes infrastructure outside the repo.

- [x] **Step 1:** On the devserver, confirm ports 8740 and 8741 are free (`ss -ltn`).
- [x] **Step 2:** Create `~/amongus-irl/.env` there with `AUI_PUBLIC_URL`, `AUI_VAPID_SUBJECT` and the real `AUI_LAN_CIDR`.
- [x] **Step 3:** Run `python scripts/deploy.py`. Expected: the build log ends with the health check passing and prints the GM setup token.
- [ ] **Step 4:** Save a copy of the tunnel's current configuration outside the repo. Create the DNS record first, then add the ingress rule from the public name to `http://127.0.0.1:8741`.
- [ ] **Step 5:** Verify from outside the LAN path: `GET {AUI_PUBLIC_URL}/api/health` → 200; `{AUI_PUBLIC_URL}/gm`, `/api/gm/status`, `/ws/cams` → 404. Verify on the LAN: `GET http://<the server's address>:8740/api/health` → 200 and the GM console loads.
- [x] **Step 6:** Write the undo steps (remove the ingress rule and the DNS record, `docker compose down`) into the private notes, and give the setup token to the owner.

### Task 15: Phase review

- [x] **Step 1:** One whole-phase review against `docs/CONTRACT.md`: security (origin rules, cookies, the public allow-list, limits), realtime behaviour (the one-connection invariant, pacing, reauth), match with the mock-ups, code quality.
- [x] **Step 2:** One round of fixes for what the review finds; the rest goes to `followups.md`.
- [ ] **Step 3:** Update `currentstate.md` and `progress.md` (done). Scan the branch for private strings (done), then push `dev` (waits for the owner: the push replaces the public history).

**Owner's test (does not block Phase 2):** real DroidCam phones and the TV, following `docs/SETUP.md`. `dev` is merged into `main` after it passes.

# Phase 2 (game core) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A complete round of the real-life game without tasks: join by QR, badges, roles, delayed badge kills, reports, meetings, voting, vote-out, comms sabotage, win detection, web push, and the GM's live console.

**Architecture:** The rules live in a pure Rust engine (`server/src/game/`): one `Game` value, one mutator `apply(cmd, now_ms, rng)` that returns effects, and read-only view builders. A thin service locks it, saves a JSON snapshot after every change, delivers effects through the hub and web push, and runs one timer task. Phones are a third principal next to devices and the GM, reachable through the public listener.

**Tech Stack:** as Phase 1, plus `web-push-native` 0.6 and `proptest` (dev only) on the server, `jsqr` 1.4 and `qrcode-generator` 2.0 (front end), `@playwright/test` (dev only).

**Spec:** `docs/CONTRACT-PHASE2.md` (binding; read it completely), on top of `docs/CONTRACT.md` and `docs/DECISIONS.md`.

## Global Constraints

The Global Constraints of `2026-12-21-phase1-rust-cams.md` apply unchanged. In addition:

- The engine (`server/src/game/` except `service.rs`) has no I/O, no clock and no globals: time and randomness are parameters.
- A front-end task may start only when its mock-up file exists in `design/mockups/`; its "Consumes" line names the file. If the file is missing, stop and report.
- Every player screen is built for 360–430 px wide portrait phones, on Chrome for Android and Safari for iPhone.
- Nothing a crew member's phone receives may reveal a role, a pending kill or a killer (CONTRACT-PHASE2 §3, secrecy rule).

## Review Focus

1. A phone sleeps and reconnects at any moment (mid-vote, while dying, during the reveal): the view alone puts the right screen back; no event is needed. Tests in Tasks 5 and 10.
2. A badge link opens in a new tab while the app is already open, or an old link is opened again later: the pending scan is sent exactly once and expires after 60 s. Test in Task 8.
3. The server restarts during a meeting or with a kill pending: the snapshot comes back and overdue timers fire at once, in order. Tests in Tasks 4 and 6.
4. Every guest shares one public IP address: 15 joins within a minute and 15 player sockets from one address all work. Test in Task 6.
5. Vote edge cases: nobody votes, everybody skips, a tie, a voter whose pending kill landed when the meeting started. Tests in Task 4.

## Rulings before the build (2026-12-22, after Phase 1)

These close gaps between this plan and what Phase 1 built. They are binding like the spec.

1. **Colours:** 15, as in CONTRACT-PHASE2 §1 and `docs/DECISIONS.md`.
2. **Rules for running things** (every task): `-j 2` for cargo; every test run has a time limit and is killed with its whole process tree (120 s for one test binary, 600 s for the full suite); no deliberate-break runs and no scripts that re-run tests in a loop; no sound may leave the PC (browsers are started with `--mute-audio`, the game's volume is 0); helper files go outside the repo; a task stops only the processes it started.
3. **Property tests (Task 5):** `proptest` is added as a dev-dependency there. At most 64 cases per property, so the suite stays inside its time limit. If proptest writes a regression file, the failing case becomes a named unit test and the file is not committed.
4. **Socket caps (Task 6):** the total becomes 128. Player sockets are exempt from the per-address cap (there is one per player). Sockets with no right yet (anon and pairing) keep their own cap of 32. Camera sockets and screens are as in Phase 1.
5. **Public listener (Task 6):** Phase 1's allow-list stays (health, public info, `robots.txt`, static files); the "coming soon" pages are replaced by the app. Added: the player routes and `GET /ws?as=player` only. `/ws?as=device`, `/ws?as=gm`, `/ws/cams`, `/cam/*`, `/gm` and every `/api/gm/*` and `/api/pair/*` path stay 404 there, and `public_listener_still_closed` asserts each one. Every POST and the socket upgrade on the public listener pass the same origin check as on the LAN listener, against the public URL's host; a test sends a foreign `Origin` to `POST /api/join` and to the upgrade.
6. **Client address on the public listener:** as built in Phase 1 (the tunnel's header, else the peer). All guests may share one address; the limits of CONTRACT-PHASE2 §2 already allow for that.
7. **Web push (Task 7):** the crate `web-push` 0.11 needs OpenSSL to build, which neither the development PC nor the image has, so it is NOT used. `web-push-native` 0.6 (pure Rust, checked on crates.io on 2026-12-22) builds the request; the existing `reqwest` client sends it with a rustls feature (in `reqwest` 0.13 both rustls features check certificates against the system's store). The runtime image has no certificate store, so the Dockerfile's last stage installs `ca-certificates`, the only package change, and `scripts/check_deploy.py` learns it. No native TLS library, no OpenSSL. Look both crates' current features up before writing. `AUI_VAPID_SUBJECT` is added to `.env.example`, `compose.yaml`, `docs/SETUP.md` and the expected keys of `scripts/check_deploy.py` in the same task. `sw.js` is served with `Cache-Control: no-cache`.
8. **Countdowns (Tasks 10 to 13):** every `ends_at`, `ready_at` and `until` is server time. Pages count down against the server's clock (`now` of the last `state` or `pong` message plus the time passed since it arrived), never against the device's own clock.
9. **End-to-end test (Task 14):** badge tokens are random, so no QR video file is committed. The test reads a badge's URL from the GM console, draws its QR in a page, saves it as a one-frame MJPEG outside the repo and starts the scanner browser with that file. Every wait has a deadline.
10. **Deploy (Task 14):** the controller runs the deploy. If the tunnel for the public address does not exist yet, the public listener is checked on the server itself.

## File structure

```
server/src/game/mod.rs, state.rs     Game, Player, Cmd, Effect, settings
server/src/game/lobby.rs             join, profile, badges, start, roles, new lobby
server/src/game/play.rs              scans, delayed kills, sabotage, win check
server/src/game/meeting.rs           stages, votes, tally, vote-out
server/src/game/view.rs              player, GM, screen and station views
server/src/game/service.rs           lock, snapshot, effects, timer
server/src/players.rs, push.rs       player sessions; VAPID and sending
server/tests/game_props.rs, game_ws.rs
frontend/src/api/player.ts           join, me, relink, push calls
frontend/src/play/…                  every phone screen, scanner, wake lock, push
frontend/src/screens/…               overlays and the spectator lobby
frontend/src/views/{CommsStation,EmergencyStation}.tsx
frontend/src/views/gm/{LivePanel,PlayersPanel,GameSettingsPanel}.tsx, print/…
frontend/src/components/Qr.tsx, frontend/public/sw.js
e2e/round.spec.ts
```

---

### Task 1: Wire types for the game

**Files:**
- Modify: `server/src/wire.rs`, `frontend/src/api/gen/*` (generated)

**Interfaces:**
- Produces: every shape of CONTRACT-PHASE2 §3 and §4 and the bodies of §2 as serde + ts-rs types: `Color`, `Role`, `Winner`, `GamePhaseName`, `MeetingStage`, `MeetingReason`, `PublicPlayer`, `Me`, `PlayerPhase`, `PlayerView`, `VoteOut`, `ScreenGame`, `Overlay`, `CommsBody`, `EmergencyBody`, `GmGame`, `GmPlayer`, `GameSettings`, `GameSettingsPatch`, `ScanOutcome`, the new `Action` and `ServerEvent` variants, `JoinBody`, `RelinkBody`, `PlayerMe`, `PushKey`, `PushSub`. `View` gains `Player(PlayerView)`; `SecurityBody` and `SpectatorBody` gain `game`; `GmView` gains `game`.

- [x] **Step 1: Write the failing tests** in `wire.rs`:
  - `player_phase_tags`: each `PlayerPhase` variant serializes with `"phase":"lobby" | "reveal" | "playing" | "meeting" | "ended"`.
  - `overlay_tags`: `"kind":"lobby" | "hush" | "meeting_called" | "vote_out" | "ended"`.
  - `vote_skip_parses`: `{"type":"vote","target":null}` parses to `Vote { target: None }`.
  - `settings_patch_ranges`: `validate()` gives `err.bad_request` for `kill_cooldown_s` 9 and 121, `voting_s` 14, `saboteurs` 4, and for `kill_delay_max_s` below the patched or current minimum; a patch of in-range values is `Ok`.
  - `colors_are_fifteen`: `Color::ALL.len() == 15` and the names equal the list in CONTRACT-PHASE2 §1.
  - `join_body_bounds`: an 11-character name and a 5-letter code fail `validate()`.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server wire` — expected: FAIL.
- [x] **Step 3: Implement** the types.
- [x] **Step 4: Run** `node scripts/gen-types.mjs` and the full done-check — expected: clean (front-end typecheck may need the two new `game` fields added to test fixtures).
- [x] **Step 5: Commit** `feat: wire types for players, game views, actions and events`.

### Task 2: Engine: lobby, badges and start

**Files:**
- Create: `server/src/game/{mod.rs,state.rs,lobby.rs}`
- Modify: `server/src/lib.rs`

**Interfaces:**
- Produces: `Game::new`, `Game::apply` for `Join`, `SetProfile`, `Leave`, `LinkBadge`, `Scan` (lobby rules 1–2 only), `SetSettings`, `Start`, `NewLobby`, `RotateJoinCode`, `SetPush`, `Tick` (the reveal end only), and `Game::next_deadline`, with the types `Cmd`, `Effect`, `To`, `Actor`, `PushKind`, `PlayerId` of CONTRACT-PHASE2 §6. `Game` derives `Serialize`, `Deserialize`, `PartialEq`, `Clone`. Rules: CONTRACT-PHASE2 §1 (Players, badges, lobby; Phases).

- [x] **Step 1: Write the failing tests** (`game/lobby.rs`, a seeded `StdRng`):
  - `new_game`: 15 badges numbered 1–15 with 15 distinct 16-character tokens of the badge alphabet; phase lobby; a 4-letter join code.
  - `join_rules`: wrong code → `err.bad_join_code`; a name of spaces or of 11 characters → `err.name_invalid`; `"  Ann "` is stored as `Ann`; `ann` after `Ann` → `err.name_taken`; a used colour → `err.color_taken`; the 16th player → `err.lobby_full`.
  - `join_outside_lobby`: `err.game_running`.
  - `profile_and_leave_only_in_lobby`: `err.not_in_lobby` otherwise; `Leave` returns `Effect::Gone`.
  - `scan_links_badge`: scanning an unlinked badge links it (`linked`, the badge's number); scanning a second unlinked badge moves the player; a badge linked to someone else → `badge_taken`.
  - `gm_link_badge`: linking a badge that another player holds takes it from that player; `badge: None` unlinks.
  - `start_problems`: 3 players → `err.too_few_players`; a player without a badge → `err.badge_missing`; `saboteurs: 3` with 5 players → `err.too_many_saboteurs`.
  - `auto_saboteurs`: 4 → 1, 6 → 1, 7 → 2, 9 → 2, 10 → 3, 15 → 3.
  - `start_deals_and_reveals`: phase reveal with `ends_at == now + 8000`; the saboteur count is right; the same seed deals the same roles.
  - `reveal_ends`: `Tick` at `ends_at` → playing; every saboteur's `kill_ready_at == now + 60_000`; the emergency and sabotage cooldowns are set.
  - `new_lobby_keeps_people`: players, colours and badges stay; roles and deaths are cleared; the join code differs.
  - `snapshot_roundtrip`: `serde_json` out and in gives an equal `Game`, in the lobby and after the start.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server game::lobby` — expected: FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: game engine with lobby, badges and role dealing`.

### Task 3: Engine: scans, delayed kills and winning

**Files:**
- Create: `server/src/game/play.rs`
- Modify: `server/src/game/{mod.rs,state.rs}`

**Interfaces:**
- Consumes: Task 2.
- Produces: `apply` for `Scan` (rules 3–9), `AckDeath`, `UndoKill`, `Kick`, `End`, and `Tick` landing kills; the private `fn check_win(&mut self) -> Option<Winner>` that Task 4 calls. Rules: CONTRACT-PHASE2 §1 (Scanning a badge; Kills are delayed; Winning; Other rules).

- [x] **Step 1: Write the failing tests** (`game/play.rs`):
  - one test per row 3–9 of the scan table, each asserting the `scan_result` outcome and that nothing else changed for rows 3, 5, 6, 7 and 8.
  - `kill_delay_in_range`: with the defaults, 200 seeded kills all have `dying_at - now` within 10 000–20 000 ms; with min = max = 10 the delay is exactly 10 000.
  - `victim_alive_until_due`: at `dying_at - 1` the victim is alive and their `player_view` equals what it was before the scan.
  - `kill_lands`: `Tick` at `dying_at` → dead with cause `killed`, an unreported body, `Effect::Event { to: Player(victim), event: killed }` and `Effect::Push { kind: Killed }`.
  - `cooldown_restarts_at_scan`: the killer's `kill_ready_at == scan time + 60_000`.
  - `second_saboteur_gets_nothing`: scanning a crew member who is already dying → `nothing`, and that saboteur's cooldown is unchanged.
  - `report_starts_meeting`: scanning a body → phase meeting with reason `body` and the body's player.
  - `ghost_self_and_unknown_token`: all three → `nothing`.
  - `saboteurs_win_on_parity`: 2 saboteurs and 3 crew members; one kill lands → phase ended, winner saboteurs, reason `kills`.
  - `undo_pending_kill`, `undo_landed_kill` (alive again, no body).
  - `kick_in_game`: dead with cause `kicked`, no body, `Effect::Gone`, and the win check ran.
  - `ack_death_sets_seen`; `next_deadline_is_earliest`.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server game::play` — expected: FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: badge scans, delayed kills and win detection`.

### Task 4: Engine: meetings and voting

**Files:**
- Create: `server/src/game/meeting.rs`
- Modify: `server/src/game/{mod.rs,state.rs,play.rs}`

**Interfaces:**
- Consumes: Tasks 2–3.
- Produces: `apply` for `CallMeeting`, `Vote`, `MeetingAdvance`, and `Tick` through the meeting stages. Rules: CONTRACT-PHASE2 §1 (Meetings).

- [x] **Step 1: Write the failing tests** (`game/meeting.rs`):
  - `emergency_rules`: outside playing → `err.not_playing`; comms sabotaged → `err.comms_down`; cooldown running → `err.emergency_cooldown`; a dead caller → `err.not_alive`; no meetings left → `err.no_meetings_left`; the GM (`caller: None`) is bound by none of them except the phase.
  - `meeting_start_lands_kills_without_bodies`: a pending kill lands with no body; older unreported bodies are cleared; effects hold `sound alarm` to `All` and `Push { kind: Meeting }` for every player.
  - `meeting_start_can_end_the_game`: when the landing kill gives parity → phase ended, no meeting.
  - `stage_lengths`: gather 45 s by default; `gather_s: 0` → 4 s; `discussion_s: 0` skips discussion; voting 60 s; results 6 s; vote-out 7 s.
  - `voting_ends_early`: once every living player has voted, the stage is results at that moment.
  - `meeting_advance_skips_one_stage`.
  - `vote_rules`: a dead player → `err.not_alive`; twice → `err.already_voted`; a dead or unknown target → `err.bad_target`; outside voting → `err.not_voting`.
  - `tally_plurality`, `tally_tie` (nobody, `tie: true`), `tally_skip_wins_or_ties` (nobody), `tally_nobody_voted` (nobody).
  - `reveal_role_off`: `role` and `saboteurs_left` are `None`.
  - `anonymous_votes`: `voters` empty, `vote_count` right.
  - `last_saboteur_voted_out`: after the vote-out stage → ended, winner crew, reason `votes`.
  - `back_to_playing_restarts_cooldowns`: `kill_ready_at == meeting end + 60_000`.
  - `dying_voter_cannot_vote` (Review Focus 5): a player whose kill landed at the meeting start gets `err.not_alive`.
  - `overdue_timers_fire_in_order` (Review Focus 3): a snapshot taken in gather, restored, then one `Tick` ten minutes later ends in playing or ended and the tally was applied.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server game::meeting` — expected: FAIL.
- [x] **Step 3: Implement.** `Tick` loops while a deadline is due.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: meetings, voting and vote_out`.

### Task 5: Engine: sabotage, views and invariants

**Files:**
- Create: `server/src/game/view.rs`, `server/tests/game_props.rs`
- Modify: `server/src/game/{mod.rs,play.rs}`

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces: `apply` for `Sabotage` and `CommsFixed`; `player_view`, `gm_game`, `screen_game`, `monitor_override`, `comms_body`, `emergency_body`, `blocks_watching` (CONTRACT-PHASE2 §6). Rules: §1 (Comms sabotage), §3.

- [x] **Step 1: Write the failing tests:**
  - `sabotage_rules`: a crew member → `err.not_saboteur`; cooldown → `err.sabotage_cooldown`; already active → `err.sabotage_active`; a saboteur ghost succeeds; `CommsFixed` with nothing to fix → `err.no_sabotage`; fixing restarts the cooldown.
  - `monitor_override`: `comms_down` during a sabotage outside a meeting; `meeting` with the stage's `ends_at` during a meeting; `None` otherwise. `blocks_watching` is true in both.
  - `emergency_body_states`: idle (lobby), ready, cooldown (with `cooldown_until`), locked (sabotage), meeting; `can_call` is false for a caller with no meetings left.
  - `screen_overlays`: `lobby` for the spectator only; `hush` during the reveal; `meeting_called` during the first 4 s of gather and `None` after; `vote_out`; `ended`.
  - `player_view_shapes`: lobby `free_colors` has 15 minus the used ones; reveal `teammates` is empty for a crew member; playing `saboteur` is `None` for a crew member and has `kill_ready_at: None` for a dead saboteur; meeting `voters` are empty before results; `ended.won` is right for both roles.
  - `view_restores_after_snapshot` (Review Focus 1): in every phase and meeting stage, `player_view` of every player is equal before and after a snapshot round-trip.
  - `gm_game_shows_everything`: roles, `dying_at`, `start_problems`, and a log capped at 100.
  - Property tests (`game_props.rs`, proptest, sequences of up to 200 random commands over 4–15 players with time moving forward): `never_panics`; `saboteur_count_constant` between `Start` and `NewLobby`; `only_living_crew_are_dying`; `playing_means_not_won`; `ended_has_winner`; `snapshot_roundtrip_every_step`; `crew_view_is_secret`: before ended, the JSON of every crew member's view, with the meeting's `result` taken out, contains neither `"role":"saboteur"` nor `dying_at`, and its `teammates` are empty; with `reveal_role` off, `result.role` and `result.saboteurs_left` are null.
- [x] **Step 2: Run** `cargo test -j 2 -p aui-server game` and `cargo test -j 2 --test game_props` — expected: FAIL.
- [x] **Step 3: Implement.**
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: comms sabotage, game views and engine invariants`.

### Task 6: Service: player sessions, sockets and timers

**Files:**
- Create: `server/src/{players.rs,game/service.rs}`, `server/tests/game_ws.rs`
- Modify: `server/src/{lib.rs,storage.rs,hub.rs,views.rs,actions.rs,http.rs}`, `server/tests/common/mod.rs`

**Interfaces:**
- Consumes: Tasks 1–5; Phase 1's hub and HTTP surface.
- Produces: `GameService`, `Players` (CONTRACT-PHASE2 §6); `App.game` and `App.players`; `hub::Role::Player`, `Want::Player`, `Target::{Player, Players, Screens}`, `ConnInfo.player_id`; the routes of CONTRACT-PHASE2 §2 on both routers; dispatch of every action of §4; `views::render` for players and the `game` parts of screen and GM views; `Monitor.mode` and `watching` taken from `monitor_override` / `blocks_watching`. Test helpers: `TestApp::player(name, color) -> Player` (joins and opens the socket), `TestApp::badge_token(number)`.

- [x] **Step 1: Write the failing tests** (`server/tests/game_ws.rs`):
  - `join_sets_cookie`: on the public listener the cookie has `Secure`, `HttpOnly`, `SameSite=Lax`, `Max-Age=43200`; on the LAN listener it has no `Secure`.
  - `join_errors`: 403 `err.bad_join_code`; 409 `err.name_taken`; 422 `err.name_invalid`.
  - `player_socket_needs_cookie`: 401 before the upgrade.
  - `relink_moves_the_session`: the old socket closes with 4401, the old cookie no longer resolves, the new one shows the same player.
  - `round_over_sockets`: five players join and link badges; the GM starts; after the reveal the GM view names the saboteur; with both kill delays set to 0 the saboteur scans a crew member's badge token → `scan_result` `kill`, and the victim gets a `killed` event and a view with `alive: false`; another player scans the body → every view is in the meeting; votes put the saboteur out → every view is `ended` with winner `crew`.
  - `timer_lands_kill_without_clients`: with delays of 1 s, the victim's view changes about 1 s after the scan with no other message sent.
  - `restart_restores_game` (Review Focus 3): mid-meeting, build a new app on the same data directory → the cookies still work and the phase and stage are the same.
  - `shared_ip_party` (Review Focus 4): 15 joins from one address within a minute succeed; all 15 sockets are admitted on the public listener; the 31st join within the minute → 429.
  - `scan_rate_limit`: the third scan within a second → `err.rate_limited`.
  - `kick_ends_session`: the socket closes with 4401 and the cookie is dead.
  - `stations`: a comms device's `comms_fixed` clears a sabotage; an emergency device's `call_meeting` starts a meeting; a spectator sending `call_meeting` → `err.forbidden`.
  - `monitor_follows_game`: screens show `comms_down` during a sabotage and `meeting` with `ends_at` during a meeting; `watching` is false in both even while a Security station is using.
  - `public_listener_still_closed`: `/gm`, `/api/gm/status` and `/ws?as=gm` answer 404 there.
- [x] **Step 2: Run** `cargo test -j 2 --test game_ws` — expected: FAIL.
- [x] **Step 3: Implement.** `GameService::apply` never holds the lock across an await; effects are delivered after the snapshot is saved.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: player sessions, game service and sockets`.

### Task 7: Web push

**Files:**
- Create: `server/src/push.rs`, `frontend/public/sw.js`, `frontend/src/play/push.ts`, `frontend/src/play/push.test.ts`
- Modify: `server/src/{lib.rs,http.rs,game/service.rs,storage.rs}`, `server/Cargo.toml`

**Interfaces:**
- Consumes: Task 6; CONTRACT-PHASE2 §5. Fetch the `web-push-native` 0.6 docs before writing.
- Produces: `Push` and `endpoint_allowed` (CONTRACT-PHASE2 §6); the two `/api/push/*` routes; `Effect::Push` delivery; in the front end `canPush(env: { secure: boolean; hasPushManager: boolean }): boolean`, `enablePush(): Promise<boolean>` (registers `/sw.js`, asks for permission, subscribes with the server key, posts the subscription). The sender sits behind `trait PushSender` so tests need no network.

- [x] **Step 1: Write the failing tests:**
  - `endpoint_allowed_table`: `https://fcm.googleapis.com/fcm/send/x` → true; `https://updates.push.services.mozilla.com/x` → true; `https://web.push.apple.com/x` → true; `http://fcm.googleapis.com/x`, `https://evil.example/x`, `https://fcm.googleapis.com.evil.example/x` → false.
  - `vapid_key_is_stable`: the same public key after a restart on the same storage.
  - `subscribe_replaces`; `subscribe_bad_endpoint` → 422 `err.bad_push_endpoint`.
  - `payload_shape`: the sender receives exactly `{"t":"killed","lang":"en"}` for a landed kill and `{"t":"meeting","lang":"en"}` for every player at a meeting start.
  - `gone_deletes_subscription`: a sender answering "gone" removes the row.
  - `hanging_sender_does_not_delay_the_game`: with a sender that never returns, the scan that lands a kill still answers within 200 ms.
  - `push.test.ts`: `canPush({secure: false, hasPushManager: true})` and `canPush({secure: true, hasPushManager: false})` are false; the base64url key decodes to 65 bytes.
- [x] **Step 2: Run** the tests — expected: FAIL.
- [x] **Step 3: Implement.** The worker's texts live in a small en/hu table inside `sw.js`.
- [x] **Step 4: Run** the full done-check — expected: clean.
- [x] **Step 5: Commit** `feat: web push for kills and meetings`.

### Task 8: Phone shell: join, lobby and routing

**Files:**
- Create: `frontend/src/api/player.ts`, `frontend/src/play/{PlayApp.tsx,Join.tsx,Lobby.tsx,Menu.tsx,pending.ts,pending.test.ts,colors.ts,wakelock.ts,play.css}`, `frontend/src/i18n/{en,hu}/play.json`
- Modify: `frontend/src/App.tsx`, `frontend/src/api/state.ts`, `frontend/src/i18n/index.ts`

**Interfaces:**
- Consumes: mock-up `design/mockups/PhoneJoin.dc.html`; CONTRACT-PHASE2 §7; Task 7's `enablePush`.
- Produces: the routes `/join`, `/play`, `/b/*`, `/t/*`; `connect({ as: 'player' })`; `pending.ts`: `storePending(path: string, now: number): void`, `takePending(now: number): string | null` (the token, once, and only within 60 s); `colors.ts`: `COLORS: Record<Color, { body: string; shadow: string }>`; `validName(raw: string): string | null` (the trimmed name, or null); `useWakeLock()`.

- [x] **Step 1: Write the failing tests** (`pending.test.ts`): a path `/b/abcdefghijklmnop` is stored and taken once (the second `takePending` is null); it is null after 60 s (Review Focus 2); malformed paths store nothing; `COLORS` has exactly the 15 keys of the wire `Color` type; the name rule (trimmed, 1–10 characters) as a pure `validName`.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement** the join form with the colour picker and its "already playing?" link (enter the 6-letter code → `POST /api/player/relink`), the lobby with badge linking and the push card, the menu (the player's own short code, leave), and the routing.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: phone join, lobby and routing`.

### Task 9: Scanner, scan results and the killed screen

**Files:**
- Create: `frontend/src/play/{Scanner.tsx,scan.ts,scan.test.ts,ScanResult.tsx,Killed.tsx}`
- Modify: `frontend/package.json` (`jsqr`, `qrcode-generator`), `frontend/src/play/PlayApp.tsx`

**Interfaces:**
- Consumes: mock-up `PhoneScan.dc.html`; Task 8.
- Produces: `tokenFromQr(text: string): { kind: 'b' | 't'; token: string } | null`; `decodeFrame(rgba: Uint8ClampedArray, width: number, height: number): string | null` (jsqr); `shouldSend(token: string, nowMs: number): boolean` (false for the same token within 3 s); `<Scanner onToken onClose />`; `<ScanResult event />` for every `ScanOutcome`; `<Killed />` shown while `me.death` exists and `seen` is false, with a button that sends `ack_death`. On the `killed` event the phone plays the `kill` sound and calls `navigator.vibrate?.([300, 100, 300])`.

- [x] **Step 1: Write the failing tests** (`scan.test.ts`): `tokenFromQr` accepts `https://any.example/b/abcdefghijklmnop` and `/t/…`; rejects other paths, plain text, a 15-character token and a token with `1` in it; `decodeFrame` returns the text of a QR that the test draws with `qrcode-generator` into an RGBA buffer; the same token within 3 s is ignored by `shouldSend(token, now)`.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement.** Without a secure context, a camera or permission, the SCAN button shows the camera-app hint.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: in-app QR scanner, scan results and the killed screen`.

### Task 10: Play screens

**Files:**
- Create: `frontend/src/play/{Reveal.tsx,Crew.tsx,Saboteur.tsx,Ghost.tsx,Countdown.tsx,screen.ts,screen.test.ts}`

**Interfaces:**
- Consumes: mock-ups `PhoneReveal`, `PhoneCrew`, `PhoneSaboteur`, `PhoneGhost`, `PhoneComms`, and the kill-cooldown state in `PhoneScan`; Tasks 8–9.
- Produces: `screenFor(view: PlayerView): 'lobby' | 'reveal' | 'killed' | 'ghost' | 'crew' | 'saboteur' | 'meeting' | 'ended'` (pure); `remaining(nowMs: number, atMs: number): string` (`"0:23"`, never negative).

- [x] **Step 1: Write the failing tests** (`screen.test.ts`): `screenFor` for a fixture of every phase, for a dead player with `seen: false` (`killed`) and `seen: true` (`ghost`), and for a dead player during a meeting (`meeting`) (Review Focus 1); `remaining(1000, 24_000) === "0:23"` and `remaining(5000, 1000) === "0:00"`.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement** the screens, including the comms-sabotage variants for crew member, saboteur and ghost and the saboteur's SABOTAGE button with its cooldown.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: reveal, crew member, saboteur and ghost screens`.

### Task 11: Meeting screens

**Files:**
- Create: `frontend/src/play/{Meeting.tsx,Vote.tsx,Results.tsx,VotedOut.tsx,Ended.tsx,meetingRules.ts,meetingRules.test.ts}`

**Interfaces:**
- Consumes: mock-ups `PhoneVote`, `PhoneMeeting`; Task 10.
- Produces: `voteOutKey(result: VoteOut): { key: string; params: Record<string, string | number> }` (the i18n key and its parameters), shared with Task 12's screen overlay.

- [x] **Step 1: Write the failing tests** (`meetingRules.test.ts`): `voteOutKey` for a voted-out saboteur with 1 left, a voted-out crew member with 2 left, a skip, a tie, and `reveal_role` off; the vote button is disabled when `can_vote` is false or `my_vote` is set.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement** the called/gather/discussion screen with its countdown, voting (cards, SKIP, confirm; votes are final), results, vote-out, and the ended screen with victory or defeat and every role.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: meeting, voting, vote-out and end screens`.

### Task 12: Screens and stations

**Files:**
- Create: `frontend/src/components/Qr.tsx`, `frontend/src/screens/{Overlay.tsx,SpectatorLobby.tsx,screens.css}`, `frontend/src/views/{CommsStation.tsx,EmergencyStation.tsx,aim.ts,aim.test.ts}`, `frontend/src/i18n/{en,hu}/{game,station}.json`
- Modify: `frontend/src/views/{Security.tsx,Spectator.tsx}`, `frontend/src/App.tsx`, `frontend/src/sound/index.ts`

**Interfaces:**
- Consumes: mock-ups `Splash`, `Spectator`, `Comms`, `Emergency`; Task 11's `voteOutKey`.
- Produces: `qrPath(value: string): { path: string; size: number }` and `<Qr value size />`; `aim.ts`: `target(seed: number): number` (degrees −70 to 70, the satellite's place on the arc), `aligned(angle: number, target: number): boolean` (within 6°); the sounds `reveal`, `alarm`, `alert`, `fixed`, `vote`, `vote_out`, `victory`, `defeat`, `kill`, `scan`, played on the `sound` event.

- [x] **Step 1: Write the failing tests** (`aim.test.ts`): `target` is deterministic and in range; `aligned(8, 2)` is true and `aligned(10, 2)` is false; `qrPath('x')` is deterministic, non-empty, and its `size` is the QR's module count.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement** the overlays on Security and Spectator, the spectator lobby with the join QR and player list, the Comms station (hold the aligned dish for 1 s → `comms_fixed`), and the Emergency station with every state of `EmergencyBody`.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: screen overlays, spectator lobby and the two stations`.

### Task 13: GM console: live game, setup and print sheets

**Files:**
- Create: `frontend/src/views/gm/{LivePanel.tsx,PlayersPanel.tsx,GameSettingsPanel.tsx}`, `frontend/src/views/gm/print/{BadgeSheet.tsx,RulesSheet.tsx,print.css}`, `frontend/src/i18n/{en,hu}/print.json`
- Modify: `frontend/src/views/gm/{Console.tsx,logic.ts,logic.test.ts}`, `frontend/src/i18n/{en,hu}/gm.json`

**Interfaces:**
- Consumes: mock-ups `GM`, `GMLive`, `Print`, `Badge`; `Qr` from Task 12.
- Produces: `settingsPatch(current: GameSettings, form: GameSettings): GameSettingsPatch` (only the changed fields); `logLine(entry): { key: string; params: Record<string, string> }`.

- [x] **Step 1: Write the failing tests** (in `logic.test.ts`): `settingsPatch` returns only changed fields and an empty object for no change; out-of-range form values are clamped to the ranges of CONTRACT-PHASE2 §1; the START button's disabled reason is the first of `start_problems`; `logLine` for `game.log.kill` and `game.log.voted_out`.
- [x] **Step 2: Run** `npm test` — expected: FAIL.
- [x] **Step 3: Implement** the LIVE GAME tab (every GM action of CONTRACT-PHASE2 §4, with a confirm step on `end_game`, `kick_player` and `new_lobby`), the PLAYERS & BADGES and GAME SETTINGS sections, and the print pages `/gm/print/badges` (15 badges per the `Badge` mock-up) and `/gm/print/rules`.
- [x] **Step 4: Run** the front-end done-check — expected: clean.
- [x] **Step 5: Commit** `feat: GM live console, game setup and print sheets`.

### Task 14: End-to-end round, visual check and deploy

**Files:**
- Create: `e2e/{playwright.config.ts,round.spec.ts}`, `docs/TESTING-PHASE2.md`
- Modify: `frontend/package.json` (`@playwright/test`, script `e2e`), whatever the checks show to be wrong

- [x] **Step 1: Write** `round.spec.ts` (one worker): start the server and the built front end; a GM context, a spectator context and five phone contexts (390×844). Join five players through the QR's URL, link badges by opening `/b/<token>`, start, read the roles from the GM console, set both kill delays to 0, kill by opening a badge link as the saboteur, report, vote the saboteur out, and assert VICTORY on a crew member's phone and DEFEAT on the saboteur's. One extra test launches Chromium with `--use-fake-device-for-media-stream --use-file-for-fake-video-capture=<file>` (a file made at run time, see the rulings) and asserts that the in-app scanner links that badge.
- [x] **Step 2: Run** `npm run e2e` — expected: PASS after fixing what it finds.
- [x] **Step 3: Compare** every phone screen at 390×844 and 360×740, both stations, the overlays and the GM Live tab with their mock-ups; fix differences. Run Lighthouse on `/join` and `/play`; fix accessibility findings.
- [x] **Step 4: Write** `docs/TESTING-PHASE2.md`: the owner's checklist for a real iPhone and a real Android phone (join from the TV's QR; link a badge; scan from about 1 m; get killed with the phone locked, with and without push; vote; a second tab opened from the camera app).
- [x] **Step 5: Run** the full done-check, then `python scripts/deploy.py` (the controller runs it); check that `/join` loads and `/gm` is 404 on the public listener: through `{AUI_PUBLIC_URL}` if the tunnel exists, otherwise on the server itself.
- [x] **Step 6: Commit** `test: end-to-end round and Phase 2 visual fixes`.

### Task 15: Phase review

- [x] **Step 1:** One whole-phase review against `docs/CONTRACT-PHASE2.md`: the secrecy rule, the public surface and its limits, timer and restart behaviour, match with the mock-ups, code quality.
- [x] **Step 2:** One round of fixes; the rest goes to `followups.md`.
- [x] **Step 3:** Update `currentstate.md` and `progress.md`. Scan the branch for private strings, then push `dev`.

**Owner's test (does not block Phase 3):** `docs/TESTING-PHASE2.md`.

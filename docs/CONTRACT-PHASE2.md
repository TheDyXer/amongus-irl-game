# Sus House — Phase 2 contract (game core)

Extends `docs/CONTRACT.md` (v3). Everything there still holds: one process, the two listeners,
the `/ws` protocol (full view per client, coalescing, state before events, close codes), the
limits, the style rules. This document adds the player principal, the game engine, the new
views, actions and events, and web push. Phase 3 (`docs/CONTRACT-PHASE3.md`) adds tasks on top.
The rules come from `plan.md` and `docs/DECISIONS.md`; where they disagree, DECISIONS wins.

---------------------------------------------------------------------------------------------
## 1. Game rules

### Players, badges, lobby

- 4–15 players, one game at a time, a dedicated game master who does not play.
- A player has a name (1–10 characters after trimming, unique ignoring case; only letters, digits,
  space, `-`, `_`, `.` and `'`, with at least one letter or digit) and one of the palette's 15
  colours (unique; values in `docs/DECISIONS.md`): `red orange yellow lime green teal sky blue
  purple pink brown olive white grey black`.
- **Join code:** 4 letters from the pairing alphabet, new for every lobby (and on
  `rotate_join_code`). The TV shows a QR of `{AUI_PUBLIC_URL}/join?c={code}`. Joining needs the
  code, needs the lobby phase, and needs no approval. A player's cookie resumes at any time.
- **Badges:** 15 badges numbered 1–15, created once, each with a random 16-character token
  (alphabet `abcdefghijklmnopqrstuvwxyz234567`). A badge's QR is `{AUI_PUBLIC_URL}/b/{token}`.
  In the lobby a player links a badge by scanning it; scanning another unlinked badge moves the
  player to it. The GM can link or unlink any badge (`link_badge`).
- **Start** (`start_game`, GM only) needs 4–15 players, a badge on every player, and fewer
  saboteurs than crew members. Saboteur count: setting `saboteurs` 1–3, or 0 = automatic: 1 for
  4–6 players, 2 for 7–9, 3 for 10 or more. Roles are dealt at random.

### Phases

`lobby → reveal → playing ⇄ meeting → ended → lobby`

- `reveal` lasts 8 s: "HUSH!" on every screen and phone, then the role on the phone.
  Saboteurs see their teammates; everyone sees the saboteur count.
- When `playing` starts (after the reveal and after every meeting): every living saboteur's
  kill cooldown, the emergency cooldown and the sabotage cooldown restart at their full length.
- `ended` shows the winner and every role. `new_lobby` (GM, allowed in any phase) returns to the
  lobby and keeps players, colours and badges; roles, deaths and votes are cleared and the join
  code changes.

### Scanning a badge

One player action, `scan {token}`. The server answers the scanner with a `scan_result` event.
The first rule that matches decides; nothing else changes state:

| # | Condition | Result |
|---|---|---|
| 1 | Lobby, badge unlinked or linked to the scanner | link it to the scanner → `linked {number}` |
| 2 | Lobby, badge linked to someone else | `badge_taken` |
| 3 | Not `playing`, or the scanner is dead | `nothing` |
| 4 | Target dead with an unreported body | report → meeting (reason `body`) → `report {player}` |
| 5 | Scanner is not a saboteur, or the target is the scanner, has no player, or is dead | `nothing` |
| 6 | Target is a saboteur | `teammate {player}` |
| 7 | Target already has a kill pending | `nothing` |
| 8 | Kill cooldown not over | `kill_cooldown {ready_at}` |
| 9 | Otherwise | start the kill → `kill {player}` |

A crew member therefore learns nothing from any scan of a living player.

### Kills are delayed

- Starting a kill (rule 9) sets the victim's hidden `dying_at = now + d`, with `d` drawn
  uniformly from `[kill_delay_min_s, kill_delay_max_s]` (defaults 10 and 20), and restarts the
  killer's cooldown at once. Until `dying_at` the victim is alive in every respect and no view
  except the GM's shows anything.
- At `dying_at` the kill **lands**: the victim dies (`cause: killed`), leaves an unreported
  body, receives the `killed` event and a push, and the win check runs.
- When a meeting starts, every pending kill lands at once **without a body**, then every
  unreported body is cleared, then the win check runs. If the game is won, it ends instead of
  the meeting.
- A killed player sees "YOU WERE KILLED" until they send `ack_death`; after that, the ghost screen.
  A `voted_out` or `kicked` death is created already seen (`seen: true`).
- `undo_kill {player_id}` (GM) cancels a pending kill, or revives a killed player and removes
  the body.

### Meetings

- Started by a body report (rule 4), by the emergency station (`call_meeting {player_id}`) or by
  the GM (`gm_call_meeting`). The emergency station needs: phase `playing`, no comms sabotage,
  the emergency cooldown over, the caller alive with meetings left (each player has
  `emergency_meetings`, default 1).
- Stages, each ending at `ends_at`:
  1. `gather`, `max(gather_s, 4)` seconds (default 45): "go to the meeting spot". Its first 4 s
     show the MEETING CALLED! or BODY FOUND! splash.
  2. `discussion`, `discussion_s` (default 90); skipped when 0.
  3. `voting`, `voting_s` (default 60); ends early once every living player has voted.
  4. `results`, 6 s: who voted for whom (only counts when `anonymous_votes`).
  5. `vote_out`, 7 s: the outcome; then the win check, then `playing` or `ended`.
- `meeting_advance` (GM) ends the current stage now.
- Voting: each living player votes once for a living player or for skip; votes are final. The
  player with the most votes is voted out (`cause: voted_out`, no body). A tie for first place, or
  skip having at least as many votes as the leader, votes nobody out. With `reveal_role` the
  vote-out shows the role and how many saboteurs remain.
- During a meeting nobody can scan, kill, sabotage or do tasks.

### Comms sabotage

- `sabotage_comms` by any saboteur, alive or dead: needs phase `playing`, no sabotage active,
  the sabotage cooldown (`sabotage_cooldown_s`, default 60) over. `gm_sabotage_comms` needs only
  the phase and no sabotage active (the GM is not bound by the cooldown, as with meetings).
- While sabotaged: monitors show `comms_down`; the Security "watching" light is off and frames
  stop; phones hide task lists and room names; no new task can start (Phase 3); the emergency
  station is locked. Reports still work. The sabotage stays through a meeting.
- Fixed by `comms_fixed` from a comms station (its aim-the-dish mini-game is client-side) or by
  `clear_comms` (GM), in the phases `playing` and `meeting`; with nothing to fix,
  `err.no_sabotage`. The cooldown restarts when it is fixed. The end of a game ends the sabotage.

### Winning

Checked after every landed kill, vote-out (at the end of the `vote_out` stage) and kick, while
not in the lobby:

- no living saboteur → crew wins (`reason: votes`);
- living saboteurs ≥ living crew members → saboteurs win (`reason: kills`);
- Phase 3 adds: every crew task done → crew wins (`reason: tasks`).

`end_game {winner}` (GM) ends a running game with `reason: gm` (`err.not_playing` in the lobby and
once the game has ended).

### Other rules

- `kick_player` in the lobby removes the player. In a game the player dies (`cause: kicked`, no
  body), their session ends, and the win check runs.
  A kicked player's cause is always `kicked`, and `new_lobby` removes them: their badge and colour
  are free again.
- Ghosts cannot scan badges, vote or call meetings. Crew ghosts keep doing tasks (Phase 3);
  saboteur ghosts can sabotage.
- No joins outside the lobby. A refresh, a locked phone or a new tab resumes from the view.

### Settings (`GameSettings`, all changeable by the GM in the lobby)

| Field | Default | Range |
|---|---|---|
| `saboteurs` | 0 (automatic) | 0–3 |
| `kill_cooldown_s` | 60 | 10–120 |
| `kill_delay_min_s` / `kill_delay_max_s` | 10 / 20 | 0–60 / min–90 |
| `emergency_meetings` | 1 | 0–3 |
| `emergency_cooldown_s` | 30 | 0–120 |
| `gather_s` | 45 | 0–120 |
| `discussion_s` | 90 | 0–300 |
| `voting_s` | 60 | 15–300 |
| `reveal_role` | true | |
| `anonymous_votes` | false | |
| `sabotage_cooldown_s` | 60 | 10–180 |
| `tasks_per_player` (Phase 3) | 4 | 0–8 |

---------------------------------------------------------------------------------------------
## 2. Player principal and the public surface

- Cookie `aui_player`: HttpOnly, SameSite=Lax, Path=/, Max-Age 12 h, plus `Secure` when it is
  set through the public listener. Token and hash as in CONTRACT §2. Table `players` maps
  `token_hash` → player id and holds the player's `short_code` (6 letters of the pairing
  alphabet).
- `/ws?as=player` needs a valid player cookie; without one the upgrade is refused with 401 (the
  page calls `GET /api/player/me` first). One `/ws` per player; a newer one closes the older
  with 4409.
- **Public listener allow-list** (everything else 404): SPA files (`/assets/*`, `/static.png`,
  `/sw.js`, fonts) and `index.html` for `/join`, `/play`, `/b/*`, `/t/*`; `/` redirects to
  `/play`; `GET /api/health`, `GET /api/public`; the four `/api/player/*` and `/api/push/*`
  endpoints and `POST /api/join` below; `GET /ws?as=player`. The LAN listener serves the same
  player surface too (for development, and as a fallback without the in-app scanner).

| Method & path | Auth | Purpose |
|---|---|---|
| `POST /api/join` `JoinBody {code, name, color}` | none | creates the player, sets the cookie, answers 204 (a request whose cookie already belongs to a player in the game answers 204 and changes nothing); 403 `err.bad_join_code`, 409 `err.name_taken` / `err.color_taken` / `err.lobby_full` / `err.game_running`, 422 `err.name_invalid` |
| `GET /api/player/me` | none | `PlayerMe {joined: bool}` for the cookie |
| `POST /api/player/relink` `RelinkBody {short_code}` | none | moves that player's session to this browser (new cookie, old token dead, old socket closed with 4401), answers 204; 403 `err.bad_short_code` |
| `GET /api/push/key` | player | `PushKey {key}`: the VAPID public key, base64url |
| `POST /api/push/subscribe` `PushSub {endpoint, p256dh, auth}` | player | stores or replaces the player's subscription; 422 `err.bad_push_endpoint` |

- **Limits on the public listener.** Every guest on the home Wi-Fi reaches the tunnel from the
  same public IP, so per-IP caps must not lock a party out: no per-IP socket cap for player
  sockets (one live socket per player; at most 8 per player counting those still closing); total sockets 128; `POST /api/join` 30/min per IP
  and 60/min overall; `relink` 10/min per IP and 20/min overall (a short code has 64 million values and
  nothing else guards it, so tries must be bounded whatever address they come from); `scan` 2/s per player; `push/subscribe` 5/min per
  player. Over the limit → 429 / `err.rate_limited`.
- A push endpoint must be `https` and its host must be `fcm.googleapis.com`, `web.push.apple.com`,
  or end in `.push.services.mozilla.com` or `.notify.windows.com`. No field of `PushSub` may be
  empty; `endpoint` has at most 2048 characters, `p256dh` 128 and `auth` 64. Otherwise
  `err.bad_push_endpoint`.

---------------------------------------------------------------------------------------------
## 3. Views

Shared shapes: `PublicPlayer {id, name, color}`, `Role = crew | saboteur`,
`Winner = crew | saboteurs`, `GamePhaseName = lobby | reveal | playing | meeting | ended`,
`MeetingStage = gather | discussion | voting | results | vote_out`,
`MeetingReason = button | body | gm`.

### `PlayerView` (`kind: "player"`)

`{lang, volume, me: Me, phase: PlayerPhase}`

- `Me {id, name, color, badge: number|null, short_code, role: Role|null (null in the lobby),
  alive, death: {cause: killed|voted_out|kicked, seen: bool} | null, meetings_left, push: bool}`
- `PlayerPhase`, tagged `phase`:
  - `lobby {players: [{player, has_badge}], free_colors: Color[], min_players: 4, max_players: 15}`
  - `reveal {ends_at, teammates: PublicPlayer[] (saboteurs only, else empty), saboteur_count}`
  - `playing {comms_down, saboteur: {kill_ready_at: ms|null (null when dead), sabotage_ready_at,
    teammates} | null, tasks: null, task_bar: null}` (Phase 3 fills the last two)
  - `meeting {stage, ends_at, reason, caller: PublicPlayer|null, body: PublicPlayer|null,
    players: [{player, alive, voted, vote_count, voters: PublicPlayer[]}], skip_count,
    skip_voters, my_vote: {target: id|null} | null, can_vote, result: VoteOut | null}`.
    `vote_count`, `voters`, `skip_*` are zero/empty before `results`; voters stay empty when
    `anonymous_votes`. `result` is set in `vote_out`:
    `VoteOut {voted_out: PublicPlayer|null, role: Role|null, saboteurs_left: number|null, tie}`.
  - `ended {winner, reason: votes|kills|tasks|gm, won, roles: [{player, role}]}`
- **Secrecy rule (tested):** before `ended`, no `PlayerView` contains another player's role,
  `dying_at`, or who killed whom. Two exceptions: a saboteur's `teammates`, and `result.role` of the
  voted-out player in the `vote_out` stage when `reveal_role` is on (with it off, `role` and
  `saboteurs_left` are null).

### Screens

`SecurityBody` and `SpectatorBody` gain `game: ScreenGame {phase, overlay: Overlay|null}`.
`Overlay`, tagged `kind`:

- `lobby {join_url, join_code, players: PublicPlayer[], max_players}` (spectator only)
- `shh {until}` (reveal)
- `meeting_called {reason, caller, body, until}` (the first 4 s of `gather`)
- `vote_out {result: VoteOut, until}`
- `ended {winner, roles}`

`Monitor.mode` is `meeting` with `ends_at` = the current stage's end during a meeting, and
`comms_down` during a sabotage outside a meeting. `watching` is false in both. In `comms_down`
the tiles are still sent (the wall keeps its layout); no frames are sent.

- `CommsBody {view: "comms", sabotaged, seed}`: the station shows the dish and the satellite while `sabotaged`.
- `EmergencyBody {view: "emergency", state: idle | ready | cooldown | locked | meeting,
  cooldown_until: ms|null, callers: [{player, can_call}]}`; `idle` outside a game, `locked`
  during comms sabotage. `callers` = every player whose death is not public yet: the living, and
  the killed whose body has not been reported (the list must not tell who is dead before the
  body is found). A call in a dead player's name is still refused with `err.not_alive`.
  The first that applies: `idle` (lobby, reveal, ended), `meeting`, `locked`, `cooldown`, `ready`.
  The server sends a new view at the moment the cooldown ends.

### `GmView.game: GmGame`

`{phase, join_code, join_url, settings: GameSettings, start_problems: Code[], players:
GmPlayer[], badges: [{number, url, player_id|null}], meeting: {stage, ends_at, reason, caller,
body, votes: [{voter, target|null}]} | null, comms: {sabotaged, ready_at},
emergency_ready_at, winner: Winner|null, log: [{at, code, params}] }`

- `GmPlayer {player, badge, short_code, role|null, alive, cause|null, body: bool, dying_at:
  ms|null, connected, kill_ready_at: ms|null, meetings_left, push}`
- `start_problems`: the `err.*` codes that would stop `start_game` right now
  (`err.too_few_players`, `err.badge_missing`, `err.too_many_saboteurs`).
- `log`: the last 100 entries, oldest first, codes `game.log.{joined, left, started, kill,
  death, report, meeting, vote, voted_out, sabotage, fixed, kicked, undo, ended}`.

---------------------------------------------------------------------------------------------
## 4. Actions and events

| Sender | Actions (`type`) |
|---|---|
| player | `set_profile {name, color}` (lobby), `leave {}` (lobby), `scan {token}`, `vote {target: id|null}`, `sabotage_comms {}`, `ack_death {}` |
| comms station | `comms_fixed {}` |
| emergency station | `call_meeting {player_id}` |
| GM | `start_game {}`, `end_game {winner}`, `new_lobby {}`, `rotate_join_code {}`, `gm_call_meeting {}`, `meeting_advance {}`, `gm_sabotage_comms {}`, `clear_comms {}`, `undo_kill {player_id}`, `kick_player {player_id}`, `link_badge {player_id, badge: number|null}`, `set_game_settings {…every field optional}` |

Events (`type`), all losable:

- `scan_result {outcome, player: PublicPlayer|null, number: number|null, ready_at: ms|null}` to
  the scanner; `outcome` ∈ `linked, badge_taken, nothing, report, teammate, kill_cooldown, kill`
  (Phase 3 adds task outcomes).
- `killed {}` to the victim when the kill lands (the phone vibrates and plays the sting).
- `sound {name}`: `reveal` (all), `alarm` (all, meeting start), `alert` (all, comms sabotage),
  `fixed` (all), `vote` (the voter), `vote_out` (all), `victory` / `defeat` (per player; screens
  get `victory`).

New error codes: `err.bad_join_code`, `err.name_taken`, `err.name_invalid`, `err.color_taken`,
`err.lobby_full`, `err.game_running`, `err.not_in_lobby`, `err.too_few_players`,
`err.badge_missing`, `err.too_many_saboteurs`, `err.unknown_player`, `err.unknown_badge`,
`err.not_playing`, `err.not_alive`, `err.not_saboteur`, `err.sabotage_cooldown`,
`err.sabotage_active`, `err.no_sabotage`, `err.no_meetings_left`, `err.emergency_cooldown`,
`err.comms_down`, `err.not_voting`, `err.already_voted`, `err.bad_target`,
`err.bad_short_code`, `err.bad_push_endpoint`.

---------------------------------------------------------------------------------------------
## 5. Web push (Android)

- Crate `web-push-native` 0.6 (pure Rust: no OpenSSL) builds the encrypted request with its VAPID
  header; the server sends it with its existing `reqwest` client, which gains a rustls feature.
  The runtime image gains the `ca-certificates` package, so the push services' certificates can
  be checked. The key pair is created at the first start that has a subject and kept in storage
  (`get_json("vapid")`); the subject comes from `AUI_VAPID_SUBJECT` (`mailto:` or `https://`). With
  an empty subject push is off: both push routes answer 404 to a player, and no key is made. A
  server that cannot set up its way to the push services still starts, with push off.
- Sent when a kill lands (to the victim) and when a meeting starts (to every player). Payload
  `{"t": "killed" | "meeting", "lang": "en" | "hu"}`, TTL 30 s, urgency high. A 404 or 410
  answer deletes the subscription. Sending never blocks or fails a game action: each message has
  10 s in all, at most 32 are on their way at once (a full lobby's meeting plus the kills that
  land with it), and more are dropped with one log line. No log line holds an endpoint or a key.
- `frontend/public/sw.js` shows the notification (title and body from a small en/hu table
  inside the worker, `tag: "aui"`, `renotify`) and focuses or opens `/play` on click.
- The page registers the worker and asks for permission only from the lobby card's ALLOW
  button, only when `isSecureContext` and `PushManager` exist. iPhones in a browser tab have no
  `PushManager`; the card is not shown there.

---------------------------------------------------------------------------------------------
## 6. Internal interfaces (server)

```rust
// server/src/game/ (state.rs, lobby.rs, play.rs, meeting.rs, view.rs) — pure: no I/O, no clock, no globals
pub type PlayerId = String;                    // 8 hex characters
pub enum Actor { Player(PlayerId), Station, Gm }
pub enum Cmd {
    Join { id: PlayerId, short_code: String, name: String, color: Color, code: String },
    SetProfile { id: PlayerId, name: String, color: Color }, Leave { id: PlayerId },
    Scan { id: PlayerId, token: String }, Vote { id: PlayerId, target: Option<PlayerId> }, AckDeath { id: PlayerId },
    Sabotage { by: Actor }, CommsFixed { by: Actor }, CallMeeting { caller: Option<PlayerId> },   // None = GM
    Start, End { winner: Winner }, NewLobby, RotateJoinCode, MeetingAdvance,
    UndoKill { id: PlayerId }, Kick { id: PlayerId }, LinkBadge { id: PlayerId, badge: Option<u8> },
    SetSettings(GameSettingsPatch), SetPush { id: PlayerId, on: bool }, Tick,
}
pub enum To { Player(PlayerId), Players, Screens, All }
pub enum PushKind { Killed, Meeting }
pub enum Effect { Event { to: To, event: Event }, Push { player: PlayerId, kind: PushKind }, Gone { player: PlayerId } }
#[derive(Serialize, Deserialize)] pub struct Game { /* players, badges, settings, phase, timers, log */ }
impl Game {
    pub fn new(rng: &mut impl Rng) -> Game                       // 15 badges, default settings, a join code, lobby
    pub fn apply(&mut self, cmd: Cmd, now_ms: u64, rng: &mut impl Rng) -> ActionResult<Vec<Effect>>   // the only mutator
    pub fn next_deadline(&self) -> Option<u64>                   // earliest dying_at / stage end / reveal end / splash end / emergency cooldown end
    pub fn player_view(&self, id: &str) -> Option<(Me, PlayerPhase)>
    pub fn gm_game(&self, public_url: &str, connected: &dyn Fn(&str) -> bool) -> GmGame
    pub fn screen_game(&self, view: ViewName, public_url: &str) -> ScreenGame
    pub fn monitor_override(&self) -> Option<(MonitorMode, Option<u64>)>
    pub fn comms_body(&self) -> CommsBody; pub fn emergency_body(&self) -> EmergencyBody
    pub fn blocks_watching(&self) -> bool
}
// `Tick` fires everything due at `now_ms`. `Gone` tells the service to delete that player's session and push rows.

// server/src/game/service.rs
impl GameService {
    pub fn load(storage: Arc<Storage>, wall: Wall) -> GameService        // get_json("game") or Game::new
    pub fn apply(&self, ctx: &App, cmd: Cmd) -> ActionResult<()>         // lock → Tick, then cmd → set_json("game") if changed → unlock → wake the timer → Gone, then fresh views, then events
    pub fn read<T>(&self, f: impl FnOnce(&Game) -> T) -> T
    pub fn spawn_timer(ctx: Ctx)                                         // sleeps until next_deadline (or a wake), then applies Tick
}
// server/src/players.rs
impl Players {
    pub fn join(&self, ctx: &App, body: &JoinBody, address: IpAddr) -> ActionResult<String /*token*/>
    pub fn relink(&self, ctx: &App, short_code: &str, address: IpAddr) -> ActionResult<String>
    pub fn player_for_token(&self, token: Option<&str>) -> Option<PlayerId>
    pub fn forget(&self, id: &str)
}
// server/src/push.rs
impl Push {
    pub fn new(storage: Arc<Storage>, subject: String, sender: Arc<dyn PushSender>) -> Push
    pub fn public_key(&self) -> Option<String>                           // None: push is off
    pub fn subscribe(&self, player: &str, sub: &PushSub) -> ActionResult<()>; pub fn forget(&self, player: &str)
    pub fn send(&self, player: &str, kind: PushKind, lang: Lang)         // spawns; never blocks the caller
}
pub fn endpoint_allowed(endpoint: &str) -> bool                           // §2, pure
```

`App` gains `game: GameService`, `players: Players`, `push: Push`. `hub::Role` gains `Player`,
`hub::Want` gains `Player`, `hub::Target` gains `Player(PlayerId)`, `Players`, `Screens`;
`ConnInfo` gains `player_id: Option<String>`. `views::render` builds `PlayerView` and adds
`game` to screen and GM views. Storage migrations append the tables `players (id, token_hash,
short_code)` and `push_subs (player_id, endpoint, p256dh, auth)`.

---------------------------------------------------------------------------------------------
## 7. Front end

| Path | Behaviour |
|---|---|
| `/join` | name + colour form; needs `?c=` (or asks for the 4-letter code); `POST /api/join`, then `/play` |
| `/play` | `GET /api/player/me` → not joined: `/join`; else connect `?as=player` and render by `view.phase` |
| `/b/{token}`, `/t/{token}` | store the token as a pending scan, go to `/play` (or `/join`), and send `scan` once the first state has arrived |

- **Scanner** (`play/Scanner.tsx`): `getUserMedia` with the rear camera, a frame copied to a
  canvas at most 10 times a second, decoded with `jsqr`. `tokenFromQr(text)` (pure, tested)
  accepts a URL whose path is `/b/<token>` or `/t/<token>`, any host. The first token found
  sends `scan` and closes the scanner; the same token is ignored for 3 s. Without a secure
  context, a camera or permission, the SCAN button shows "use your phone's camera app".
- **Keep awake:** `navigator.wakeLock.request("screen")` while `/play` is visible, re-requested
  on `visibilitychange`; failure is ignored.
- **QR drawing:** `components/Qr.tsx` (package `qrcode-generator`, rendered as one SVG path)
  for the TV lobby, the badge sheet and the task sheet.
- **GM console:** the LIVE GAME tab (players with role, state, badge, connection; meeting and
  votes; comms; every GM action above; the log), a PLAYERS & BADGES section and a GAME SETTINGS
  section in Setup, and PRINT SHEETS (`/gm/print/badges`, `/gm/print/rules`; A4, `@media print`).
- **Stations:** the Comms station (turn the dish until its beam hits the satellite, hold 1 s →
  `comms_fixed`) and the Emergency station (button → "who is calling?" → `call_meeting`).
- **Screens:** the overlays of §3 on Security and Spectator; the spectator's lobby with the join QR.
- New i18n namespaces: `play`, `game`, `station`, `print`. New sounds: `reveal`, `alarm`, `alert`,
  `fixed`, `vote`, `vote_out`, `victory`, `defeat`, `kill`, `scan`.
- **Look.** Approved mock-ups: `PhoneCrew`, `PhoneSaboteur`, `PhoneGhost`, `PhoneVote`,
  `PhoneComms`, `Splash`, `Spectator`, `Comms`, `Emergency`, `Badge`, `GM`, and the sheets drawn
  and approved on 2026-12-22 (`docs/DECISIONS.md`): `PhoneJoin` (join, badge link, lobby, push
  card), `PhoneReveal` (HUSH!, role reveal), `PhoneScan` (scanner, every scan result, YOU WERE
  KILLED, no-camera fallback), `PhonePlay` (play screens with SCAN, kill cooldown, comms down),
  `PhoneMeeting` (called, gather, discussion, results, every voted-out outcome, victory and
  defeat), `GMLive` (Live tab, players and badges, game settings, task spots), `Print` (badge
  sheet, task sheet, rules sheet), `ScreenExtra` (TV voted-out outcomes, Emergency station
  cooling down), `Tasks` (Phase 3) and `Crew` (the shared robot drawing). A front-end task may
  only start when its mock-up file exists in `design/mockups/`.

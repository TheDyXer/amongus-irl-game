# Current state — Phases 1 and 2 built and running on the home network (updated 2026-12-22)

The project was paused on 2026-09-26 in the middle of Phase 1. On 2026-12-21 it was replanned in
full: the server moves from Python to **Rust**, player phones get **https through a tunnel**, and
all three phases have a binding spec and a task-by-task build plan. On 2026-12-22 the game got
**its own look and title, "Sus House"** (robot crew, Crew against Saboteur). Phase 1 (cameras,
pairing, console, deploy) and Phase 2 (the game itself) are built, each task reviewed, each phase
reviewed as a whole, and both run on the home server for the home network.

**What waits for the owner:**
- set the game master's PIN in the console (the one-time setup code is kept outside the repo; it
  changes at every start of the server until a PIN is set);
- the tunnel for the players' public address: it needs the owner's sign-in at the tunnel provider.
  Until then no phone can join from the https address, so no camera scan and no alert on a phone;
- the test with real phones, the TV and paper: [docs/TESTING-PHASE2.md](docs/TESTING-PHASE2.md)
  (and [docs/SETUP.md](docs/SETUP.md) for the camera phones);
- a yes before Phase 3 (the tasks), and the questions at the end of this file.

**Next for the build:** nothing until the owner is back. Then Phase 3, if they say yes: plan
`docs/superpowers/plans/2026-12-21-phase3-tasks.md`.

**Phase 2 as built (2026-12-22):** players join from the TV's code with a name (emoji allowed) and
one of 15 colours, link a printed badge by scanning it, get a role (Crew or Saboteur), and play:
a Saboteur's scan of a badge kills after a hidden delay, a scan of a dead player's badge reports the
body, the emergency station calls a button meeting, everybody votes on their phone, the comms
sabotage is fixed at its station, and the round ends by votes, by kills or by the game master. The
game master's console shows everything live and can call a meeting, skip a stage, kick, undo a
kill (also after a round that kills ended), move a player to another phone with a one-time code,
and print badges and house rules. Android phones can get an alert when they are killed or a
meeting starts. Rules decided during the build are in `docs/CONTRACT-PHASE2.md`; what was left as
it is, and why, is in `docs/superpowers/plans/followups.md`.

## Read in this order

1. [docs/DECISIONS.md](docs/DECISIONS.md): what changed on 2026-12-21 and 2026-12-22 and why. It
   overrides [plan.md](plan.md) and [README.md](README.md) where they disagree.
2. The specs: [docs/CONTRACT.md](docs/CONTRACT.md) (Phase 1, v3),
   [docs/CONTRACT-PHASE2.md](docs/CONTRACT-PHASE2.md) (game core),
   [docs/CONTRACT-PHASE3.md](docs/CONTRACT-PHASE3.md) (tasks).
3. The build plans, one per phase, in [docs/superpowers/plans/](docs/superpowers/plans/).
   Each task ticks its own checkboxes; the first unticked task is where to continue.
4. [progress.md](progress.md): the short checklist and the log.

## Git branches

The history was restarted on 2026-12-22 so that the public repository holds only the game's own
look. Locally, `main` and `dev` started again from one clean first commit ("Sus House: Phase 1
server, theme, specs and mock-ups"), and `dev` has moved on from there.

| Branch | Contents |
|---|---|
| `main` | The clean first commit. It moves only after the owner's real-device test of a phase. |
| `dev` | The clean first commit plus everything built after it, one commit per task. |

- **GitHub was overwritten on 2026-12-22** (the owner said yes): `main` and `dev` of the public
  repository hold one snapshot commit. The local branch `public` mirrors what is on GitHub.
  NEVER push a local branch directly: local `dev` has the detailed private history. To publish,
  make a snapshot: `new=$(git commit-tree "HEAD^{tree}" -p public -m "...")`, then
  `git update-ref refs/heads/public $new` and `git push origin public:refs/heads/dev` (to `main`
  only after the owner's real-device test of that phase). Push through the GitHub CLI's sign-in
  (`git -c credential.helper= -c credential.helper='!gh auth git-credential' push ...`); the
  default helper waits for a window. The old histories are in two private bundle files and in
  `refs/backup/*` (never pushed). Commit ids in older notes refer to that history.
- Before any push: scan every tracked file for private strings and for the old look (the lists
  are in the build ledger).

## What exists in the code

- **Server (Rust workspace, `server/` plus the fake DroidCam phone):** wire types with generated
  TypeScript types, configuration and SQLite storage, PIN login and screen pairing, the camera
  relay, the camera manager with torch and discovery, the HTTP endpoints on two listeners, the
  `/ws` hub with views and actions, the `/ws/cams` frame sender with the GM debug stream, and an
  end-to-end test over all of it. Phase 2 added the game engine in `server/src/game/` (pure rules:
  no clock and no I/O inside), player sessions, the game service with its timer, and web push.
  560 Rust tests pass; `cargo fmt` and `cargo clippy` are clean.
- **Rule for every builder prompt** (after a test process grew to 42 GB on 2026-12-22): a test
  run started from a script has a 120 s limit and is killed with its process tree; no unlimited
  loops over test runs; a test client that reads a stream "to the end" has a byte or time limit.
- **Addresses in the repo are examples** (`192.168.1.x`). The real network range, the public
  address and the server login live only in files that are never committed (the server's `.env`
  and a private access file).
- **Front end** (React 19, TypeScript 5.9, Vite 8), in the Sus House look: the theme and
  components with the robot, the camera monitor (Security station, Spectator wall, kiosk start),
  the pairing page, and the GM console with login and first-run setup. Phase 2 added the players'
  phone app (`frontend/src/play/`), the TV overlays, the emergency and comms stations, the live
  console and the print sheets. 244 tests pass; the type check and the build are clean. It was
  looked at twice in a real browser at phone, TV and console sizes, in English and Hungarian
  (accessibility audit 100 on the join page, the phone's game pages and the live console).
- **End-to-end round** (`e2e/`, Playwright, its own package file): a game master, a TV and five
  phones play whole rounds against the built server; it also covers undo after the end, moving to
  another phone, and the in-page scanner with a fake camera. How to run it is in the header of
  `e2e/round.spec.ts`. It runs on Chromium only; Safari's engine cannot join over plain http.
- **Mock-ups:** 22 sheets in `design/mockups/`, all in the Sus House look and approved: the
  eleven September screens redrawn, ten new sheets for Phases 2 and 3, and the shared robot
  drawing `Crew.dc.html`. Every screen of the three phases has its sheet.
- **Deploy:** `Dockerfile`, `compose.yaml`, `deploy/build.sh` and `scripts/deploy.py` (how to use
  them: [docs/SETUP.md](docs/SETUP.md), section 1). Every update saves a copy of the game's data on
  the server before the new version starts. Deployed on 2026-12-22 for the home network: the LAN
  listener answers, and the public listener answers on the server only, with the player pages and
  the player API; GM, pairing, camera and screen paths give 404 there. The one-time GM setup code
  is kept outside the repo for the owner; no PIN is set yet.
- **Not checked by anyone yet:** real DroidCam phones (discovery, torch), a real TV, any iPhone,
  a real push alert, vibration, the sounds by ear, printed badges scanned from paper, and the
  browser's "save password" prompt on the PIN fields.

## Things learned along the way (don't re-learn them)

- **DroidCam** allows only one video client per phone. A second viewer gets an HTTP 200 HTML page
  containing `droidcam_busy`. Video is at `/video/640x480`, MJPEG with boundary `--dcmjpeg`. The
  control API (`/v1/phone/name`, `/v1/phone/battery_info`, `/v1/camera/info`,
  `PUT /v1/camera/torch_toggle`) is officially Pro-only and answers HTTP 550 otherwise. mDNS:
  `_droidcamobs._tcp.local.`
- That's why the **server relays** every phone (one connection each, keyed by endpoint), and why
  screens get frames over the binary **WebSocket `/ws/cams`**: browsers allow only 6 HTTP/1.1
  connections per host, so four MJPEG `<img>` streams would starve every other request.
- `AUI_RELAY_MODE` defaults to `fake`, so a dev instance can never take a real phone away from
  the server. Compose sets `real`.
- The LAN pages are plain http, which is not a secure context: no camera, no Wake Lock, no
  AudioWorklet, no service worker. That is why phones use the https address, kiosks set "never
  sleep" in the OS, and sounds use oscillators and buffers. Animate only `transform`/`opacity`
  (weak TV GPUs).
- Every guest on the home Wi-Fi reaches the tunnel from the same public IP address, so per-IP
  limits on the player pages must leave room for a whole party.
- Luckiest Guy has no latin-ext glyphs, so Hungarian ő/ű need the Lilita One fallback.
- npm 11 holds back esbuild's install script (allowScripts). tsc, tsx and Vite still work.
- Mock-up rules to carry into the UI: ≥8 px padding on plates and pills, restrained letter
  spacing, no glow shadows. The bouncy easing of the meeting band is intentional.
- TV: use **TV Bro** (WebView engine, "Keep screen on"). Puffin TV renders in the cloud and can't
  reach the LAN.

## Open questions for the owner

- Party date: not set yet.
- The Hungarian strings are drafts; the owner should review them. Three places to decide: "on
  board" / "a fedélzeten" on the role reveal reads like a ship (change to "in the house"?); one
  word for comms ("kommunikáció" on the console, "kapcsolat" on the phone); a shorter "HALOTT ·
  NEM TALÁLTÁK MEG" in the console.
- Which camera phones have DroidCam Pro (needed for the torch "watching" light)?
- The Setup tab shows every player's rejoin code (as on the approved sheet). Hide them now that
  the game master can move a player with a one-time code? Give a player a new code after a move?
- Saves do not wait for the disk (a power cut can lose the last seconds; a crash loses nothing).
  Keep it?
- Built differently from the approved sheets: no "type the badge number" field on the phone, a
  44 px bar above the phone's screens, a plain dotted backdrop instead of drifting stars, and
  CALL MEETING in the console needs a second tap. OK?
- If a party is held before Phase 3: six texts still mention tasks (listed in the follow-ups).

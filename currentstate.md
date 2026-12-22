# Current state — Phase 1 built and running on the home network (updated 2026-12-22)

The project was paused on 2026-09-26 in the middle of Phase 1. On 2026-12-21 it was replanned in
full: the server moves from Python to **Rust**, player phones get **https through a tunnel**, and
all three phases now have a binding spec and a task-by-task build plan. On 2026-12-22 the game got
**its own look and title, "Sus House"** (robot crew, Crew against Saboteur). Phase 1 is built
(Tasks 1 to 13 of its plan, each reviewed), and it runs on the home server for the home network.

**What waits for the owner:**
- the tunnel for the players' public address (Task 14, Steps 4 and 5): it needs the owner's
  sign-in at the tunnel provider;
- the GitHub overwrite (see "Git branches");
- the test with real camera phones and the TV, following [docs/SETUP.md](docs/SETUP.md).

**Next for the build:** Phase 2 (game core), task by task with a review each: plan
`docs/superpowers/plans/2026-12-21-phase2-game-core.md` (read its "Rulings before the build"
first). Phase 1's whole-phase review and its fix round are done and deployed. Ask the owner
again before Phase 3.

**Phase 2 so far (2026-12-22):** Tasks 1 to 5 of 14 are built and reviewed: the wire types, and the
whole pure game engine in `server/src/game/` (lobby, badges, role dealing, badge scans, delayed
kills, the win check, meetings and voting, comms sabotage, the views for players, screens and the
game master, and randomized rule checks). Task 6 (player sessions, the game service, sockets and
the timer) is being built: it is the first task that calls the engine. Nothing of Phase 2 is
deployed. Rules decided during the build and written into `docs/CONTRACT-PHASE2.md`:

- player names are 1 to 10 letters, digits, spaces or `- _ . '` (no emoji);
- the vote-out shows the role when `reveal_role` is on;
- a kicked player is not in the next lobby, and a finished game cannot be ended again;
- a kick removes votes only while voting is open, and only a killed player waits on the death screen;
- the game master's sabotage skips the cooldown, comms can be fixed during a meeting, and the end
  of a game ends the sabotage;
- the emergency station lists everyone whose death is not public yet.

Accepted limits are in `docs/superpowers/plans/followups.md` (search for "Phase 2").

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

- **GitHub is not overwritten yet.** The owner chose "same repo, overwrite `main` and `dev`", but
  the force-push was refused by the session's permission check and waits for the owner. Until it
  is done, nothing can be pushed: local `dev` no longer shares history with the remote `dev`.
- The full old history is kept outside the repository in a backup bundle, and locally under
  `refs/backup/*` (never pushed). Commit ids in older notes refer to that history.
- Before any push: scan every tracked file for private strings and for the old look (the lists
  are in the build ledger).

## What exists in the code

- **Server (Rust workspace, `server/` plus the fake DroidCam phone):** wire types with generated
  TypeScript types, configuration and SQLite storage, PIN login and screen pairing, the camera
  relay, the camera manager with torch and discovery, the HTTP endpoints on two listeners, the
  `/ws` hub with views and actions, the `/ws/cams` frame sender with the GM debug stream, and an
  end-to-end test over all of it. 298 Rust tests pass; `cargo fmt` and `cargo clippy` are clean.
- **Rule for every builder prompt** (after a test process grew to 42 GB on 2026-12-22): a test
  run started from a script has a 120 s limit and is killed with its process tree; no unlimited
  loops over test runs; a test client that reads a stream "to the end" has a byte or time limit.
- **Addresses in the repo are examples** (`192.168.1.x`). The real network range, the public
  address and the server login live only in files that are never committed (the server's `.env`
  and a private access file).
- **Front end** (React 19, TypeScript 5.9, Vite 8), in the Sus House look: the theme and
  components with the robot, the camera monitor (Security station, Spectator wall, kiosk start),
  the pairing page, and the GM console with login and first-run setup. 92 tests pass; the type
  check and the build are clean. It was run against the real server and compared with the sheets
  (Task 13): accessibility audit 100 on `/` and `/gm`, no slow frames on the four-camera wall.
- **Mock-ups:** 22 sheets in `design/mockups/`, all in the Sus House look and approved: the
  eleven September screens redrawn, ten new sheets for Phases 2 and 3, and the shared robot
  drawing `Crew.dc.html`. Every screen of the three phases has its sheet.
- **Deploy:** `Dockerfile`, `compose.yaml`, `deploy/build.sh` and `scripts/deploy.py` (how to use
  them: [docs/SETUP.md](docs/SETUP.md), section 1). Deployed on 2026-12-22 for the home network:
  the LAN listener answers, and the public listener answers on the server only, with health,
  `robots.txt` and the "coming soon" player pages; GM, pairing, camera and socket paths give 404
  there. The one-time GM setup code is kept outside the repo for the owner; no PIN is set yet.
- **Not checked by anyone yet:** real DroidCam phones (discovery, torch), a real TV, Safari, the
  sounds by ear, and the browser's "save password" prompt on the PIN fields.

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
- The Hungarian strings are drafts; the owner should review them.
- Which camera phones have DroidCam Pro (needed for the torch "watching" light)?

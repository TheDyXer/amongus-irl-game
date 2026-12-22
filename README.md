# Sus House

**A real-life social deduction game for house parties.** Old Android phones become security
cameras, a laptop becomes the Security room, the TV shows the spectator wall, and every player's
own phone carries their role, kills, meetings, votes and tasks.

Most players are **Crew**: small robots with tasks to finish around the house. A few are
**Saboteurs**, who switch the Crew off one by one without being caught.

![The Security-station monitor with four camera feeds](docs/images/security-monitor.png)

> [!NOTE]
> **Status: replanned on 2026-12-21, build in progress.** The design is approved, every phase has
> a spec and a build plan, and the server is now written in Rust. Phase 1 (cameras, screens and
> the game master's console) is built and runs on the home network; the test with real phones and
> the players' public address are next.
> See [currentstate.md](currentstate.md), [progress.md](progress.md) and
> [docs/DECISIONS.md](docs/DECISIONS.md). The screenshots are the approved mock-ups; the app is
> being built to match them.

## How a game works

- **Security cameras.** Up to 4 phones running the free DroidCam app stream the hallways. At the
  Security station a player taps **WATCH** and the monitor opens. With fewer live cameras, fewer
  windows appear (1 = full screen, 2 = side by side, 3 = two plus one, 4 = 2×2). A dropped feed
  turns to static and its window closes. While someone is watching, the camera phones blink
  their flashlight, so everyone nearby knows the cameras are in use.
- **Roles and kills.** Players join by scanning a QR code on the TV. The server deals the roles
  ("HUSH!"). Everyone wears a QR badge on their back. A Saboteur kills by scanning a Crew
  member's badge. Anyone who finds a body reports it by scanning theirs.
- **Meetings and voting.** Meetings start from the emergency-button station, from a body
  report, or from the game master. Discussion happens in the room, voting on the phones, and
  every screen shows who was voted out.
- **Tasks.** Printed QR codes around the house open mini-games on the player's phone: Set the
  Heating, Sort the Cargo, Pack a Parcel, Fill the Can, Catch the Sparks and Repeat the Signal.
  Saboteurs get fake task lists. When all tasks are done, the Crew wins.
- **Comms sabotage.** Saboteurs can cut communications. The cameras go to static, task lists
  and room names disappear, and no new task can start until someone fixes comms at the Comms
  station by aiming its dish at a satellite.
- **Game master.** One person runs the game from a PIN-protected console. They set up the
  cameras and screens, see every role, vote and task, and can fix mistakes.

<table>
  <tr>
    <td><img src="docs/images/security-idle.png" alt="The Security station before WATCH is pressed"></td>
    <td><img src="docs/images/comms-sabotage.png" alt="The camera monitor during a comms sabotage"></td>
  </tr>
  <tr>
    <td align="center">Security station, idle</td>
    <td align="center">Comms sabotage: every feed turns to static</td>
  </tr>
</table>

## How it works

```mermaid
flowchart LR
  P["DroidCam phones<br/>(MJPEG, 1 connection each)"] --> S["Server on the LAN<br/>Rust · Docker"]
  S -- "binary WebSocket frames" --> K["Security laptop · TV"]
  S -- "WebSocket state per role" --> G["GM console"]
  S -- "WebSocket state per role" --> M["Player phones"]
```

- **One connection per phone.** DroidCam serves only one viewer at a time, so the server holds
  the single connection and relays the frames to every screen.
- **Frames over a WebSocket, not `<img>` streams.** Browsers allow only 6 HTTP connections per
  host, and four MJPEG streams would block every other request. The WebSocket also gives each
  screen its own frame-rate cap (TVs get 15 fps).
- **The server decides everything.** Each client gets only its own view. Player phones never
  receive camera data or anyone else's role.
- **Two listeners.** The LAN listener (port 8740, plain http) serves the screens and the GM
  console. The public listener (port 8741) answers only on the server itself, for an https tunnel:
  it serves the players' pages, and never the cameras, the screens or the GM console.
- **Pairing.** Screens join with a 4-letter code that the game master approves. The GM console
  is protected by a PIN (argon2) and access is checked again live whenever something changes.

## What you need

- A computer on the home network that runs Docker (the original setup uses a small Ubuntu
  server).
- 1–4 Android phones with **DroidCam Webcam & OBS Camera** (free; the flashlight blink needs
  DroidCam Pro).
- A laptop for the Security station and a TV with a browser (TV Bro works on Android/Google TV).
- The players' own phones, and a printer for the badges and task QR codes.

The full walkthrough (phone settings, screens, pairing, the game master's first login) is in
[docs/SETUP.md](docs/SETUP.md).

## Development

You need stable Rust and Node 22+. Each block runs in its own terminal, from the repo's root.

```powershell
# server: http://127.0.0.1:8740
$env:AUI_DATA_DIR = "data"
$env:AUI_STATIC_DIR = "frontend/dist"
$env:AUI_ALLOWED_ORIGINS = "http://127.0.0.1:5173"
cargo run -j 2 -p aui-server
```

```powershell
# a simulated phone: add it in the GM console by IP, as 127.0.0.1:4801
cargo run -j 2 -p fake-droidcam -- --port 4801
```

```powershell
# frontend: http://127.0.0.1:5173, the GM console is at /gm
cd frontend
npm ci
npm run dev
```

The server logs the setup token for the first GM login. `npm run dev` proxies `/api`, `/ws` and
`/cam` to port 8740. `AUI_RELAY_MODE` is `fake` by default, so a dev instance never takes a real
camera away from the server.

```powershell
# checks
cargo fmt --all --check
cargo clippy --all-targets -j 2 -- -D warnings
cargo test -j 2
cd frontend
npm run typecheck
npm test

# after changing server/src/wire.rs, regenerate the TypeScript types
npm run gen:types
```

## Project layout

```
server/             Rust server (axum): wire types, config, storage, auth, hub, cams/ ...
tools/              fake-droidcam, a simulated camera phone
frontend/src/       React + TypeScript: api/, monitor/, views/, components/, theme/, sound/, i18n/
design/mockups/     the approved mock-ups (Design Component artboards)
docs/               CONTRACT.md (technical spec), SETUP.md (party setup), images/, handoff/
scripts/            gen-types.mjs (Rust → TypeScript), deploy tooling (Python)
plan.md             the plan · currentstate.md: where things stand · progress.md: checklist
```

## Roadmap

| Phase | What | Status |
|---|---|---|
| 0 | Mock-ups of every screen | ✅ approved |
| 1 | Cameras, screen pairing, GM setup, Security and spectator views, deploy | 🟢 built, runs on the home network; real-phone test next |
| 2 | Join, badges, roles, kills and reports, meetings, voting, comms sabotage, win detection | ⬜ |
| 3 | Task spots, 6 mini-games, task bar, task win | ⬜ |

## Branches

- `main`: stable. Updated when a phase passes its real-world test.
- `dev`: work in progress. Phase 1 continues here.

## Tech

Rust, axum, tokio, SQLite, mdns-sd, reqwest · React 19, TypeScript, Vite ·
Docker Compose · self-hosted fonts, sounds synthesized with WebAudio · English and Hungarian.

## License

The code is under the [MIT License](LICENSE).

Sus House is its own game. Its name, characters and art (drawn in CSS and SVG) and its sounds
(synthesized) were made for this project. It belongs to the social deduction genre and was
inspired by games such as *Among Us*. It is not affiliated with or endorsed by Innersloth, and it
uses none of that game's assets.

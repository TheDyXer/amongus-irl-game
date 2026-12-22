# Progress

Legend: ✅ done · 🟡 started or partial · ⬜ not started. Details: [currentstate.md](currentstate.md).
The task-level checkboxes are in the plans under [docs/superpowers/plans/](docs/superpowers/plans/).

## Phase 0 — Mock-ups ✅

- ✅ Grilling session: every design decision settled ([plan.md](plan.md))
- ✅ Research: DroidCam limits and API, TV browsers, Among Us visual reference, mesh proximity
  (rejected; QR badges instead)
- ✅ 12 clickable mock-up artboards (Security, Spectator, Splash, 5 phone screens, Badge, GM,
  Comms, Emergency), approved by the owner

## Replanning — 2026-12-21 ✅

- ✅ Second grilling session ([docs/DECISIONS.md](docs/DECISIONS.md)): Rust server, https for
  phones, in-app scanner, delayed kills, walking time, web push, free task spots
- ✅ Phase 1 contract v3; Phase 2 and Phase 3 contracts
- ✅ Build plans for all three phases

## Phase 0b — Missing mock-ups ⬜

- ⬜ `PhoneJoin`, `PhoneReveal`, `PhoneScan`, `PhoneMeeting`, `GMLive`, `Print`, `Tasks`, plus
  the missing states of `Emergency`, `PhoneComms` and `Splash`
- ⬜ **Gate:** the owner approves them (needed before the front-end tasks of Phases 2 and 3)

## Phase 1 — Rust server, cameras, pairing, GM setup 🟡

Plan: [2026-12-21-phase1-rust-cams.md](docs/superpowers/plans/2026-12-21-phase1-rust-cams.md)

- ⬜ 1 Workspace, wire types, TypeScript export
- ⬜ 2 Configuration, wall clock, storage
- ⬜ 3 Auth
- ⬜ 4 Camera I/O and the fake DroidCam
- ⬜ 5 Signal, camera manager, torch, discovery
- ⬜ 6 HTTP surface and the two listeners
- ⬜ 7 Hub: `/ws`, views, actions
- ⬜ 8 `/ws/cams` sender and the debug stream
- 🟡 9 Theme (written in September, untested)
- 🟡 10 Monitor and kiosk views (logic written, components missing)
- 🟡 11 Shell and GM console (partly written)
- ⬜ 12 Deploy files and documentation
- ⬜ 13 End-to-end test and visual check
- ⬜ 14 Deploy to the devserver and connect the tunnel
- ⬜ 15 Phase review
- ⬜ **Owner's test:** real phones (bandwidth, TV Bro with 4 streams, torch, heat and battery)

## Phase 2 — Game core ⬜

Plan: [2026-12-21-phase2-game-core.md](docs/superpowers/plans/2026-12-21-phase2-game-core.md)
(15 tasks: wire types, four engine tasks, service, web push, six front-end tasks, end to end,
review)

- ⬜ **Owner's test:** a real iPhone and a real Android phone

## Phase 3 — Tasks ⬜

Plan: [2026-12-21-phase3-tasks.md](docs/superpowers/plans/2026-12-21-phase3-tasks.md)
(8 tasks: engine, service, task list, two mini-game tasks, GM spots and print, end to end, final
review)

- ⬜ **Owner's test:** walk round the task spots

## Log

- **2026-09-26** — Grilling session and plan approved. Mock-ups built, reviewed and approved
  (canvas version 4). Contract v1 reviewed through four lenses (security, realtime,
  plan fit, buildability) → contract v2. Foundation written and smoke-tested. Phase 1 build started
  at 17:49 with 7 module agents plus an integrator.
- **2026-09-26 18:14** — Build stopped to save usage: 6 agents were stopped mid-work, and the
  deploy agent had not started. Public GitHub repo created: `main` holds the foundation, `dev`
  holds the unfinished Phase 1 files.
- **2026-12-21** — Replanned in full. Decisions recorded in `docs/DECISIONS.md`; contract v3 and
  the Phase 2 and 3 contracts written; three build plans written. The server will be rebuilt in
  Rust; the September front-end files are kept and finished.
- **2026-12-22** — Own look decided: the game is "Sus House" with a robot crew, Crew against
  Saboteur; mock-ups, specs and documents redone. Phase 1 rebuilt in Rust, task by task with a
  review each (15 tasks; 298 server tests, 92 front-end tests), checked against the mock-ups in
  a real browser, and deployed for the home network. Open: the test with real camera phones and
  the TV, and the public address for player phones. Phase 2 (game core) started.

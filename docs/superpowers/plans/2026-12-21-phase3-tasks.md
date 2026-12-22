# Phase 3 (tasks and mini-games) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Task spots the game master sets up freely, a dealt task list per player, six phone mini-games opened by scanning a spot, the task bar, and the crew's task win.

**Architecture:** Spots and task lists are part of the pure game engine and its snapshot. Scanning a spot marks a step as started and tells the phone which mini-game to open; the phone runs the mini-game locally and reports the step done; the server accepts it only for a started step after the mini-game's minimum time. Each mini-game is a React component over a pure, seeded logic module.

**Tech Stack:** as Phases 1 and 2; no new dependency.

**Spec:** `docs/CONTRACT-PHASE3.md` (binding; read it completely), on top of `docs/CONTRACT-PHASE2.md`, `docs/CONTRACT.md` and `docs/DECISIONS.md`.

## Global Constraints

The Global Constraints of `2026-12-21-phase1-rust-cams.md` and `2026-12-21-phase2-game-core.md` apply unchanged. In addition:

- Mini-games use pointer events only, portrait layout, and animate only `transform` and `opacity`. Timing uses `performance.now()` deltas capped at 100 ms per frame, so a tab that was in the background does not jump ahead.
- All mini-game randomness comes from `mulberry32(seed)`; the same seed gives the same puzzle.

## Review Focus

1. A player scans the same spot twice, or closes a mini-game and scans again: the step stays started, the mini-game opens again, nothing is counted twice. Test in Task 1.
2. A meeting starts while a mini-game is open: the overlay closes, the step stays started, and it can be reopened afterwards even during a comms sabotage. Tests in Tasks 1 and 3.
3. The game master disables or deletes a spot between games: the next deal ignores it; edits during a game are refused. Test in Task 1.
4. Too few spots for the settings: players get fewer tasks; with none at all the game still runs, the bar is hidden, and the crew does not win at once. Test in Task 1.
5. A phone's tab is throttled or sent to the background in the middle of a mini-game: progress pauses and no value becomes negative or NaN. Tests in Tasks 4 and 5.

## File structure

```
server/src/game/tasks.rs             spots, task dealing, capacity, minimum times
frontend/src/play/{Tasks.tsx,TaskBar.tsx,TaskOverlay.tsx,tasks.ts}
frontend/src/minigames/rng.ts        mulberry32
frontend/src/minigames/<name>.tsx + <name>.logic.ts + <name>.logic.test.ts   (heat, sort, parcel, water, sparks, signal)
frontend/src/minigames/index.ts      SpotKind → component
frontend/src/views/gm/SpotsPanel.tsx, print/TaskSheet.tsx
```

---

### Task 1: Engine: spots, dealing, scans and the task win

**Files:**
- Create: `server/src/game/tasks.rs`
- Modify: `server/src/wire.rs`, `server/src/game/{mod.rs,state.rs,lobby.rs,play.rs,view.rs}`, `server/tests/game_props.rs`, `frontend/src/api/gen/*` (generated)

**Interfaces:**
- Consumes: the Phase 2 engine.
- Produces: `SpotKind`, `TaskKind`, `Spot`, `Step`, `Task`, `min_ms`, `deal`, `capacity` (CONTRACT-PHASE3 §3); `Cmd::{AddSpot, UpdateSpot, DeleteSpot, TaskDone}`; the wire changes of CONTRACT-PHASE3 §2. Rules: CONTRACT-PHASE3 §1.

- [ ] **Step 1: Write the failing tests** (`game/tasks.rs` and `game/play.rs`):
  - `deal_prefers_different_kinds`: with one spot of each of the 8 kinds and `per_player` 4, the list has 4 tasks of 4 different kinds.
  - `deal_stops_at_capacity`: the same spots with `per_player` 8 give 6 tasks, and `capacity` returns 6.
  - `deal_repeats_only_when_it_must`: three `sort` spots only, `per_player` 4 → three sort tasks at three different spots.
  - `two_step_needs_both_halves`: a `parcel_pack` spot without a `parcel_drop` spot gives no parcel task.
  - `disabled_spots_are_ignored` (Review Focus 3).
  - `capacity_equals_deal_len` (proptest over random spot sets and `per_player`).
  - `spot_edit_rules`: outside lobby and ended → `err.game_running` (Review Focus 3); the 41st spot → `err.too_many_spots`; an unknown id → `err.unknown_spot`; a 17-character room → `err.bad_request`; spot tokens differ from every badge token.
  - one test per row 1–6 of the spot scan table.
  - `rescan_reopens` (Review Focus 1): scanning a started step again gives `task_open` with the same `task_id` and `step` and leaves `started_at` unchanged.
  - `started_step_survives_meeting_and_sabotage` (Review Focus 2): start a step, hold a meeting, sabotage comms, scan again → `task_open`; an unstarted step → `task_blocked`.
  - `task_done_rules`: not started → `err.task_not_open`; at `min_ms - 1` → `err.task_too_fast`; at `min_ms` → done; a step of another player's task → `err.task_not_open`.
  - `two_step_order`: scanning the `parcel_drop` spot before the parcel is packed → `task_not_yet`.
  - `fake_tasks_do_not_count`: a saboteur finishing a task leaves `task_bar` unchanged.
  - `ghosts_do_tasks`: a dead crew member finishes a task and the bar moves; a saboteur ghost's scan → `nothing`.
  - `bar_counts_tasks_not_steps`: a parcel task counts once, after its second step.
  - `kicked_players_tasks_leave_the_bar`.
  - `task_win`: the last crew task → ended, winner crew, reason `tasks`.
  - `no_tasks_no_task_win` (Review Focus 4): with no spots, the game starts, `task_bar` is `None`, and the phase is playing after the reveal.
  - `views`: `tasks` is `None` while comms are sabotaged; the GM view has the spots with URLs, `task_capacity` and per-player counts.
  - extend `crew_view_is_secret`: a crew member's view never holds another player's tasks.
- [ ] **Step 2: Run** `cargo test -j 2 -p aui-server game` and `cargo test -j 2 --test game_props` — expected: FAIL.
- [ ] **Step 3: Implement.** `Start` deals every player's list; `Scan` checks badge tokens, then spot tokens.
- [ ] **Step 4: Run** `node scripts/gen-types.mjs` and the full done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: task spots, task dealing and the task win`.

### Task 2: Service: spot and task actions

**Files:**
- Modify: `server/src/actions.rs`, `server/tests/game_ws.rs`

**Interfaces:**
- Consumes: Task 1; Phase 2's service.
- Produces: dispatch of `add_spot`, `update_spot`, `delete_spot` (GM) and `task_done` (player); `task_done` limited to 2 per second per player.

- [ ] **Step 1: Write the failing tests** (`game_ws.rs`):
  - `gm_manages_spots`: add, rename, disable and delete are reflected in `GmGame.spots`; a player sending `add_spot` → `err.forbidden`.
  - `round_won_by_tasks`: four players, one spot of each one-step kind, `tasks_per_player` 2; every crew member scans and finishes their tasks (waiting each minimum time) → every view is `ended` with reason `tasks`.
  - `spots_survive_restart_and_new_lobby`.
- [ ] **Step 2: Run** `cargo test -j 2 --test game_ws` — expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the full done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: spot and task actions over the socket`.

### Task 3: Phone: task list, task bar and the mini-game overlay

**Files:**
- Create: `frontend/src/play/{Tasks.tsx,TaskBar.tsx,TaskOverlay.tsx,tasks.ts,tasks.test.ts}`, `frontend/src/minigames/{index.ts,rng.ts,rng.test.ts}`, `frontend/src/i18n/{en,hu}/tasks.json`
- Modify: `frontend/src/play/{Crew.tsx,Saboteur.tsx,Ghost.tsx,ScanResult.tsx,PlayApp.tsx}`, `frontend/src/sound/index.ts`, `frontend/src/i18n/index.ts`

**Interfaces:**
- Consumes: mock-ups `PhoneCrew`, `PhoneSaboteur`, `PhoneComms` and `Tasks.dc.html` (the task result screens); Task 1's wire types.
- Produces: `groupByRoom(tasks: TaskItem[]): { room: string; items: … }[]`; `nextStep(task: TaskItem): number | null`; `barPercent(bar: { done: number; total: number }): number`; `overlayOpen(view: PlayerView, open: boolean): boolean`; `mulberry32(seed: number): () => number`; `MiniGameProps = { seed: number; onDone: () => void; onClose: () => void }`; `MINIGAMES: Record<SpotKind, React.ComponentType<MiniGameProps>>` (filled by Tasks 4 and 5; until then every kind maps to a placeholder that calls `onDone` after its minimum time); `<TaskOverlay />`, which opens on a `task_open` scan result, sends `task_done` on `onDone`, shows TASK COMPLETE, and closes when the phase leaves `playing`.

- [ ] **Step 1: Write the failing tests:** `groupByRoom` keeps first-seen room order and puts a two-step task under its next open step's room; `nextStep` is null for a finished task; `barPercent({done: 3, total: 12}) === 25` and is 0 for `total: 0`; `mulberry32(1)` gives the same first five numbers on every run, all in `[0, 1)`; `overlayOpen(view, open)` is false as soon as `view.phase.phase !== 'playing'` (Review Focus 2).
- [ ] **Step 2: Run** `npm test` — expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the front-end done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: task list, task bar and the mini-game overlay`.

### Task 4: Mini-games: Set the Heating, Sort the Cargo, Parcel

**Files:**
- Create: `frontend/src/minigames/{heat,sort,parcel}.tsx`, `{heat,sort,parcel}.logic.ts`, `{heat,sort,parcel}.logic.test.ts`, `frontend/src/minigames/minigames.css`
- Modify: `frontend/src/minigames/index.ts`

**Interfaces:**
- Consumes: mock-up `Tasks.dc.html`; Task 3's `MiniGameProps` and `mulberry32`; CONTRACT-PHASE3 §4.
- Produces: `heat.target(seed: number): number` (0–100), `heat.matches(level: number, target: number): boolean`, `heat.hold(heldMs: number, dtMs: number, matching: boolean): number` and `heat.done(heldMs: number): boolean`; `sort.layout(seed: number): { crates: Sign[]; shelves: Sign[] }` and `sort.complete(placed: Record<number, number>, layout): boolean`; `parcel.advance(elapsedMs: number, dtMs: number): number` and `parcel.done(elapsedMs: number): boolean`; the `parcel_pack` and `parcel_drop` kinds share `parcel.tsx` with a `mode` prop set in `index.ts`.

- [ ] **Step 1: Write the failing tests:**
  - `heat.target`: between 15 and 85 for seeds 1–50; the same seed gives the same target. `heat.matches`: true at the target and 4 away, false 5 away.
  - `heat.hold`: adds `dt` while matching, at most 100 per call (Review Focus 5); returns 0 as soon as `matching` is false; never negative or NaN for `dt` of 0, -5 and `NaN`. `heat.done(1999)` is false and `done(2000)` is true.
  - `sort.layout`: crates and shelves are permutations of the same 4 signs; the same seed gives the same layout; across seeds 1–50 at least two different layouts occur.
  - `sort.complete`: true only when all four crates sit on the shelf with their sign.
  - `parcel`: `done(7999)` is false and `done(8000)` is true; `advance(1000, 5000)` adds only 100 (the per-frame cap) (Review Focus 5); `advance` never returns a negative number or NaN for `dt` of 0, -5 and `NaN`.
- [ ] **Step 2: Run** `npm test` — expected: FAIL.
- [ ] **Step 3: Implement** the three components to the mock-up.
- [ ] **Step 4: Run** the front-end done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: Heating, Sort and Parcel mini-games`.

### Task 5: Mini-games: Water, Catch the Sparks, Repeat the Signal

**Files:**
- Create: `frontend/src/minigames/{water,sparks,signal}.tsx`, `{water,sparks,signal}.logic.ts`, `{water,sparks,signal}.logic.test.ts`
- Modify: `frontend/src/minigames/index.ts`

**Interfaces:**
- Consumes: mock-up `Tasks.dc.html`; Task 3; CONTRACT-PHASE3 §4.
- Produces: `water.fill(heldMs: number, dtMs: number, holding: boolean): number` and `water.done(heldMs: number): boolean` (the `water_fill` and `water_pour` kinds share `water.tsx` with a `mode` prop set in `index.ts`); `sparks.plan(seed: number): { at: number; x: number; y: number; vx: number; vy: number; r: number }[]` and `sparks.hit(a, tMs, px, py): boolean`; `signal.sequence(seed: number, round: number): number[]` and `signal.step(state, lamp): state`.

- [ ] **Step 1: Write the failing tests:**
  - `water`: `done(2999)` false, `done(3000)` true; `fill` adds nothing while `holding` is false; the 100 ms cap and the bad-`dt` cases as in Task 4 (Review Focus 5).
  - `sparks.plan`: at least 16 sparks, all starting within the first 12 s, every start position inside the unit square; the same seed gives the same plan; `hit` is true at a spark's centre at its time and false 2 radii away.
  - `signal.sequence`: length equals the round (1–5); every lamp is 0–5; round `n + 1` starts with round `n`'s sequence; `step` with a wrong lamp returns to the start of the same round; the fifth round completed sets `done`.
- [ ] **Step 2: Run** `npm test` — expected: FAIL.
- [ ] **Step 3: Implement** the three components to the mock-up. Sparks is done when 12 are caught.
- [ ] **Step 4: Run** the front-end done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: Water, Sparks and Signal mini-games`.

### Task 6: GM console: task spots and the task sheet

**Files:**
- Create: `frontend/src/views/gm/SpotsPanel.tsx`, `frontend/src/views/gm/print/TaskSheet.tsx`
- Modify: `frontend/src/views/gm/{Console.tsx,LivePanel.tsx,logic.ts,logic.test.ts}`, `frontend/src/i18n/{en,hu}/{gm,print}.json`

**Interfaces:**
- Consumes: the task-spot parts of mock-ups `GMLive` and `Print`; `Qr`.
- Produces: `capacityWarning(capacity: number, perPlayer: number): string | null` (an i18n key or null).

- [ ] **Step 1: Write the failing tests** (`logic.test.ts`): `capacityWarning(3, 4)` returns the warning key and `capacityWarning(4, 4)` null; spots are listed sorted by room, then kind; the add form refuses a 17-character room.
- [ ] **Step 2: Run** `npm test` — expected: FAIL.
- [ ] **Step 3: Implement** the TASK SPOTS section (add with kind and room, rename, enable, delete with confirm, the capacity warning; editing disabled during a game), the per-player task counts and the task bar in the LIVE GAME tab, and `/gm/print/tasks`.
- [ ] **Step 4: Run** the front-end done-check — expected: clean.
- [ ] **Step 5: Commit** `feat: task spot setup and printable task sheets`.

### Task 7: End-to-end round with tasks, visual check and deploy

**Files:**
- Create: `e2e/tasks.spec.ts`, `docs/TESTING-PHASE3.md`
- Modify: whatever the checks show to be wrong

- [ ] **Step 1: Write** `tasks.spec.ts`: the GM adds eight spots (one of each kind); four players join and start; each crew member opens their spots' `/t/<token>` links and plays every mini-game through with real pointer actions; assert the task bar reaches 100 % and VICTORY shows. A second test sabotages comms and asserts the task list vanishes and a new scan shows the blocked screen.
- [ ] **Step 2: Run** `npm run e2e` — expected: PASS after fixing what it finds.
- [ ] **Step 3: Compare** each mini-game and task screen at 390×844 and 360×740 with `Tasks.dc.html`; fix differences. Run Lighthouse on `/play` with a mini-game open.
- [ ] **Step 4: Write** `docs/TESTING-PHASE3.md`: the owner's walk-round (print the task sheet, place the codes, play each mini-game once on an iPhone and an Android phone, check the bar and the task win).
- [ ] **Step 5: Run** the full done-check, then `python scripts/deploy.py`.
- [ ] **Step 6: Commit** `test: end-to-end round with tasks and Phase 3 visual fixes`.

### Task 8: Final review

- [ ] **Step 1:** One whole-project review against the three contracts: security, the secrecy rule, restart behaviour, match with the mock-ups, code quality, and anything in `followups.md` that should not ship.
- [ ] **Step 2:** One round of fixes.
- [ ] **Step 3:** Bring `README.md`, `currentstate.md` and `progress.md` up to date. Scan the branch for private strings, then push `dev`.

**Owner's test:** `docs/TESTING-PHASE3.md`. When the three owner's tests have passed, `dev` is merged into `main`.

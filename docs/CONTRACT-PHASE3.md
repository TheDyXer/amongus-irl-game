# Sus House — Phase 3 contract (tasks)

Extends `docs/CONTRACT.md` (v3) and `docs/CONTRACT-PHASE2.md`. It adds task spots, task lists,
six mini-games, the task bar and the task win. Rules come from `plan.md` and
`docs/DECISIONS.md`.

---------------------------------------------------------------------------------------------
## 1. Rules

### Spots (free setup)

- A **spot** is one printed QR code in the house: `Spot {id (6 hex), token (16 characters, the
  badge alphabet), kind: SpotKind, room (0–16 characters), enabled}`. Its QR is
  `{AUI_PUBLIC_URL}/t/{token}`.
- `SpotKind`: `heat`, `sort`, `sparks`, `signal` (one-spot mini-games), `parcel_pack`,
  `parcel_drop` (the two halves of Parcel), `water_fill`, `water_pour` (the two halves of Water).
  The kinds, their names and their looks are the game's own (`docs/DECISIONS.md`, 2026-12-22).
- The GM adds, edits and deletes spots while the phase is `lobby` or `ended`; at most 40. Any
  number of spots may share a kind. Spots survive `new_lobby` and restarts.

### Tasks

- `TaskKind`: `heat`, `sort`, `sparks`, `signal`, `parcel`, `water`. A task is a list of
  one or two **steps**, each at one spot:
  - a one-spot kind: one step at one enabled spot of that kind;
  - `parcel`: step 1 at a `parcel_pack` spot, step 2 at a `parcel_drop` spot;
  - `water`: step 1 at a `water_fill` spot, step 2 at a `water_pour` spot.
- **Dealing** (at `start_game`, for every player, saboteurs included): take the task kinds in a
  random order and go round them, each time adding one task of that kind whose spots this
  player does not use yet, until the player has `tasks_per_player` tasks or no kind can add
  one. So a list has different mini-games first and repeats a kind only when it must.
- A player may end up with fewer tasks than `tasks_per_player`, or none. `GmGame.task_capacity`
  is the number one player would get with the current spots; the console warns when it is
  below `tasks_per_player`. A game with no tasks at all can still be played; the task win is
  then off.
- A saboteur's list is **fake**: its steps open and finish like real ones on the saboteur's
  phone but never count.

### Scanning a spot

`scan {token}` (Phase 2) also resolves spot tokens. The first matching rule decides:

| # | Condition | `scan_result.outcome` |
|---|---|---|
| 1 | Phase is not `playing`, the spot is disabled, or the player is a saboteur ghost | `nothing` |
| 2 | The player's next open step of some task is at this spot, and that step was already started | `task_open` |
| 3 | As 2 but not started, and comms are sabotaged | `task_blocked` |
| 4 | As 2 but not started, comms fine | mark the step started → `task_open` |
| 5 | The spot belongs to a later step of one of the player's tasks | `task_not_yet` |
| 6 | Otherwise | `task_not_yours` |

`task_open` carries `task: {task_id, step, kind: SpotKind, seed}`; the phone opens that
mini-game. Dead crew members (ghosts) do tasks exactly like living ones.

### Finishing a step

- `task_done {task_id, step}` is accepted when the phase is `playing`, the step is this player's
  next open step, it was started, and at least the step's minimum time has passed since it was
  started: `heat` 2 s, `sort` 3 s, `parcel_pack` 8 s, `parcel_drop` 8 s, `water_fill` 3 s,
  `water_pour` 3 s, `sparks` 6 s, `signal` 5 s. Otherwise `err.task_not_open` or
  `err.task_too_fast`. A started step can be finished during a comms sabotage.
- A meeting closes any open mini-game on the phone; the step stays started.
- **Task bar:** `done` = finished tasks of crew members (all steps done), `total` = all crew members'
  tasks; living or dead makes no difference; a kicked player's tasks leave both numbers. The
  bar is live.
- **Task win:** when `total > 0` and `done == total` → crew wins, `reason: tasks`.

---------------------------------------------------------------------------------------------
## 2. Wire changes

- `PlayerPhase.playing.tasks: TaskItem[] | null`: `null` while comms are sabotaged (the list
  and the room names vanish), otherwise
  `TaskItem {id, kind: TaskKind, steps: [{room, done}], done}`. `task_bar: {done, total} | null`,
  `null` when `total` is 0.
- `GmGame` gains `spots: [{id, kind, room, enabled, url}]`, `task_capacity`,
  `task_bar: {done, total}`, and `GmPlayer.tasks: {done, total}`.
- `scan_result` gains the outcomes `task_open`, `task_blocked`, `task_not_yet`,
  `task_not_yours` and the field `task`.
- Player action `task_done {task_id, step}`. GM actions `add_spot {kind, room}`,
  `update_spot {id, room?, enabled?}`, `delete_spot {id}`.
- Event `sound {name: "task"}` to the player on a finished task.
- Error codes: `err.task_not_open`, `err.task_too_fast`, `err.unknown_spot`,
  `err.too_many_spots`, `err.game_running` (spot edits outside lobby/ended).

---------------------------------------------------------------------------------------------
## 3. Internal interfaces (server)

```rust
// server/src/game/tasks.rs — pure
pub enum SpotKind { Heat, Sort, Sparks, Signal, ParcelPack, ParcelDrop, WaterFill, WaterPour }
pub enum TaskKind { Heat, Sort, Sparks, Signal, Parcel, Water }
pub struct Spot { pub id: String, pub token: String, pub kind: SpotKind, pub room: String, pub enabled: bool }
pub struct Step { pub spot_id: String, pub started_at: Option<u64>, pub done: bool }
pub struct Task { pub id: u8, pub kind: TaskKind, pub steps: Vec<Step> }
pub fn min_ms(kind: SpotKind) -> u64                                              // §1 minimum times
pub fn deal(spots: &[Spot], per_player: u8, rng: &mut impl Rng) -> Vec<Task>      // one player's list, §1 Dealing
pub fn capacity(spots: &[Spot], per_player: u8) -> u8                             // how many one player can get
// Cmd gains: AddSpot { kind: SpotKind, room: String }, UpdateSpot { id: String, room: Option<String>, enabled: Option<bool> },
//            DeleteSpot { id: String }, TaskDone { id: PlayerId, task_id: u8, step: u8 }
// Game::apply(Cmd::Scan) checks spot tokens after badge tokens. Game::apply(Cmd::Start) deals every player's list.
```

---------------------------------------------------------------------------------------------
## 4. Front end

- **Play screens:** the task list (grouped as in `PhoneCrew`), the task bar, the four task
  scan results, and the mini-game overlay opened by `task_open`.
- **Mini-games:** `frontend/src/minigames/<name>.tsx` plus a pure `<name>.logic.ts` with tests.
  Every component has the props `{seed: number, onDone: () => void, onClose: () => void}`;
  `minigames/index.ts` maps `SpotKind` to a component. `onDone` sends `task_done`; the server
  answers `err.task_too_fast` only to a cheat, so the client does not wait for it to show
  "TASK COMPLETE". All randomness comes from `rng.ts` `mulberry32(seed)`. Pointer events only,
  portrait, animate only `transform` and `opacity`.

| `SpotKind` | Mini-game | Done when |
|---|---|---|
| `heat` | Set the Heating: drag the slider of a tall gauge into the green band (the band's place comes from the seed) | the slider stays within 4 points of the band's middle (scale 0–100) for 2 s without a break |
| `sort` | Sort the Cargo: 4 crates and 4 shelves with signs, both shuffled by the seed | each crate is dragged to the shelf with the same sign |
| `parcel_pack`, `parcel_drop` | Pack a Parcel / Deliver the Parcel: press the button, a progress bar runs | the bar has run for 8 s |
| `water_fill`, `water_pour` | Fill the Can / Water the Plants: hold the button; letting go pauses | 3 s of holding in total |
| `sparks` | Catch the Sparks: tap the sparks that drift across | 12 are caught |
| `signal` | Repeat the Signal: repeat a growing light sequence on 6 lamps in a ring | 5 rounds (lengths 1–5); a mistake replays the round |

- **GM console:** a TASK SPOTS section in Setup (add, rename room, enable, delete, capacity
  warning) and `/gm/print/tasks`: one A5 block per spot with its QR, the mini-game name and
  icon, and the room.
- New i18n namespace `tasks`; new sound `task`.
- **Look:** the mock-up `Tasks.dc.html` (six mini-games and the task result screens) and the
  task-spot parts of `GMLive.dc.html` and `Print.dc.html` must exist before the front-end tasks
  start (`docs/DECISIONS.md`).

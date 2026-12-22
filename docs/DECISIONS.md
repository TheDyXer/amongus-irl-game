# Decisions of 2026-12-21

A second planning session, three months after `plan.md`. Where this file and `plan.md` disagree,
this file wins. The binding detail is in `docs/CONTRACT.md` (v3), `docs/CONTRACT-PHASE2.md` and
`docs/CONTRACT-PHASE3.md`; the build order is in `docs/superpowers/plans/`.

## What changed

| Topic | September plan | Now |
|---|---|---|
| Server language | Python 3.12 + FastAPI | **Rust** (tokio + axum). The Python foundation is replaced. The wire protocol is unchanged. |
| Front end | React + TypeScript + Vite | The same. TypeScript types are generated from the Rust wire types. |
| Player phones | plain http on the LAN | **https through a tunnel**, on a second, player-only listener. The address is configuration (`AUI_PUBLIC_URL`) and is never written into this repo. |
| TV, stations, GM console, camera video | plain http on the LAN | The same. They are not reachable through the tunnel. |
| Scanning | the phone's camera app opens a link | A **SCAN button inside the app** (camera + QR decoding in the page). The codes stay links, so the camera app still works for joining and as a fallback. |
| Kills | instant, the saboteur taps the victim's shoulder | The scan needs no confirm tap. The crew member **dies 10–20 s later** (random), and only their phone tells them. A meeting called in between makes the kill land at once, without a body. |
| Meetings | discussion starts at once | A **walking time** (45 s by default) runs first. |
| Locked phones | nothing | **Web push** for "you were killed" and "meeting called" on Android. iPhones get none. The page keeps the phone awake while it is open. |
| Task spots | a fixed set per mini-game | **Free setup**: any number of spots, each with a mini-game half and a room. |
| Phones supported | not decided | Android (Chrome) and iPhone (Safari). |
| Mock-ups | 12 approved artboards | About 20 more screens are drawn and approved **before** their code is written (list in CONTRACT-PHASE2 §7 and CONTRACT-PHASE3 §4). |
| Phase gates | each phase waits for a real-device test | The build goes on through all three phases. `dev` is merged into `main` only after the real-device test of a phase has passed. |

## Rules filled in during the session (confirmed)

1. Reports are instant: scanning a body starts the meeting.
2. Bodies nobody reported disappear when any meeting starts.
3. Voting ends early once every living player has voted.
4. The kill cooldown (60 s) runs from the start of a round and restarts at the scan, not at the death.
5. During the kill delay the victim plays on normally and nobody is told.
6. The task bar is live.
7. "Play again" keeps players, colours and badges; roles are dealt anew.
8. A kicked player counts as dead, with no body.
9. One SCAN button reads whichever code it sees first; a saboteur who points it at a living crew member's badge starts the kill.
10. Joining needs the code inside the TV's QR, new for every lobby. Nobody approves joins; the game master can kick.
11. No visitor analytics on the player pages.
12. The deploy script stays a small Python script (glue, copied from a pattern that works).

## Decisions of 2026-12-22: the game's own look

The game keeps its rules, flows and screen layouts, but it does not use the characters, signature
screens, colours or name of the game that inspired it.

| Topic | Decision |
|---|---|
| Title on every screen and print sheet | **Sus House** |
| Roles | **Crew** and **Saboteur** |
| Character | A small front-facing robot with an antenna: alive, switched off (lying on its side, X eyes) and ghost (see-through, halo). Never a bean with a visor. |
| Round start | "HUSH!" with the robot and a mute sign |
| Meeting called | A yellow hazard-stripe banner: "MEETING CALLED!" or "BODY FOUND!" |
| Voted out | The robot on a platform with a "VOTED OUT" stamp, then "NAME was Crew." or "NAME was a Saboteur." and "N Saboteurs are still on board." |
| Words | "voted out" (not "ejected"), "button meeting" for a meeting called at the emergency button, "WATCH" on the Security station's corner button, "[COMMS DOWN]" during a sabotage |
| Comms station | Aim a dish at a satellite with the turn buttons and hold it for 1 s. No dial and no wave. |
| Emergency station | A big red button on a stand with a hazard ring. No glass dome. |
| Role accents | Crew `#6CF0B0`, Saboteur `#FF4D6D` |
| Background | A faint dot grid on near-black (`#05060d`), never animated. No drifting stars behind the lobby, the pairing page or any other screen. |
| Task kinds | Six of the game's own (ids `heat`, `sort`, `parcel`, `water`, `sparks`, `signal`); rooms are the rooms of the house. Spot kinds and rules: `docs/CONTRACT-PHASE3.md`. |

Player colours (colour, shade): red `#E5484D` `#A32A35`, orange `#F58A1F` `#B45A0C`, yellow `#F2D13A`
`#B8961A`, lime `#9BDB3A` `#5F9A1E`, green `#2FA36B` `#1B6E47`, teal `#2CC7C0` `#178A86`, blue `#3D7BF2`
`#2450B0`, purple `#8B5CF6` `#5B34B8`, pink `#F06CB4` `#B03F82`, brown `#9A6B43` `#654227`, white
`#E8ECF2` `#A9B2C0`, black `#4A5160` `#2B303B`, and three added on 2026-12-22 so that 15 players
each get their own colour: sky `#8FD0FF` `#5A97C8`, olive `#8A8F3A` `#5A5E22`, grey `#8A93A3`
`#5C6575`.

All 22 sheets in `design/mockups/` carry this look (index: `canvas.json`). The front-end code
written in September still shows the old look; the front-end tasks of Phase 1 replace it.

## How it is built

- One implementer at a time works through the plans task by task; every task gets one review
  and one round of fixes. Smaller findings go to `docs/superpowers/plans/followups.md`.
- Work happens on `dev`, one commit per task.

## Tests only the owner can do

- Phase 1: real DroidCam phones (bandwidth, heat and battery over 30 minutes, the torch), and
  the TV browser with four streams. See `docs/SETUP.md`.
- Phase 2: a real iPhone and a real Android phone: join, scan a badge from about 1 m, get
  killed with the phone locked, vote.
- Phase 3: walk round the task spots and play each mini-game once.

## Decisions of 2026-12-22: the owner's answers during the Phase 2 build

| Topic | Decision |
|---|---|
| Emoji in names | Allowed. The exact rule is in `docs/CONTRACT-PHASE2.md` §8.1. |
| Push contact | The game's own player address, as an https link. No email address is sent to the push services. It lives only in the server's private `.env`. |
| Extras | All three are built: the game master can move a player to another phone; undo can bring back a round that kills ended; a kick during voting does not show whose vote went back (§8.2 to §8.4). |
| Public repository | `main` and `dev` were replaced by one clean commit. From now on the public repository gets snapshot commits of the working tree; the detailed history stays private. |
| Build speed | Several builders may work at the same time, each in its own git worktree, on tasks that do not share files. Every task still gets one review and one fix round. |

## Still open

- The party date.
- The Hungarian strings are drafts; the owner reviews them.
- Which camera phones have DroidCam Pro (needed for the torch).

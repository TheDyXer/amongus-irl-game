//! What goes into the game (`Cmd`), what comes out (`Effect`), and what it is made of.

use serde::{Deserialize, Serialize};

use crate::wire::{
    Color, Death, Event, GameSettingsPatch, GmVote, MeetingReason, MeetingStage, PublicPlayer,
    Role, VoteOut, WinReason, Winner,
};

/// 8 hex characters.
pub type PlayerId = String;

#[derive(Debug, Clone, PartialEq)]
pub enum Actor {
    Player(PlayerId),
    Station,
    Gm,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Join {
        id: PlayerId,
        short_code: String,
        name: String,
        color: Color,
        code: String,
    },
    SetProfile {
        id: PlayerId,
        name: String,
        color: Color,
    },
    Leave {
        id: PlayerId,
    },
    Scan {
        id: PlayerId,
        token: String,
    },
    /// No `target` is a vote for skip.
    Vote {
        id: PlayerId,
        target: Option<PlayerId>,
    },
    AckDeath {
        id: PlayerId,
    },
    Sabotage {
        by: Actor,
    },
    CommsFixed {
        by: Actor,
    },
    /// No `caller`: the GM calls it.
    CallMeeting {
        caller: Option<PlayerId>,
    },
    Start,
    End {
        winner: Winner,
    },
    NewLobby,
    RotateJoinCode,
    /// Only the stage that the GM saw: another one may run by now.
    MeetingAdvance {
        stage: MeetingStage,
    },
    UndoKill {
        id: PlayerId,
    },
    Kick {
        id: PlayerId,
    },
    LinkBadge {
        id: PlayerId,
        badge: Option<u8>,
    },
    SetSettings(GameSettingsPatch),
    SetPush {
        id: PlayerId,
        on: bool,
    },
    /// A ticket of the GM has moved the player to another phone.
    Moved {
        id: PlayerId,
    },
    /// The player's short code has moved them to another phone.
    Relinked {
        id: PlayerId,
    },
    /// Does everything that is due.
    Tick,
}

#[derive(Debug, Clone, PartialEq)]
pub enum To {
    Player(PlayerId),
    Players,
    Screens,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKind {
    Killed,
    Meeting,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Event {
        to: To,
        event: Event,
    },
    Push {
        player: PlayerId,
        kind: PushKind,
    },
    /// The player's session and push rows have to be deleted.
    Gone {
        player: PlayerId,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Badge {
    pub number: u8,
    pub token: String,
}

/// Its end is `Game::ends_at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meeting {
    pub stage: MeetingStage,
    pub reason: MeetingReason,
    /// `None`: the GM called it.
    pub caller: Option<PlayerId>,
    /// Whose body was found.
    pub body: Option<PlayerId>,
    /// While it is set, the screens show that a meeting was called.
    pub splash_until: Option<u64>,
    /// In the order they came. Secret before `results`. Only votes by living players for living
    /// players or for skip: a kick takes the others out while voting runs.
    pub votes: Vec<GmVote>,
    /// Whose vote a kick has taken away while `voting` ran, and who has not voted again. The others
    /// must not see that before the meeting is over: it would tell for whom the vote was.
    #[serde(default)]
    pub revote: Vec<PlayerId>,
    /// Whom the votes picked. Fixed when `voting` ends, secret before `vote_out`.
    pub voted_out: Option<PlayerId>,
    /// Several players shared the first place. Fixed with `voted_out`.
    pub tie: bool,
    /// Set when `vote_out` begins.
    pub result: Option<VoteOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub winner: Winner,
    pub reason: WinReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingKill {
    pub dying_at: u64,
    pub killer: PlayerId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Player {
    pub id: PlayerId,
    pub short_code: String,
    pub name: String,
    pub color: Color,
    /// The number of the badge; no two players have the same.
    pub badge: Option<u8>,
    pub push: bool,
    /// `None` in the lobby.
    pub role: Option<Role>,
    /// `None` while alive.
    pub death: Option<Death>,
    /// The player's body is there and nobody has reported it.
    pub body: bool,
    /// Secret: until it lands, only the GM and the killer know of it.
    pub pending_kill: Option<PendingKill>,
    /// Living saboteurs only, once the reveal is over.
    pub kill_ready_at: Option<u64>,
    pub meetings_left: u8,
}

impl Player {
    pub fn new(id: PlayerId, short_code: String, name: String, color: Color) -> Player {
        Player {
            id,
            short_code,
            name,
            color,
            badge: None,
            push: false,
            role: None,
            death: None,
            body: false,
            pending_kill: None,
            kill_ready_at: None,
            meetings_left: 0,
        }
    }

    pub fn public(&self) -> PublicPlayer {
        PublicPlayer {
            id: self.id.clone(),
            name: self.name.clone(),
            color: self.color,
        }
    }

    pub fn dying_at(&self) -> Option<u64> {
        self.pending_kill.as_ref().map(|kill| kill.dying_at)
    }
}

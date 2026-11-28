use platform::{Duration, Instant};

use crate::protocols::EMOTE_NONE;

pub const EMOTE_MAX: Duration = Duration::from_millis(5500); // client's 5 s + 0.35 s blend back, plus lag

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldId {
    Lobby = 0,
    Maze = 1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Spectator = 0,
    Red = 1,
    Blue = 2,
}

#[allow(dead_code)]
impl Team {
    pub fn from_u8(value: u8) -> Option<Team> {
        match value {
            0 => Some(Team::Spectator),
            1 => Some(Team::Red),
            2 => Some(Team::Blue),
            _ => None,
        }
    }
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

impl WorldId {
    pub fn from_u8(value: u8) -> Option<WorldId> {
        match value {
            0 => Some(WorldId::Lobby),
            1 => Some(WorldId::Maze),
            _ => None,
        }
    }
    pub fn as_u8(self) -> u8 {
        self as u8
    }
}

pub struct Player {
    pub id: u32,
    pub username: String,
    pub position: (f32, f32, f32),
    pub yaw: f32,
    pub pitch: f32,
    pub emote: u8, // 0 = none, see EMOTE_*
    pub emote_since: Instant, // when `emote` last changed, see `active_emote`
    pub health: u32,
    pub max_health: u32,
    pub is_alive: bool,
    pub kills: u32,
    pub deaths: u32,
    pub gun_level: u32,
    pub last_activity: Instant,
    pub death_time: Option<Instant>,
    pub world: WorldId, // where is this player right now? lobby, maze, etc

    // per-player post-teleport freeze (server-side): when set, player cannot move or shoot until Instant
    pub post_teleport_freeze_until: Option<Instant>,

    // anim state
    pub is_sprinting: bool,
    pub is_ads: bool,
    pub is_crouched: bool,
    pub is_airborne: bool,
    pub is_prone: bool,
    pub is_sliding: bool,

    pub evt_jump_start: bool, // for precise jump animation timing
    pub evt_landed: bool,     // for precise landing animation timing
    // team for team-based modes
    pub team: Team,
    // player's currently assigned primary weapon (knife is implicitly available)
    pub current_weapon: String,

    // bot shit
    pub is_bot: bool,
    pub is_silent: bool, // no footstep sounds
    // whether server auto-respawn loop should revive this player after death
    pub auto_respawn: bool,
    // Regen delay anchor: health won't regenerate until this instant has passed.
    pub regen_resume_at: Option<Instant>,
    // bots act like you're not there at all
    pub in_box: bool,
    // smoke break: the id everyone else sees this box under while it's boxed (hiders and decoys)
    // so a hunter can't tell from the packets which box is a human, see smoke_break/alias.rs
    pub smoke_alias: Option<u32>,
    /// When this player's last relayed `Shoot` went out, see `handlers::shoot`.
    pub last_shot_at: Option<Instant>,
}

impl Player {
    pub fn new(id: u32, username: String) -> Player {
        Player {
            id,
            username,
            position: (0.0, 0.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            emote: 0,
            emote_since: Instant::now(),
            health: 125,
            max_health: 125,
            is_alive: true,
            kills: 0,
            deaths: 0,
            gun_level: 1,
            last_activity: Instant::now(),
            death_time: None,
            world: WorldId::Lobby, // start in the lobby by default
            post_teleport_freeze_until: None,

            is_sprinting: false,
            is_ads: false,
            is_crouched: false,
            is_airborne: false,
            is_prone: false,
            is_sliding: false,
            evt_jump_start: false,
            evt_landed: false,
            team: Team::Spectator,
            current_weapon: "Knife".to_string(),
            is_bot: false,
            is_silent: false,
            auto_respawn: true,
            regen_resume_at: None,
            in_box: false,
            smoke_alias: None,
            last_shot_at: None,
        }
    }

    /// Whether `self` fights `other` in a match. Team modes put everyone on
    /// Red or Blue; free-for-all modes (Gun Game) leave everyone teamless, so
    /// a teamless player fights anyone. A teamless player is never a target
    /// for someone on a team.
    pub fn is_hostile_to(&self, other: &Player) -> bool {
        if self.id == other.id {
            return false;
        }
        if self.team == Team::Spectator {
            return true;
        }
        other.team != self.team && other.team != Team::Spectator
    }

    /// The emote others see at `now`: none once dead or past EMOTE_MAX (the client's own cap is only a courtesy).
    pub fn active_emote(&self, now: Instant) -> u8 {
        if self.is_alive && now.saturating_duration_since(self.emote_since) < EMOTE_MAX { self.emote } else { EMOTE_NONE }
    }

    /// In the maze and still in its post-teleport freeze at `now`: may not
    /// move or shoot (the damage it would deal is refused too).
    pub fn spawn_frozen(&self, now: Instant) -> bool {
        self.world == WorldId::Maze && self.post_teleport_freeze_until.is_some_and(|t| t > now)
    }
}

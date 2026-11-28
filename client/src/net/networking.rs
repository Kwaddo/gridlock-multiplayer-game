use macroquad::prelude::*;
use transport::Link;

use crate::net::player_sync::{take_info, take_state, PlayerInfoCache, SelfState, StateSnapshot};
use crate::net::protocols::{
    CardboardBox, ClientMsg, LobbySettings, ServerMsg, SmokeRound, SmokeScore, SndRound, LEAVE_TIMED_OUT,
    START_DENIED_ENDING, START_DENIED_NOT_HOST, START_DENIED_STARTING, START_DENIED_TOO_FEW,
};
use crate::types::maze::{CeilingLightInfo, Maze, Prop, PropKind, Room};
use crate::types::world::WorldId;

pub const MAZE_CELL_SIZE: f32 = 1.8;
pub const MAZE_WALL_HEIGHT: f32 = 2.4;

pub struct NetUpdate {
    pub maze: Option<(Maze, Vec3)>,
    /// The other players in the poll's latest `MSG_STATE`.
    pub players: Option<StateSnapshot>,
    /// `MSG_PLAYER_INFO` changed the cache (`PlayingState::player_info`).
    pub player_info_changed: bool,
    // world_change: when a player is teleported between worlds. the tuple contains
    // (world, spawn_coordinates, freeze_secs, optional_authoritative_match_timer)
    // timer is encoded as big-endian u16 seconds
    pub world_change: Option<(WorldId, Vec3, Option<u8>, Option<u16>)>,
    pub broken_walls: Option<Vec<(u8, u8)>>,
    pub damage_taken: Option<(f32, Option<u32>, bool)>, // (damage amount, attacker_id)
    pub kill_feed: Option<Vec<(u32, u32, String, bool)>>, // (killer_id, victim_id, weapon, headshot)
    pub respawn_pos: Option<Vec3>,                // (x, y, z)
    pub respawn_fallback: Option<bool>,           // true if server fell back to teleporter
    pub lobby_console_message: Option<String>,
    pub match_join_announce: Option<String>,
    pub match_start_countdown: Option<u8>,
    pub match_time_left: Option<u16>,
    pub match_end_winner: Option<String>,
    pub match_end_countdown: Option<u8>,
    pub player_list: Option<Vec<(u32, String, u32, u32, WorldId, bool, u8, u8, String, bool)>>, // (id, name, kills, deaths, world, alive, gun_level, team, weapon, is_bot)
    pub self_kills: Option<u32>,
    pub self_gun_level: Option<u8>,
    pub self_hp: Option<f32>,
    pub self_max_hp: Option<f32>,
    pub match_mode: Option<u8>,
    pub self_freeze_secs: Option<u8>,
    /// (shooter, start, end) of each shot a bot or another player fired (`MSG_SHOTS`)
    pub shots: Option<Vec<(u32, Vec3, Vec3)>>,
    pub bot_alerts: Vec<(u32, u8)>, // (bot id, BOT_ALERT_*): bots that just noticed us
    // every box in one world, the whole list each time
    pub boxes: Option<(WorldId, Vec<CardboardBox>)>, // (shooter, start, end), before this the shooter was dropped
    pub lobby_leader_id: Option<u32>,         // host player ID (0 = none)
    pub lobby_settings: Option<LobbySettings>, // the host's lobby console choices
    pub match_status: Option<u8>,             // MATCH_STATUS_*
    pub team_score: Option<TeamScore>,        // team modes: kills per team
    pub death: bool,                          // You died
    pub death_killer_id: Option<u32>,         // who killed us (from MSG_DEATH)
    pub death_weapon: Option<String>,         // weapon used to kill us (from MSG_DEATH)

    // S&D round state
    pub snd_round_state: Option<SndRoundState>,
    pub smoke_round: Option<SmokeRound>,
    pub smoke_coins: Option<Vec<(f32, f32, f32)>>,
    pub smoke_scores: Option<Vec<SmokeScore>>,
    pub smoke_coin_taken: Option<(f32, f32, f32)>,
    pub smoke_gold_coin: Option<Option<((f32, f32, f32), f32)>>,
    pub smoke_golden: Option<Vec<u32>>,
    pub smoke_dots: Option<Vec<((f32, f32, f32), bool)>>,
    // (shooter, found or 0 for a decoy, red handed, points it cost), oldest first
    pub smoke_feed: Vec<(u32, u32, bool, i16)>,

    // chat lines and join/leave notices, oldest first
    pub chat: Vec<ChatEvent>,

    // true if poll_updates read at least one packet from the socket during this call
    pub received_any: bool,
}

/// Kills each team has scored this match, and how many win it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamScore {
    pub red: u16,
    pub blue: u16,
    pub to_win: u16,
}

/// A chat-feed entry decoded from the server.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatEvent {
    /// A player's line.
    Line { name: String, text: String },
    /// From the server: joins, leaves, match events.
    Notice(String),
}

/// Parsed S&D round state from the server
pub struct SndRoundState {
    pub round: u8,
    pub max_rounds: u8,
    pub red_wins: u8,
    pub blue_wins: u8,
    pub phase: u8,
    pub attacking_team: u8,
    pub bomb_carrier_id: u32,
    pub bomb_dropped: Option<(f32, f32, f32)>,
    pub bomb_site: (f32, f32, f32),
    pub bomb_planted: bool,
    pub plant_progress: f32,
    pub defuse_progress: f32,
    pub phase_timer: f32,
}

pub fn send_position(link: &mut dyn Link, position: Vec3, yaw: f32) {
    let pos_msg = ClientMsg::Position {
        position: (position.x, position.y, position.z),
        yaw,
        state_flags: None,
        event_flags: None,
        pitch: None,
        emote: None,
    }
    .encode();
    link.send(&pos_msg);
}

/// Read every packet waiting on `link`. `info` keeps what `MSG_PLAYER_INFO`
/// said across polls; our own kills, gun level and max health come from it.
pub fn poll_updates(link: &mut dyn Link, player_id: u32, info: &mut PlayerInfoCache) -> NetUpdate {
    let mut me = SelfState::default();
    let mut my_info_changed = false;
    let mut update = NetUpdate {
        maze: None,
        players: None,
        player_info_changed: false,
        world_change: None,
        broken_walls: None,
        damage_taken: None,
        kill_feed: None,
        respawn_pos: None,
        respawn_fallback: None,
        lobby_console_message: None,
        match_join_announce: None,
        match_start_countdown: None,
        match_time_left: None,
        match_end_winner: None,
        match_end_countdown: None,
        player_list: None,
        self_kills: None,
        self_gun_level: None,
        self_hp: None,
        self_max_hp: None,
        match_mode: None,
        death: false,
        death_killer_id: None,
        death_weapon: None,
        snd_round_state: None,
        smoke_round: None,
        smoke_coins: None,
        smoke_scores: None,
        smoke_coin_taken: None,
        smoke_gold_coin: None,
        smoke_golden: None,
        smoke_dots: None,
        smoke_feed: Vec::new(),
        received_any: false,
        self_freeze_secs: None,
        shots: None,
        bot_alerts: Vec::new(),
        boxes: None,
        lobby_leader_id: None,
        lobby_settings: None,
        match_status: None,
        team_score: None,
        chat: Vec::new(),
    };

    for packet in link.recv() {
        // mark that we received at least one packet during this poll
        update.received_any = true;

        let Some(msg) = ServerMsg::decode(&packet) else {
            continue;
        };
        match msg {
            ServerMsg::Maze(layout) => {
                let rooms = layout
                    .rooms
                    .iter()
                    .map(|r| Room { x: r.x, y: r.y, w: r.w, h: r.h })
                    .collect();
                let props = layout
                    .props
                    .iter()
                    .filter_map(|p| PropKind::from_u8(p.kind).map(|kind| Prop { kind, x: p.x, y: p.y }))
                    .collect();
                let ceiling_lights = layout
                    .lights
                    .iter()
                    .map(|l| CeilingLightInfo { x: l.x, y: l.y, variant: l.variant })
                    .collect();
                let mut maze = Maze {
                    width: layout.width,
                    height: layout.height,
                    cells: layout.cells,
                    cell_size: MAZE_CELL_SIZE,
                    wall_height: MAZE_WALL_HEIGHT,
                    teleporter: layout.teleporter,
                    rooms,
                    props,
                    ceiling_lights,
                    breakable_walls: std::collections::HashMap::new(),
                    broken_wall_scars: std::collections::HashSet::new(),
                };
                maze.spawn_breakable_walls();
                let spawn = maze.teleporter_world();
                update.maze = Some((maze, spawn));
            }
            ServerMsg::State { world, players } => {
                take_state(&mut update.players, &mut me, player_id, world, players);
            }
            ServerMsg::PlayerInfo(entries) => {
                let (any, mine) = take_info(info, player_id, entries);
                update.player_info_changed |= any;
                my_info_changed |= mine;
            }
            ServerMsg::WorldChange { world, spawn, mode, freeze_secs, match_timer } => {
                let world = WorldId::from_u8(world).unwrap_or(WorldId::Lobby);
                // mode/freeze/timer only appear when entering the maze; the timer is an
                // authoritative starting value so the UI is correct even if
                // MSG_MATCH_TIMER broadcasts are dropped or reordered.
                if mode.is_some() {
                    update.match_mode = mode;
                }
                update.world_change =
                    Some((world, vec3(spawn.0, spawn.1, spawn.2), freeze_secs, match_timer));
            }
            ServerMsg::StartDenied { reason } => {
                let msg = match reason {
                    Some(START_DENIED_NOT_HOST) => "Only the host can start the game",
                    Some(START_DENIED_STARTING) => "Match is starting: you will join it",
                    Some(START_DENIED_ENDING) => "Match is ending: wait for the next one",
                    Some(START_DENIED_TOO_FEW) => "Smoke Break needs at least 2 players",
                    _ => "Match already running and full",
                };
                update.lobby_console_message = Some(msg.to_string());
            }
            ServerMsg::LobbyLeader { id } => {
                update.lobby_leader_id = Some(id);
            }
            ServerMsg::MatchStatus { status } => {
                update.match_status = Some(status);
            }
            ServerMsg::LobbySettings(settings) => {
                update.lobby_settings = Some(settings);
            }
            ServerMsg::TeamScore { red, blue, to_win } => {
                update.team_score = Some(TeamScore { red, blue, to_win });
            }
            ServerMsg::MatchJoined { name, .. } => {
                update.match_join_announce = Some(format!("{} joined the match", name));
            }
            ServerMsg::MatchCountdown { secs, mode } => {
                update.match_start_countdown = Some(secs);
                if mode.is_some() {
                    update.match_mode = mode;
                }
            }
            ServerMsg::MatchTimer { secs } => {
                update.match_time_left = Some(secs);
            }
            ServerMsg::MatchEnd { winner_name, countdown, .. } => {
                update.match_end_winner = Some(winner_name);
                if countdown.is_some() {
                    update.match_end_countdown = countdown;
                }
            }
            ServerMsg::PlayerList(entries) => {
                let list = entries
                    .into_iter()
                    .map(|e| {
                        let world = WorldId::from_u8(e.world).unwrap_or(WorldId::Lobby);
                        (
                            e.id, e.name, e.kills, e.deaths, world, e.alive, e.gun_level, e.team,
                            e.weapon, e.is_bot,
                        )
                    })
                    .collect();
                update.player_list = Some(list);
            }
            // Older hosts still send their asset list; the game loads from its
            // own manifest (app::asset_loader::load_manifest) instead.
            ServerMsg::Assets { .. } => {}
            ServerMsg::WallBroken { x, y } => {
                if let Some(ref mut walls) = update.broken_walls {
                    walls.push((x, y));
                } else {
                    update.broken_walls = Some(vec![(x, y)]);
                }
            }
            ServerMsg::Damage { amount, attacker_id, stun } => {
                update.damage_taken = Some((amount, Some(attacker_id), stun));
            }
            ServerMsg::KillFeed { killer_id, victim_id, weapon, headshot } => {
                // headshot carried along for the death chooser, before this the feed had no idea
                if let Some(ref mut feed) = update.kill_feed {
                    feed.push((killer_id, victim_id, weapon, headshot));
                } else {
                    update.kill_feed = Some(vec![(killer_id, victim_id, weapon, headshot)]);
                }
            }
            ServerMsg::Death { killer_id, weapon } => {
                update.death = true;
                update.death_killer_id = Some(killer_id);
                update.death_weapon = Some(weapon);
            }
            ServerMsg::Respawn { position, kind } => {
                update.respawn_pos = Some(vec3(position.0, position.1, position.2));
                if let Some(kind) = kind {
                    update.respawn_fallback = Some(kind == 1);
                }
            }
            ServerMsg::SndRoundState(s) => {
                let bomb_dropped = dropped_bomb(&s);
                update.snd_round_state = Some(SndRoundState {
                    round: s.round,
                    max_rounds: s.max_rounds,
                    red_wins: s.red_wins,
                    blue_wins: s.blue_wins,
                    phase: s.phase,
                    attacking_team: s.attacking_team,
                    bomb_carrier_id: s.bomb_carrier_id,
                    bomb_dropped,
                    bomb_site: s.bomb_site,
                    bomb_planted: s.bomb_planted,
                    plant_progress: s.plant_progress,
                    defuse_progress: s.defuse_progress,
                    phase_timer: s.phase_timer,
                });
            }
            ServerMsg::Chat { from_id, name, text } => {
                update.chat.push(if from_id == 0 {
                    ChatEvent::Notice(text)
                } else {
                    ChatEvent::Line { name, text }
                });
            }
            ServerMsg::PlayerJoined { name, .. } => {
                update.chat.push(ChatEvent::Notice(format!("{} joined the game", name)));
            }
            ServerMsg::PlayerLeft { name, reason, .. } => {
                let how = if reason == LEAVE_TIMED_OUT { "timed out" } else { "left the game" };
                update.chat.push(ChatEvent::Notice(format!("{} {}", name, how)));
            }
            ServerMsg::Shots(fired) => {
                let shots = update.shots.get_or_insert_with(Vec::new);
                shots.extend(fired.iter().map(|s| {
                    (s.shooter_id, vec3(s.start.0, s.start.1, s.start.2), vec3(s.end.0, s.end.1, s.end.2))
                }));
            }
            ServerMsg::BotAlert { bot_id, level } => update.bot_alerts.push((bot_id, level)),
            ServerMsg::Boxes { world, boxes } => {
                update.boxes = Some((WorldId::from_u8(world).unwrap_or(WorldId::Lobby), boxes));
            }
            ServerMsg::SmokeRound(round) => update.smoke_round = Some(round),
            ServerMsg::SmokeCoins(coins) => update.smoke_coins = Some(coins),
            ServerMsg::SmokeScores(scores) => update.smoke_scores = Some(scores),
            ServerMsg::SmokeCoinTaken { at } => update.smoke_coin_taken = Some(at),
            ServerMsg::SmokeGoldCoin(coin) => update.smoke_gold_coin = Some(coin),
            ServerMsg::SmokeGolden(ids) => update.smoke_golden = Some(ids),
            ServerMsg::SmokeDots(dots) => update.smoke_dots = Some(dots),
            ServerMsg::SmokeFeed { shooter, target, red_handed, points } => {
                update.smoke_feed.push((shooter, target, red_handed, points))
            }
            _ => {}
        }
    }

    // Our own entry, as each state used to carry all of it.
    if me.seen {
        update.self_hp = me.health.map(f32::from);
        update.self_freeze_secs = me.freeze_secs;
        update.death |= me.died;
    }
    if me.seen || my_info_changed {
        if let Some(mine) = info.get(&player_id) {
            // own kills for the local UI/scoreboard
            update.self_kills = Some(mine.kills);
            update.self_gun_level = Some(mine.gun_level);
            update.self_max_hp = Some(mine.max_health as f32);
        }
    }

    update
}

/// Where the bomb lies on the floor, only when the server says it was
/// dropped. No carrier alone does not mean dropped: a round without a human
/// attacker has no bomb at all, and that used to show one at the origin.
fn dropped_bomb(s: &SndRound) -> Option<(f32, f32, f32)> {
    (s.bomb_dropped && s.bomb_carrier_id == 0 && !s.bomb_planted).then_some(s.bomb_pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(bomb_carrier_id: u32, bomb_dropped: bool) -> SndRound {
        SndRound {
            round: 1,
            max_rounds: 7,
            red_wins: 0,
            blue_wins: 0,
            phase: 1,
            attacking_team: 1,
            bomb_carrier_id,
            bomb_pos: (4.0, 0.0, 6.0),
            bomb_site: (10.0, 0.0, 10.0),
            bomb_planted: false,
            plant_progress: 0.0,
            defuse_progress: 0.0,
            phase_timer: 60.0,
            bomb_dropped,
        }
    }

    #[test]
    fn only_a_bomb_the_server_dropped_is_shown() {
        assert_eq!(dropped_bomb(&round(0, true)), Some((4.0, 0.0, 6.0)));
        // nobody carries it and it was not dropped: no bomb this round
        assert_eq!(dropped_bomb(&round(0, false)), None);
        assert_eq!(dropped_bomb(&round(3, false)), None);
    }
}

use std::collections::HashMap;
use crate::net::{Outbox, Packet, PeerId};
use platform::Instant;

use crate::player::{Player, WorldId};
use crate::protocols::*;
use crate::server::smoke_break;

/// Send one packet to every human player.
pub fn to_humans(socket: &Outbox, players: &HashMap<PeerId, Player>, msg: &[u8]) {
    let msg = Packet::from(msg);
    for (addr, p) in players.iter() {
        if !p.is_bot {
            socket.send_shared(&msg, *addr);
        }
    }
}

/// Height above a shooter's feet that a relayed tracer starts at (about the
/// gun), for bots' and players' shots alike.
pub const SHOT_START_HEIGHT: f32 = 1.2;

/// Shots per `MSG_SHOTS` packet: 20 bytes each, so one stays under 1100 bytes.
pub const MAX_SHOTS_PER_PACKET: usize = 50;

/// Send `shots` as one `MSG_SHOTS` to every human in `world`, encoded once.
/// A player gets their own shots back too: their client drew them when it
/// fired and drops its own id.
pub fn shots_to_world(socket: &Outbox, players: &HashMap<PeerId, Player>, world: WorldId, shots: Vec<Shot>) {
    let msg = Packet::from(ServerMsg::Shots(shots).encode());
    for (addr, p) in players.iter() {
        if !p.is_bot && p.world == world {
            socket.send_shared(&msg, *addr);
        }
    }
}

/// Shots waiting to go out, by world. Players' shots wait here for the next
/// bot tick and go out with the bots' shots of that tick: one `MSG_SHOTS` per
/// world per bot tick (more only past `MAX_SHOTS_PER_PACKET`), not one send
/// per shot. Bots' and players' shots look the same.
#[derive(Default)]
pub struct ShotQueue {
    // nearly always one world (the maze), so a short list
    batches: Vec<(WorldId, Vec<Shot>)>,
}

impl ShotQueue {
    pub fn push(&mut self, world: WorldId, shot: Shot) {
        match self.batches.iter_mut().find(|(w, _)| *w == world) {
            Some((_, batch)) => batch.push(shot),
            None => self.batches.push((world, vec![shot])),
        }
    }

    /// Send every queued shot to the humans in its world, and empty the queue.
    pub fn flush(&mut self, socket: &Outbox, players: &HashMap<PeerId, Player>) {
        for (world, mut batch) in self.batches.drain(..) {
            while batch.len() > MAX_SHOTS_PER_PACKET {
                let rest = batch.split_off(MAX_SHOTS_PER_PACKET);
                shots_to_world(socket, players, world, batch);
                batch = rest;
            }
            if !batch.is_empty() {
                shots_to_world(socket, players, world, batch);
            }
        }
    }
}

/// Send the full connected player list to a single destination
#[allow(dead_code)]
pub fn send_player_list(
    socket: &Outbox,
    players: &HashMap<PeerId, Player>,
    dest: PeerId,
) {
    let _ = socket.send_to(&player_list_msg(players), dest);
}

fn player_list_msg(players: &HashMap<PeerId, Player>) -> Vec<u8> {
    let entries = players
        .iter()
        .filter(|(peer, _)| !smoke_break::is_decoy(**peer))
        .map(|(_, p)| PlayerListEntry {
            id: p.id,
            name: p.username.clone(),
            kills: p.kills,
            deaths: p.deaths,
            world: p.world.as_u8(),
            alive: p.is_alive,
            gun_level: p.gun_level as u8,
            team: p.team.as_u8(),
            weapon: p.current_weapon.clone(),
            is_bot: p.is_bot,
        })
        .collect();
    ServerMsg::PlayerList(entries).encode()
}

/// Broadcast updated player list to every connected client.
/// The host indicator (`LobbyLeader`) goes out on its own when it changes
/// (`Server::sync_lobby_leader`), not with every list.
///
/// A list owed for an earlier score change ([`player_list_changed`]) goes out
/// with this one.
pub fn broadcast_player_list(socket: &Outbox, players: &HashMap<PeerId, Player>) {
    socket.set_player_list_stale(false);
    // Build the message once; the content is identical for every receiver.
    let msg = Packet::from(player_list_msg(players));

    for (addr, p) in players.iter() {
        if p.is_bot {
            continue;
        }
        socket.send_shared(&msg, *addr);
    }
}

/// Kills, deaths or gun levels changed: the list goes out from the tick
/// (`Server::flush_player_list`), at most every `PLAYER_LIST_MIN_GAP`, so a
/// burst of kills sends one list instead of one each. Only the scoreboards
/// read these from the list; the kill feed, own kills and gun level, and
/// who is dead all travel in their own messages at once.
pub fn player_list_changed(socket: &Outbox) {
    socket.set_player_list_stale(true);
}

/// The host's player id, 0 for none.
pub fn lobby_leader_id(players: &HashMap<PeerId, Player>) -> u32 {
    crate::server::game::host_addr(players)
        .and_then(|addr| players.get(&addr))
        .map(|p| p.id)
        .unwrap_or(0)
}

/// Send the host's player id to one player (one who just joined).
pub fn send_lobby_leader(socket: &Outbox, players: &HashMap<PeerId, Player>, to: PeerId) {
    let _ = socket.send_to(&ServerMsg::LobbyLeader { id: lobby_leader_id(players) }.encode(), to);
}

/// Broadcast authoritative match-time remaining (seconds) to all connected clients
pub fn broadcast_match_timer(
    socket: &Outbox,
    players: &HashMap<PeerId, Player>,
    secs: u16,
) {
    let msg = Packet::from(ServerMsg::MatchTimer { secs }.encode());
    for (addr, p) in players.iter() {
        if p.is_bot {
            continue;
        }
        socket.send_shared(&msg, *addr);
    }
}

/// Move all players to Lobby and optionally reset per-match scores/state
pub fn move_all_players_to_lobby(
    socket: &Outbox,
    players: &mut HashMap<PeerId, Player>,
    reset_scores: bool,
) {
    // Build the world-change-to-lobby message once; coords are the same for everyone.
    let wc = Packet::from(
        ServerMsg::WorldChange {
            world: WorldId::Lobby.as_u8(),
            spawn: (0.0, 0.0, 0.0),
            mode: None,
            freeze_secs: None,
            match_timer: None,
        }
        .encode(),
    );

    for (addr, p) in players.iter_mut() {
        if p.is_bot {
            continue;
        }
        p.world = WorldId::Lobby;
        p.position = (0.0_f32, 0.0_f32, 0.0_f32);
        if reset_scores {
            p.is_alive = true;
            p.health = p.max_health;
            p.kills = 0;
            p.gun_level = 1;
            p.death_time = None;
        }
        socket.send_shared(&wc, *addr);
    }

    crate::server::game::auto_assign_lobby_teams(players);
    broadcast_state(socket, players);
    broadcast_player_list(socket, players);
}

/// Send a full `MSG_STATE` to every receiver; the message is tailored so that each
/// client only receives updates about players in its own world.
///
/// One-shot movement events are left out: they go out once, with the periodic
/// broadcast in `Server::tick` ([`broadcast_state_with_events`]), which then
/// clears them. Sending them here too would replay them on the next tick.
pub fn broadcast_state(socket: &Outbox, players: &HashMap<PeerId, Player>) {
    send_state(socket, players, false, true);
}

/// [`broadcast_state`] including pending movement events; the caller clears
/// them for the worlds that were sent. With `lobby` false, receivers in the
/// lobby get nothing this time.
pub fn broadcast_state_with_events(socket: &Outbox, players: &HashMap<PeerId, Player>, lobby: bool) {
    send_state(socket, players, true, lobby);
}

fn send_state(socket: &Outbox, players: &HashMap<PeerId, Player>, include_events: bool, lobby: bool) {
    let now = Instant::now();
    // The message depends on the receiver's world and, in Smoke Break, on whether
    // the receiver is in a box itself (it gets its own entry under its real id,
    // everyone else's box under an alias). Everyone else shares one copy per world:
    // encode it once and send the same bytes to everyone who shares it.
    let mut shared: Vec<(WorldId, Option<PeerId>, Packet)> = Vec::with_capacity(2);

    for (recv_addr, receiver) in players.iter() {
        if receiver.is_bot || (!lobby && receiver.world == WorldId::Lobby) {
            continue;
        }
        let me = receiver.smoke_alias.map(|_| *recv_addr);
        let at = match shared.iter().position(|(w, m, _)| *w == receiver.world && *m == me) {
            Some(at) => at,
            None => {
                let msg = state_msg(players, receiver.world, me, include_events, now);
                shared.push((receiver.world, me, msg.into()));
                shared.len() - 1
            }
        };
        socket.send_shared(&shared[at].2, *recv_addr);
    }
}

/// The encoded `MSG_STATE` for a receiver in `world`: every player in that
/// world, in the map's iteration order. A Smoke Break box other than the
/// receiver's own (`me`) goes last, under its alias, in alias order.
pub(crate) fn state_msg(
    players: &HashMap<PeerId, Player>,
    world: WorldId,
    me: Option<PeerId>,
    include_events: bool,
    now: Instant,
) -> Vec<u8> {
    // sized for everyone up front: a filtered collect starts empty and regrows
    let mut entries = Vec::with_capacity(players.len());
    let mut masked = Vec::new();
    for (peer, p) in players.iter().filter(|(_, p)| p.world == world) {
        match smoke_break::alias_for(*peer, p, me) {
            Some(alias) => masked.push(smoke_break::masked_state(p, alias)),
            None => entries.push(player_state(p, include_events, now)),
        }
    }
    // where an entry sits in the list must not say whose it is either
    masked.sort_by_key(|e| e.id);
    entries.append(&mut masked);
    ServerMsg::State { world: world.as_u8(), players: entries }.encode()
}

/// One player's `MSG_STATE` entry. What rarely changes goes in `MSG_PLAYER_INFO`.
pub(crate) fn player_state(player: &Player, include_events: bool, now: Instant) -> PlayerState {
    let mut state_flags = 0u8;
    if player.is_sprinting { state_flags |= FLAG_SPRINTING; }
    if player.is_crouched  { state_flags |= FLAG_CROUCHING; }
    if player.is_ads       { state_flags |= FLAG_ADS; }
    if player.is_airborne  { state_flags |= FLAG_AIRBORNE; }
    if player.is_prone     { state_flags |= FLAG_PRONE; }
    if player.is_sliding   { state_flags |= FLAG_SLIDING; }
    if player.is_bot       { state_flags |= FLAG_IS_BOT; }
    if player.is_silent    { state_flags |= FLAG_SILENT; }

    let mut event_flags = 0u8;
    if include_events {
        if player.evt_jump_start { event_flags |= EVT_JUMP_START; }
        if player.evt_landed     { event_flags |= EVT_LANDED; }
    }

    let freeze_secs: u8 = match player.post_teleport_freeze_until {
        Some(t) if t > now => t.saturating_duration_since(now).as_secs().min(255) as u8,
        _ => 0u8,
    };

    PlayerState {
        id: player.id,
        position: player.position,
        yaw: player.yaw,
        // before this pitch was tracked (bots even set it) but never sent, so nobody saw anyone look up or down
        // bots aim with - = up (bot/manager.rs), the wire and clients use + = up, flip theirs
        // before this bots bent down when aiming up
        pitch: if player.is_bot { -player.pitch } else { player.pitch },
        state_flags,
        event_flags,
        health: player.health.min(u16::MAX as u32) as u16,
        alive: player.is_alive,
        freeze_secs,
        emote: if player.is_alive { player.emote } else { EMOTE_NONE },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::BOT_PEER_BASE;
    use crate::player::Team;
    use std::time::Duration;

    /// The previous `send_state`: one message built and encoded per receiver.
    fn per_receiver(players: &HashMap<PeerId, Player>, include_events: bool) -> Vec<(PeerId, Packet)> {
        let now = Instant::now();
        let mut out = Vec::new();
        for (recv_addr, receiver) in players.iter() {
            if receiver.is_bot {
                continue;
            }
            let entries = players
                .values()
                .filter(|p| p.world == receiver.world)
                .map(|p| player_state(p, include_events, now))
                .collect();
            let world = receiver.world.as_u8();
            out.push((*recv_addr, ServerMsg::State { world, players: entries }.encode().into()));
        }
        out
    }

    #[test]
    fn shared_per_world_state_equals_per_receiver_state() {
        let mut players = HashMap::new();
        for i in 0..12u32 {
            let bot = i % 4 == 3;
            let addr = if bot { PeerId(BOT_PEER_BASE + i) } else { PeerId(i + 1) };
            let mut p = Player::new(i + 1, format!("player{}", i));
            p.is_bot = bot;
            p.world = if i % 3 == 0 { WorldId::Lobby } else { WorldId::Maze };
            p.team = if i % 2 == 0 { Team::Red } else { Team::Blue };
            p.position = (i as f32 * 1.5, 0.25, -(i as f32));
            p.yaw = i as f32 * 0.3;
            p.kills = i;
            p.is_sprinting = i % 2 == 1;
            p.is_crouched = i % 5 == 0;
            p.is_alive = i != 7;
            p.evt_jump_start = i % 3 == 1;
            p.evt_landed = i % 4 == 2;
            p.current_weapon = if i % 2 == 0 { "M4A1".into() } else { "Shotgun".into() };
            // far enough off that both versions round it the same
            p.post_teleport_freeze_until = (i % 4 == 1).then(|| Instant::now() + Duration::from_millis(5500));
            players.insert(addr, p);
        }
        for include_events in [false, true] {
            let outbox = Outbox::default();
            send_state(&outbox, &players, include_events, true);
            let shared = outbox.drain();
            assert_eq!(shared, per_receiver(&players, include_events));
            assert_eq!(shared.len(), players.values().filter(|p| !p.is_bot).count());

            // without the lobby: the same packets, less the lobby receivers'
            send_state(&outbox, &players, include_events, false);
            let maze_only: Vec<_> = per_receiver(&players, include_events)
                .into_iter()
                .filter(|(addr, _)| players[addr].world != WorldId::Lobby)
                .collect();
            assert!(!maze_only.is_empty());
            assert_eq!(outbox.drain(), maze_only);
        }
    }

    #[test]
    fn emote_is_relayed_only_while_alive() {
        let mut p = Player::new(1, "a".into());
        p.emote = 3;
        assert_eq!(player_state(&p, false, Instant::now()).emote, 3);
        p.is_alive = false;
        assert_eq!(player_state(&p, false, Instant::now()).emote, EMOTE_NONE);
    }
}

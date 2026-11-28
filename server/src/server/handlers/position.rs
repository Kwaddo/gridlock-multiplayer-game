use std::collections::HashMap;
use crate::net::{Outbox, PeerId};
use platform::Instant;

use crate::player::Player;
use crate::player::WorldId;
use crate::protocols::*;

/// Handler for movement updates sent by clients.
pub fn handle_position(
    _socket: &Outbox,
    players: &mut HashMap<PeerId, Player>,
    src_addr: PeerId,
    (x, y, z): (f32, f32, f32),
    yaw: f32,
    state_flags: Option<u8>,
    event_flags: Option<u8>,
    pitch: Option<f32>,
    emote: Option<u8>,
) {

    let Some(player) = players.get_mut(&src_addr) else { return };
    let now = Instant::now();
    // If the *player* is currently in their per-player post-teleport freeze,
    // ignore movement updates from that player so they remain stationary.
    if player
        .post_teleport_freeze_until
        .map_or(false, |t| t > now)
        && player.world == WorldId::Maze
    {
        player.last_activity = now;
        return;
    }

    player.position = (x, y, z);
    player.yaw = yaw;
    if let Some(pitch) = pitch {
        player.pitch = pitch; // older clients dont send it, theirs stays level
    }
    if let Some(e) = emote {
        let e = if e <= EMOTE_COUNT { e } else { EMOTE_NONE };
        if e != player.emote {
            player.emote = e;
            player.emote_since = now;
        }
    }
    player.last_activity = now;

    if let Some(state_flags) = state_flags {
        player.is_sprinting = (state_flags & FLAG_SPRINTING) != 0;
        player.is_crouched = (state_flags & FLAG_CROUCHING) != 0;
        player.is_ads = (state_flags & FLAG_ADS) != 0;
        player.is_airborne = (state_flags & FLAG_AIRBORNE) != 0;
        player.is_prone = (state_flags & FLAG_PRONE) != 0;
        player.is_sliding = (state_flags & FLAG_SLIDING) != 0;
    }
    if let Some(event_flags) = event_flags {
        // Kept until the next state broadcast sends them (see Server::tick).
        player.evt_jump_start |= (event_flags & EVT_JUMP_START) != 0;
        player.evt_landed |= (event_flags & EVT_LANDED) != 0;
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::Duration;

    fn send(players: &mut HashMap<PeerId, Player>, peer: PeerId, e: u8) {
        handle_position(&Outbox::default(), players, peer, (0.0, 0.0, 0.0), 0.0, None, None, None, Some(e));
    }

    #[test]
    fn emote_ids_are_clamped_and_expire() {
        let peer = PeerId(1);
        let mut players = HashMap::from([(peer, Player::new(1, "a".into()))]);
        send(&mut players, peer, EMOTE_COUNT);
        assert_eq!(players[&peer].emote, EMOTE_COUNT);
        for bad in [EMOTE_COUNT + 1, 255] {
            send(&mut players, peer, EMOTE_COUNT);
            send(&mut players, peer, bad);
            assert_eq!(players[&peer].emote, EMOTE_NONE);
        }
        send(&mut players, peer, 1);
        let p = &players[&peer];
        assert_eq!(p.active_emote(Instant::now()), 1);
        assert_eq!(p.active_emote(Instant::now() + Duration::from_secs(6)), EMOTE_NONE);
    }
}

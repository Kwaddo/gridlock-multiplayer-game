mod overlays;
mod snd_markers;

use crate::core::GameConfig;
use crate::types::maze::Maze;
use crate::types::world::WorldId;
use crate::ui::hud::draw_hud;

use macroquad::prelude::*;

use super::PlayingState;

impl PlayingState {
    pub fn render(
        &mut self,
        config: &mut GameConfig,
        username: &str,
        player_id: u32,
        maze: Option<&Maze>,
    ) {
        // hit effects are view only, a kill's hitstop slows them and never the game
        self.hit_fx.tick(get_frame_time());
        self.update_head_bob(get_frame_time());
        let camera = self.build_camera(config, maze);
        // update cached shapes first, so every camera below only reads
        self.bake_bullet_holes();
        // your body's colour, your player colour alive, white as a corpse, same as before
        self.self_body.color = if self.is_dead {
            WHITE
        } else {
            crate::types::player::OtherPlayer::color_for_id(player_id)
        };
        let live_mirrors = self.render_mirror_pass(&camera, maze);
        // Team Deathmatch in progress: the score bar takes the top of the screen
        let tdm_bar = self.team_score.filter(|_| {
            self.match_mode == Some(crate::net::protocols::MODE_TEAM_DEATHMATCH)
                && self.current_world == WorldId::Maze
        });

        clear_background(Color::from_rgba(16, 20, 28, 255));
        set_camera(&camera);

        // the 3D world, then the mirrors on top of it
        self.draw_world(maze, camera.position);
        // third person while emoting, so your own body shows outside mirrors too
        if self.shows_own_body() {
            self.draw_self_avatar();
        }
        self.draw_mirrors(&live_mirrors);
        if self.dev_mode.ruler_active {
            if let (Some(mut start), Some(mut end)) = (self.dev_mode.ruler_start, self.dev_mode.ruler_end) {
                start.y = 0.02;
                end.y = 0.02;
                draw_line_3d(start, end, GREEN);

                let delta = end - start;
                let dist = delta.length();
                if dist > 0.001 {
                    let dir = delta / dist;
                    let tick_count = dist.floor() as i32;
                    for i in 0..=tick_count {
                        let p = start + dir * (i as f32);
                        let color = if i % 5 == 0 { YELLOW } else { ORANGE };
                        draw_line_3d(p, p + vec3(0.0, 0.20, 0.0), color);
                    }
                }
            }
        }

        set_default_camera();

        if self.current_world == WorldId::Lobby {
            self.draw_target_dummy_hud(&camera);
        }

        if self.dev_mode.ruler_active {
            if let (Some(start), Some(end)) = (self.dev_mode.ruler_start, self.dev_mode.ruler_end) {
                let dist = (end - start).length();
                let txt = format!("Ruler Distance: {:.2}", dist);
                draw_text_ex(
                    &txt,
                    16.0,
                    24.0,
                    crate::ui::fonts::text_params(18, Color::from_rgba(160, 240, 160, 255)),
                );
            }
        }

        self.draw_player_overhead(&camera, maze, player_id);
        self.draw_lobby_console_prompt();
        if !self.is_dead && !self.lobby_console_open && !self.smoke_mode() {
            self.draw_box_prompt();
        }
        self.draw_shooting_range_prompt();

        // Lobby console (Start Game) overlay
        self.draw_lobby_console(config, player_id);

        // Don't draw viewmodel while dead, emoting or when lobby console is open, and smoke break hiders get no gun
        if !self.is_dead && !self.lobby_console_open && self.cardboard.in_box.is_none() && !self.smoke_hiding() && !self.smoke_gun_locked() && self.emote_view_t() <= 0.0 {
            self.draw_viewmodel();
        }
        if self.box_eye_slot(config) {
            super::cardboard::draw_box_slit();
        }

        // When lobby console is open, suppress regular HUD (crosshair, minimap, status panels, etc.)
        if !self.lobby_console_open && !self.is_dead {
            // compute local team from connected_players (default spectator 0)
            let local_team = self
                .connected_players
                .iter()
                .find(|(id, ..)| *id == player_id)
                .map(|(_, _name, _kills, _deaths, _gl, team, _wep, _is_bot)| *team)
                .unwrap_or(0u8);

            draw_hud(
                username,
                player_id,
                self.position,
                self.yaw,
                &self.movement_state,
                &self.other_players,
                &self.weapons,
                &self.assets,
                // the kill marker takes the hit marker's place while it's up
                if self.hit_fx.kill_marker_on() { 0.0 } else { self.hit_marker_timer },
                self.hit_marker_headshot,
                // floating damage numbers are a setting, on by default
                if config.damage_numbers { &self.damage_numbers } else { &[] },
                self.hit_marker_pellet_mask,
                self.hp,
                self.max_hp,
                &self.kill_feed,
                // S&D times rounds, and the TDM score bar has the clock in it
                if self.match_mode == Some(crate::net::protocols::MODE_SEARCH_AND_DESTROY)
                    || self.match_mode == Some(crate::net::protocols::MODE_SMOKE_BREAK)
                    || tdm_bar.is_some()
                {
                    0.0
                } else {
                    self.match_time_left
                },
                self.damage_flash_timer,
                self.last_damage_attacker.as_deref(),
                maze,
                self.current_world,
                local_team,
                config,
                self.smoke_minimap(),
                self.smoke_hiding(),
                self.smoke_gun_locked() || self.emote_view_t() > 0.0, // out of first person a centre crosshair points nowhere
            );

            // where recent hits came from, around the crosshair
            self.draw_damage_indicators();
            // kill and headshot markers, wherever the crosshair shows
            if !self.smoke_hiding() && !self.smoke_gun_locked() {
                self.draw_hit_fx_hud();
            }
            // bots that just noticed us: over their heads, or on the screen's edge
            self.draw_bot_alerts(&camera);

            let dt = get_frame_time();
            if self.movement_state.is_stamina_depleted {
                self.stamina_depleted_vignette_alpha =
                    (self.stamina_depleted_vignette_alpha + dt * 2.0).min(1.0);
            } else {
                self.stamina_depleted_vignette_alpha =
                    (self.stamina_depleted_vignette_alpha - dt * 2.0).max(0.0);
            }

            if self.stamina_depleted_vignette_alpha > 0.0 {
                let pulse = ((get_time() as f32 * 4.0).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
                let alpha =
                    (self.stamina_depleted_vignette_alpha * (0.10 + 0.10 * pulse) * 255.0) as u8;
                let w = screen_width();
                let h = screen_height();
                let edge = (w.min(h) * 0.08).max(28.0);
                let col = Color::from_rgba(120, 20, 20, alpha);

                draw_rectangle(0.0, 0.0, w, edge, col);
                draw_rectangle(0.0, h - edge, w, edge, col);
                draw_rectangle(0.0, 0.0, edge, h, col);
                draw_rectangle(w - edge, 0.0, edge, h, col);
            }
        }

        if let Some(score) = tdm_bar {
            let local_team = self
                .connected_players
                .iter()
                .find(|(id, ..)| *id == player_id)
                .map(|(_, _, _, _, _, team, _, _)| *team)
                .unwrap_or(0);
            let clock = (!config.hide_match_timer && self.match_time_left > 0.0 && self.match_mode != Some(crate::net::protocols::MODE_SMOKE_BREAK))
                .then_some(self.match_time_left);
            crate::ui::hud::draw_team_score_bar(score, local_team, clock);
        }

        // Show player list / scoreboard while holding Tab
        if is_key_down(KeyCode::Tab) && tdm_bar.is_some() {
            crate::ui::hud::draw_team_scoreboard(
                &self.connected_players,
                player_id,
                &self.match_player_ids,
                self.team_score,
            );
        } else if is_key_down(KeyCode::Tab) && self.smoke_on() {
            self.draw_smoke_tab(player_id);
            self.draw_fps_counter();
        } else if is_key_down(KeyCode::Tab) {
            crate::ui::hud::draw_player_list(
                &self.connected_players,
                player_id,
                self.local_kills,
                self.local_deaths,
                (self.weapons.active_slot + 1) as u8,
                self.current_world == WorldId::Maze,
                self.match_mode,
            );

            self.draw_fps_counter();
        }

        // Spawn feedback toast (e.g. teleporter fallback)
        if let Some(msg) = &self.spawn_feedback_message {
            let alpha = (self.spawn_feedback_timer / 3.0).clamp(0.0, 1.0);
            let color = Color::from_rgba(255, 200, 100, (200.0 * alpha) as u8);
            let w = crate::ui::fonts::measure_game_text(msg, 18);
            draw_text_ex(
                msg,
                (screen_width() - w) / 2.0,
                80.0,
                crate::ui::fonts::text_params(18, color),
            );
        }

        // Match-start countdown (large center number)
        if self.match_start_countdown_timer > 0.0 {
            let secs = self.match_start_countdown_timer.ceil() as i32;
            if secs != self.match_start_cached_secs {
                self.match_start_cached_secs = secs;
                self.match_start_cached_text = secs.to_string();
            }
            let txt = &self.match_start_cached_text;
            let w = crate::ui::fonts::measure_game_text(txt, 96);
            // when shown in the Lobby (before teleport), nudge the countdown slightly upward
            let y_center = if self.current_world == WorldId::Lobby {
                screen_height() / 2.0 - 40.0
            } else {
                screen_height() / 2.0
            };
            draw_text_ex(
                txt,
                (screen_width() - w) / 2.0,
                y_center,
                crate::ui::fonts::text_params(96, Color::from_rgba(255, 220, 120, 255)),
            );
            let sub = "Match starts in";
            let sw = crate::ui::fonts::measure_game_text(sub, 20);
            draw_text_ex(
                sub,
                (screen_width() - sw) / 2.0,
                y_center - 80.0,
                crate::ui::fonts::text_params(20, Color::from_rgba(200, 200, 200, 200)),
            );
        }

        // Post-teleport freeze indicator (players cannot move for a short time after being moved into the Maze)
        if self.post_teleport_freeze_timer > 0.0 && self.current_world == WorldId::Maze {
            let secs = self.post_teleport_freeze_timer.ceil() as i32;
            if secs != self.post_freeze_cached_secs {
                self.post_freeze_cached_secs = secs;
                self.post_freeze_cached_text = format!("Movement & firing locked for {}s", secs);
            }
            let txt = &self.post_freeze_cached_text;
            let sw = crate::ui::fonts::measure_game_text(txt, 20);
            draw_text_ex(
                txt,
                (screen_width() - sw) / 2.0,
                screen_height() / 2.0 + 60.0,
                crate::ui::fonts::text_params(20, Color::from_rgba(200, 200, 200, 200)),
            );
        }

        // Victory screen overlay (match end)
        if self.match_end_countdown_timer > 0.0 {
            if let Some(winner) = &self.match_end_winner {
                self.draw_victory_screen(winner, player_id);
            }
        }

        // Bottom-left announcements (recent events like "PlayerX joined the match")
        if self.match_end_countdown_timer <= 0.0 {
            let mut y = screen_height() - 24.0;
            for (txt, timer) in &self.announcements {
                let alpha: f32 = (timer / 4.0).clamp(0.0, 1.0);
                let col = Color::from_rgba(200, 200, 200, (220.0 * alpha) as u8);
                draw_text_ex(txt, 12.0, y, crate::ui::fonts::text_params(14, col));
                y -= 18.0;
            }
        }

        // Kill confirmation effect â€” brief white vignette flash when you get a kill
        if self.kill_confirm_timer > 0.0 {
            let t = self.kill_confirm_timer / 0.3; // 0..1 normalized
            let alpha = (t * 60.0) as u8; // subtle, max 60 alpha
            let sw = screen_width();
            let sh = screen_height();
            // top edge
            draw_rectangle(0.0, 0.0, sw, sh * 0.08, Color::from_rgba(255, 255, 255, alpha));
            // bottom edge
            draw_rectangle(0.0, sh * 0.92, sw, sh * 0.08, Color::from_rgba(255, 255, 255, alpha));
            // left edge
            draw_rectangle(0.0, 0.0, sw * 0.06, sh, Color::from_rgba(255, 255, 255, alpha));
            // right edge
            draw_rectangle(sw * 0.94, 0.0, sw * 0.06, sh, Color::from_rgba(255, 255, 255, alpha));
        }

        let is_snd = self.match_mode == Some(crate::net::protocols::MODE_SEARCH_AND_DESTROY)
            && self.current_world == WorldId::Maze
            && self.snd_round > 0;
        // Death camera: show gradual darkening during Watching phase + "killed by" text
        self.draw_death_camera_overlay();

        // Only show the full death screen overlay once the death camera is done
        let death_cam_done = matches!(
            self.death_camera_phase,
            crate::screens::playing::state::DeathCameraPhase::Done
                | crate::screens::playing::state::DeathCameraPhase::None
        );
        if self.is_dead && self.match_end_countdown_timer <= 0.0 && !is_snd && death_cam_done {
            self.draw_death_screen();
        }

        // Draw kill feed on top of death screen so it stays visible when dead
        if self.is_dead {
            let local_team = self
                .connected_players
                .iter()
                .find(|(id, ..)| *id == player_id)
                .map(|(_, _, _, _, _, team, _, _)| *team)
                .unwrap_or(0u8);
            crate::ui::hud::draw_kill_feed(
                &self.kill_feed,
                &self.assets,
                player_id,
                local_team,
            );
        }

        // S&D HUD overlay
        if is_snd {
            self.draw_snd_hud(player_id);
        }

        self.emote_wheel.draw(config.gui_scale_factor(), get_frame_time());

        // smoke break goes last so the blind screen covers everything under it
        if self.smoke_on() {
            if !self.lobby_console_open {
                self.draw_smoke_hud(player_id);
            }
            if self.smoke_hunting() {
                // a clear gap above the hp and stamina bars
                self.chat.draw_at(150.0, 460.0);
            } else {
                // hiders have no bars, chat drops down and keeps clear of the bottom pill
                let room = (screen_width() - super::rendering::BOTTOM_PILL_W) / 2.0 - 40.0;
                self.chat.draw_at(22.0, room.min(460.0));
            }
        } else {
            self.chat.draw();
        }
    }
}

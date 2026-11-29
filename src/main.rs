mod audio;
mod components;
mod draw;
mod game;
mod ground_view;
mod lan;
mod localization;
mod model_sprite;
mod resources;
mod ship_model;
mod systems;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod update;

use macroquad::prelude::*;

use audio::{AudioState, MusicTrack};
use components::{DevMenuItem, GameState, MenuItem, ShipKind, DEFAULT_PLAYER_NAME};
use draw::*;
use game::*;
use localization::Language;
use resources::Resources;
use systems::{load_save, save_data, save_file};

const WINDOW_WIDTH: i32 = 1280;
const WINDOW_HEIGHT: i32 = 720;
const DEV_SHOP_RESOURCES: u32 = 999;
const HIGH_SCORE_SAVE_DELAY: f32 = 0.25;
const VERSION: &str = match option_env!("RUST_IN_SPACE_RELEASE_TAG") {
    Some(tag) => tag,
    None => concat!("v", env!("CARGO_PKG_VERSION")),
};

fn window_conf() -> macroquad::conf::Conf {
    let window = Conf {
        window_title: "Rust in Space".to_owned(),
        window_width: WINDOW_WIDTH,
        window_height: WINDOW_HEIGHT,
        high_dpi: true,
        #[cfg(target_os = "linux")]
        icon: Some(macroquad::miniquad::conf::Icon {
            small: *include_bytes!(concat!(env!("OUT_DIR"), "/icon-16.rgba")),
            medium: *include_bytes!(concat!(env!("OUT_DIR"), "/icon-32.rgba")),
            big: *include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.rgba")),
        }),
        #[cfg(target_os = "macos")]
        icon: None,
        platform: macroquad::miniquad::conf::Platform {
            linux_wm_class: "io.github.olegbespalov.RustInSpace",
            ..Default::default()
        },
        ..Default::default()
    };
    let mut config = macroquad::conf::Conf::from(window);
    config.draw_call_index_capacity = ship_model::MODEL_MESH_INDEX_CAPACITY;
    config
}

#[macroquad::main(window_conf)]
async fn main() {
    #[cfg(feature = "bake-sprites")]
    if std::env::args().any(|arg| arg == "--bake-sprites") {
        model_sprite::bake_sprites();
        return;
    }

    let dev_mode = std::env::args().any(|arg| arg == "--dev");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let mut update = update::Update::new(dev_mode);
    let save_path = save_file();
    let mut saved = load_save(save_path.as_deref());
    let mut state = if dev_mode {
        GameState::DevMenu {
            selection: DevMenuItem::Level,
            level: 1,
            ship: ShipKind::Alpha,
        }
    } else if saved
        .player_name
        .as_deref()
        .is_none_or(|name| name.trim().is_empty())
    {
        GameState::PlayerName(String::new())
    } else {
        GameState::Menu
    };
    let mut resources = Resources::new().await;
    resources.lang.current_lang = saved.language.unwrap_or_else(Language::from_system_locale);
    let mut audio = AudioState::new(saved.audio.clone());
    let mut save_timer = None;
    audio.play_music(&resources.audio, MusicTrack::Menu);
    let mut game = Game::new(vec2(screen_width(), screen_height()));
    let mut flight_controls = FlightControls::default();
    let mut retry_available = false;
    let mut menu_selection = MenuItem::Start;
    let mut upgrade_selection = UpgradeSelection::default();

    // XWayland can leave the window at 4×4 after the initial configure.
    #[cfg(target_os = "linux")]
    let mut startup_resize_pending = true;
    #[cfg(target_os = "linux")]
    let startup_resize_deadline = get_time() + 2.0;

    prevent_quit();
    loop {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        update.poll();
        let mut quit = is_quit_requested();

        #[cfg(target_os = "linux")]
        if startup_resize_pending
            && get_time() < startup_resize_deadline
            && (screen_width() <= 16.0 || screen_height() <= 16.0)
        {
            request_new_screen_size(WINDOW_WIDTH as f32, WINDOW_HEIGHT as f32);
            startup_resize_pending = false;
        }

        let frame_dt = get_frame_time();
        if let Some(remaining) = &mut save_timer {
            *remaining -= frame_dt;
        }

        clear_background(BLACK);
        if !matches!(state, GameState::Lan(_)) {
            draw_background(&resources.background);
        }

        let player_name = saved.player_name.as_deref().unwrap_or(DEFAULT_PLAYER_NAME);
        match state {
            GameState::PlayerName(ref mut draft) => {
                if is_key_pressed(KeyCode::Backspace) {
                    draft.pop();
                }
                while let Some(character) = get_char_pressed() {
                    if !character.is_control() {
                        draft.push(character);
                    }
                }
                if render_player_name(draft, &resources) || is_key_pressed(KeyCode::Enter) {
                    let name = draft.trim();
                    saved.player_name = Some(if name.is_empty() {
                        DEFAULT_PLAYER_NAME.to_owned()
                    } else {
                        name.to_owned()
                    });
                    save_timer = Some(0.0);
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    state = GameState::Menu;
                }
            }
            GameState::Lan(ref mut mode) => {
                let previous_address = saved.last_lan_address;
                if lan::frame(
                    mode,
                    frame_dt,
                    player_name,
                    &resources,
                    &mut audio,
                    &mut saved.last_lan_address,
                ) {
                    state = GameState::Menu;
                }
                if saved.last_lan_address != previous_address {
                    save_timer = Some(0.0);
                }
            }
            GameState::Menu => {
                audio.play_music(&resources.audio, MusicTrack::Menu);

                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let menu_enabled = !update.blocks_menu();
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                let menu_enabled = true;

                // Menu navigation
                if menu_enabled && is_key_pressed(KeyCode::Up) {
                    menu_selection = menu_selection.prev();
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }
                if menu_enabled && is_key_pressed(KeyCode::Down) {
                    menu_selection = menu_selection.next();
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }

                let click = render_menu(
                    menu_selection,
                    game.difficulty,
                    player_name,
                    saved.high_score,
                    audio.settings(),
                    &resources,
                )
                .filter(|_| menu_enabled);
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                let update_clicked = render_update_footer(&update, &resources);
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                let update_clicked = false;
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if update_clicked {
                    if matches!(update, update::Update::Installed) {
                        quit = true;
                    } else {
                        update.activate();
                    }
                }
                let click = click.filter(|_| !update_clicked);
                if let Some(click) = click {
                    let item = click.item();
                    if matches!(click, MenuClick::Select(_)) && item != menu_selection {
                        audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                    }
                    menu_selection = item;
                }
                let activate = matches!(click, Some(MenuClick::Activate(_)));
                let use_keys = menu_enabled && !update_clicked && click.is_none();
                let enter = use_keys && is_key_pressed(KeyCode::Enter);
                let left = use_keys && is_key_pressed(KeyCode::Left);
                let right = use_keys && is_key_pressed(KeyCode::Right);

                match menu_selection {
                    MenuItem::Start => {
                        if enter || activate {
                            audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                            state = GameState::ShipSelection(ShipKind::Alpha);
                        }
                    }
                    MenuItem::Lan => {
                        if enter || activate {
                            audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                            state = GameState::Lan(Box::new(lan::LanMode::new(
                                game.difficulty,
                                saved.last_lan_address,
                            )));
                        }
                    }
                    MenuItem::EnemyCodex => {
                        if enter || activate {
                            audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                            state = GameState::EnemyCodex(0);
                        }
                    }
                    MenuItem::Difficulty => {
                        if left || right || activate {
                            game.cycle_difficulty();
                            audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                        }
                    }
                    MenuItem::Language => {
                        if left || right || activate {
                            resources.lang.cycle_lang(left);
                            saved.language = Some(resources.lang.current_lang);
                            save_timer = Some(0.0);
                            audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                        }
                    }
                    MenuItem::AudioMute => {
                        if left || right || enter || activate {
                            audio.toggle_mute(&resources.audio);
                            save_timer = Some(0.25);
                        }
                    }
                    item @ (MenuItem::MasterVolume
                    | MenuItem::MusicVolume
                    | MenuItem::SfxVolume) => {
                        let decrease = left || matches!(click, Some(MenuClick::DecreaseVolume(_)));
                        let increase = right || matches!(click, Some(MenuClick::IncreaseVolume(_)));
                        let adjust_volume = match item {
                            MenuItem::MasterVolume => AudioState::adjust_master_volume,
                            MenuItem::MusicVolume => AudioState::adjust_music_volume,
                            MenuItem::SfxVolume => AudioState::adjust_sfx_volume,
                            _ => unreachable!(),
                        };
                        for (pressed, delta) in [(decrease, -0.05), (increase, 0.05)] {
                            if pressed {
                                adjust_volume(&mut audio, &resources.audio, delta);
                                save_timer = Some(0.25);
                                audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                            }
                        }
                    }
                }
            }

            GameState::DevMenu {
                ref mut selection,
                ref mut level,
                ref mut ship,
            } => {
                audio.play_music(&resources.audio, MusicTrack::Menu);
                let previous_ship = *ship;
                if is_key_pressed(KeyCode::Up) {
                    *selection = selection.shift(-1);
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }
                if is_key_pressed(KeyCode::Down) {
                    *selection = selection.shift(1);
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }
                if *selection == DevMenuItem::Level {
                    if is_key_pressed(KeyCode::Left) {
                        *level = level.saturating_sub(1).max(1);
                    } else if is_key_pressed(KeyCode::Right) {
                        *level = level.saturating_add(1);
                    }
                } else if *selection == DevMenuItem::Ship {
                    *ship = keyboard_ship_selection(*ship, &resources);
                }

                let click = render_dev_menu(*selection, *level, *ship, &resources);
                match click {
                    Some(DevMenuClick::Level) => *selection = DevMenuItem::Level,
                    Some(DevMenuClick::Ship(kind)) => {
                        *selection = DevMenuItem::Ship;
                        *ship = kind;
                    }
                    Some(DevMenuClick::Start) => *selection = DevMenuItem::Start,
                    Some(DevMenuClick::Shop) => *selection = DevMenuItem::Shop,
                    None => {}
                }
                if *ship != previous_ship {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }

                if is_key_pressed(KeyCode::Escape) {
                    state = GameState::Menu;
                } else if is_key_pressed(KeyCode::Enter)
                    || matches!(click, Some(DevMenuClick::Start | DevMenuClick::Shop))
                {
                    let bounds = vec2(screen_width(), screen_height());
                    match selection {
                        DevMenuItem::Start => {
                            game.reset(*ship, bounds);
                            game.current_mission = systems::get_mission(*level);
                            state = GameState::Briefing(get_time());
                        }
                        DevMenuItem::Shop => {
                            game.reset(*ship, bounds);
                            let ship = &mut game.solo_pilot_mut().ship;
                            ship.scrap = DEV_SHOP_RESOURCES;
                            ship.rare_metal = DEV_SHOP_RESOURCES;
                            upgrade_selection = UpgradeSelection::default();
                            state = GameState::UpgradeBay;
                        }
                        DevMenuItem::Level | DevMenuItem::Ship => {}
                    }
                }
            }

            GameState::EnemyCodex(selected) => {
                let mut selected = selected;
                if is_key_pressed(KeyCode::Up) || is_key_pressed(KeyCode::Left) {
                    selected = (selected + 4) % 5;
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                } else if is_key_pressed(KeyCode::Down) || is_key_pressed(KeyCode::Right) {
                    selected = (selected + 1) % 5;
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                }
                render_enemy_codex(selected, &resources);
                if is_key_pressed(KeyCode::Escape) || is_key_pressed(KeyCode::Enter) {
                    state = GameState::Menu;
                } else {
                    state = GameState::EnemyCodex(selected);
                }
            }

            GameState::ShipSelection(previous) => {
                let mut selected_ship = keyboard_ship_selection(previous, &resources);
                let click = render_ship_selection(selected_ship, &resources);
                if let Some(ShipSelectionClick::Select(kind)) = click {
                    selected_ship = kind;
                }
                if selected_ship != previous {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiMove);
                    state = GameState::ShipSelection(selected_ship);
                }

                if matches!(click, Some(ShipSelectionClick::Back))
                    || is_key_pressed(KeyCode::Escape)
                {
                    state = GameState::Menu;
                } else if matches!(click, Some(ShipSelectionClick::Confirm))
                    || is_key_pressed(KeyCode::Enter)
                {
                    game.reset(selected_ship, vec2(screen_width(), screen_height()));
                    retry_available = !dev_mode;
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    state = GameState::Briefing(get_time());
                }
            }

            GameState::Briefing(started_at) => {
                audio.play_music(&resources.audio, MusicTrack::Menu);
                let ships = game
                    .pilots
                    .each_ref()
                    .map(|pilot| pilot.as_ref().map(|p| p.ship.kind));
                let launch = render_briefing(
                    &game.current_mission,
                    player_name,
                    &ships,
                    BriefingAction::Launch,
                    get_time() - started_at,
                    &resources,
                );

                if launch || is_key_pressed(KeyCode::Space) {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    state = GameState::LaunchSequence(0.0);
                }
            }

            GameState::LaunchSequence(mut elapsed) => {
                elapsed += frame_dt;
                let ships = game
                    .pilots
                    .each_ref()
                    .map(|pilot| pilot.as_ref().map(|p| p.ship.kind));
                render_mission_arrival(&game.current_mission, &ships, elapsed, &resources);
                if elapsed >= game.current_mission.arrival_duration() {
                    game.bounds = vec2(screen_width(), screen_height());
                    game.start_mission();
                    flight_controls = FlightControls::default();
                    audio.play_music(&resources.audio, MusicTrack::Gameplay);
                    state = GameState::Playing;
                } else {
                    state = GameState::LaunchSequence(elapsed);
                }
            }

            GameState::Playing => {
                // Check for pause
                if is_key_pressed(KeyCode::Escape) {
                    audio.set_paused(&resources.audio, true);
                    state = GameState::Paused;
                } else {
                    let dt = frame_dt;
                    audio.play_music(&resources.audio, MusicTrack::Gameplay);
                    let on_foot = game.ground.is_some();
                    let bounds = vec2(screen_width(), screen_height());
                    let mut inputs = [PilotInput::default(); MAX_PILOTS];
                    inputs[0] = if on_foot {
                        ground_view::controls()
                    } else {
                        flight_controls.sample(
                            game.solo_pilot().ship.pos,
                            Rect::new(0.0, 0.0, bounds.x, bounds.y),
                        )
                    };
                    audio.set_engine_active(
                        &resources.audio,
                        inputs[0].thrusting(),
                        game.solo_pilot().ship.engine.current_thrust,
                    );
                    let outcome = game.step(inputs, bounds, dt, get_time());

                    if matches!(outcome, BattleOutcome::Defeat) {
                        audio.set_engine_active(&resources.audio, false, 0.0);
                        audio.play_sfx(&resources.audio, audio::AudioCue::GameOver);
                        state = GameState::GameOver { elapsed: 0.0 };
                    } else if matches!(outcome, BattleOutcome::Success) {
                        audio.set_engine_active(&resources.audio, false, 0.0);
                        audio.play_sfx(&resources.audio, audio::AudioCue::MissionSuccess);
                        state = GameState::MissionSuccess;
                    }

                    if game.score > saved.high_score {
                        saved.high_score = game.score;
                        save_timer.get_or_insert(HIGH_SCORE_SAVE_DELAY);
                    }

                    for cue in game.drain_audio_cues() {
                        audio.play_sfx(&resources.audio, cue);
                    }

                    if matches!(state, GameState::Playing) {
                        render_game(&game, &resources);
                        if on_foot {
                            ground_view::draw_cursor();
                        }
                    }
                }
            }

            GameState::Paused => {
                // Render the game in paused state (frozen frame)
                render_game(&game, &resources);
                let (resume, main_menu) = render_pause(&resources);

                if resume || (!main_menu && is_key_pressed(KeyCode::Enter)) {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    audio.set_paused(&resources.audio, false);
                    state = GameState::Playing;
                } else if main_menu || is_key_pressed(KeyCode::Escape) {
                    audio.set_paused(&resources.audio, false);
                    state = GameState::Menu;
                }
            }

            GameState::MissionSuccess => {
                audio.set_paused(&resources.audio, false);
                audio.play_music(&resources.audio, MusicTrack::Menu);
                let upgrades = render_mission_success(&game.current_mission, true, &resources);

                if upgrades || is_key_pressed(KeyCode::Enter) {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    if dev_mode {
                        state = GameState::DevMenu {
                            selection: DevMenuItem::Level,
                            level: game.current_mission.level_id,
                            ship: game.solo_pilot().ship.kind,
                        };
                    } else {
                        upgrade_selection = UpgradeSelection::default();
                        state = GameState::UpgradeBay;
                    }
                }
            }

            GameState::UpgradeBay => {
                if is_key_pressed(KeyCode::Up) {
                    upgrade_selection.prev();
                }
                if is_key_pressed(KeyCode::Down) {
                    upgrade_selection.next();
                }

                let clicked = render_upgrade_bay(
                    game.solo_pilot(),
                    &upgrade_selection,
                    "upgrade_continue",
                    0.0,
                    &resources,
                );
                if let Some(index) = clicked {
                    upgrade_selection.0 = index;
                }

                if clicked.is_some() || is_key_pressed(KeyCode::Enter) {
                    if upgrade_selection.0 == UpgradeSelection::SELL_SCRAP_INDEX {
                        let _ = game.solo_pilot_mut().sell_scrap();
                    } else if upgrade_selection.0 == UpgradeSelection::CONTINUE_INDEX {
                        game.next_mission();
                        audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                        state = GameState::Briefing(get_time());
                    } else if let Some(id) = upgrade_selection.selected() {
                        let _ = game.solo_pilot_mut().buy_upgrade(id);
                    }
                }
            }

            GameState::GameOver { mut elapsed } => {
                elapsed += frame_dt;
                audio.set_paused(&resources.audio, false);
                audio.play_music(&resources.audio, MusicTrack::Menu);
                render_game(&game, &resources);
                let ship = &game.solo_pilot().ship;
                let (retry, main_menu) = render_game_over(
                    game.score,
                    saved.high_score,
                    game.ground.is_none().then_some(ship),
                    elapsed,
                    retry_available,
                    &resources,
                );

                if main_menu || is_key_pressed(KeyCode::Enter) {
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    state = if dev_mode {
                        GameState::DevMenu {
                            selection: DevMenuItem::Level,
                            level: game.current_mission.level_id,
                            ship: ship.kind,
                        }
                    } else {
                        GameState::Menu
                    };
                } else if retry_available && (retry || is_key_pressed(KeyCode::R)) {
                    retry_available = false;
                    game.reset(ship.kind, vec2(screen_width(), screen_height()));
                    audio.play_sfx(&resources.audio, audio::AudioCue::UiConfirm);
                    state = GameState::Briefing(get_time());
                } else {
                    state = GameState::GameOver { elapsed };
                }
            }
        }
        if save_timer.is_some_and(|remaining| remaining <= 0.0 || quit) {
            if let Some(path) = save_path.as_deref() {
                saved.audio = audio.settings().clone();
                save_data(path, &saved);
            }
            save_timer = None;
        }
        if quit {
            return;
        }

        next_frame().await
    }
}

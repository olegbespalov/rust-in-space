mod net;
mod playback;
mod prediction;
mod session;
mod ui;

use crate::audio::{AudioState, MusicTrack};
use crate::components::Difficulty;
use crate::resources::Resources;
use macroquad::prelude::*;
use net::Discovery;
use session::{Guest, Host, Status, HOST};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::Instant;
use ui::{BrowserAction, SessionUi};

struct Browser {
    discovery: Option<Discovery>,
    status: Option<Status>,
    address: String,
    focused: bool,
    selected_host: usize,
}

impl Browser {
    fn new(now: Instant, status: Option<Status>, address: String) -> Self {
        Self {
            discovery: Discovery::new(now).ok(),
            status,
            address,
            focused: false,
            selected_host: 0,
        }
    }
}

enum Screen {
    Browser(Browser),
    Host(Box<Host>),
    Guest {
        guest: Box<Guest>,
        address: Ipv4Addr,
    },
}

pub struct LanMode {
    screen: Screen,
    ui: SessionUi,
    difficulty: Difficulty,
    last_address: String,
}

impl LanMode {
    pub fn new(difficulty: Difficulty, last_address: Option<Ipv4Addr>) -> Self {
        let last_address = last_address.map(|ip| ip.to_string()).unwrap_or_default();
        Self {
            screen: Screen::Browser(Browser::new(Instant::now(), None, last_address.clone())),
            ui: SessionUi::default(),
            difficulty,
            last_address,
        }
    }

    fn open_browser(&mut self, now: Instant, status: Status) {
        self.screen = Screen::Browser(Browser::new(now, Some(status), self.last_address.clone()));
        self.ui.reset();
    }

    fn join(&mut self, address: SocketAddrV4, name: &str, now: Instant) -> Result<(), Status> {
        self.last_address = address.ip().to_string();
        self.screen = Screen::Guest {
            guest: Box::new(Guest::new(address, name, now)?),
            address: *address.ip(),
        };
        Ok(())
    }
}

pub fn frame(
    mode: &mut LanMode,
    dt: f32,
    player_name: &str,
    res: &Resources,
    audio: &mut AudioState,
    last_lan_address: &mut Option<Ipv4Addr>,
) -> bool {
    let now = Instant::now();
    let mut leave = None;
    match &mut mode.screen {
        Screen::Browser(browser) => {
            audio.set_engine_active(&res.audio, false, 0.0);
            audio.play_music(&res.audio, MusicTrack::Menu);
            if let Some(discovery) = &mut browser.discovery {
                discovery.poll(now);
            }
            match ui::browser(browser, res) {
                BrowserAction::Stay => {}
                BrowserAction::Back => return true,
                BrowserAction::Host => match Host::new(mode.difficulty, player_name, now) {
                    Ok(host) => mode.screen = Screen::Host(Box::new(host)),
                    Err(status) => browser.status = Some(status),
                },
                BrowserAction::Join(address) => {
                    if let Err(status) = mode.join(address, player_name, now) {
                        leave = Some(status);
                    }
                }
            }
        }
        Screen::Host(host) => {
            host.poll(now);
            let state = host.snapshot();
            let revision = state.revision;
            let controls = mode.ui.session(&state, HOST, Some(host), None, res, audio);
            if controls.leave {
                leave = Some(Status::Left);
            } else {
                if let Some(action) = controls.action {
                    host.command(revision, action);
                    audio.play_sfx(&res.audio, crate::audio::AudioCue::UiConfirm);
                }
                for cue in host.update(dt, controls.input, now) {
                    audio.play_sfx(&res.audio, cue);
                }
                mode.difficulty = host.snapshot().game.difficulty;
            }
        }
        Screen::Guest { guest, address } => match guest.poll(now) {
            Err(status) => leave = Some(status),
            Ok(cues) => {
                for cue in cues {
                    audio.play_sfx(&res.audio, cue);
                }
                if let (Some(state), Some(slot)) = (&guest.state, guest.slot) {
                    *last_lan_address = Some(*address);
                    let world = guest.playback.world(state, dt);
                    let controls = mode.ui.session(
                        &state.view(),
                        slot,
                        None,
                        Some(ui::GuestView {
                            prediction: &mut guest.prediction,
                            world,
                            dt,
                        }),
                        res,
                        audio,
                    );
                    if controls.leave {
                        leave = Some(Status::Left);
                    } else {
                        if controls.action.is_some() {
                            audio.play_sfx(&res.audio, crate::audio::AudioCue::UiConfirm);
                        }
                        if let Err(status) = guest.send(controls.action, controls.input, now) {
                            leave = Some(status);
                        }
                    }
                } else if ui::connecting(&mode.last_address, res) {
                    leave = Some(Status::Left);
                }
            }
        },
    }
    if let Some(status) = leave {
        audio.set_engine_active(&res.audio, false, 0.0);
        audio.play_music(&res.audio, MusicTrack::Menu);
        mode.open_browser(now, status);
    }
    false
}

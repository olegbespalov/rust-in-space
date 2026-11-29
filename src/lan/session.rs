use super::net::{
    self, Advertiser, Connection, Frame, LobbyDetails, COMMAND_LIMIT, SNAPSHOT_LIMIT,
};
use super::playback::Playback;
use super::prediction::{InputProgress, Prediction};
use crate::audio::AudioCue;
use crate::components::{Difficulty, ShipKind, UpgradeId, DEFAULT_PLAYER_NAME};
use crate::game::{BattleOutcome, Game, PilotInput, MAX_PILOTS};
use macroquad::prelude::{vec2, Vec2};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub(super) const FIELD: Vec2 = vec2(1920.0, 1080.0);
pub(super) const HOST: usize = 0;
const VERSION: u16 = 19;
const MAX_NAME_CHARS: usize = 24;
pub(super) const STEP: f64 = 1.0 / 60.0;
pub(super) const VICTORY_DURATION: f64 = 3.0;
const INPUT_PERIOD: Duration = Duration::from_nanos(33_333_334);
const HEARTBEAT_PERIOD: Duration = Duration::from_secs(1);
const INPUT_MAX_AGE: Duration = Duration::from_millis(300);
const MAX_HANDSHAKES: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Phase {
    Lobby,
    Briefing,
    Launching,
    Playing,
    Success,
    UpgradeBay,
    Defeat,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) enum Action {
    SelectShip(ShipKind),
    CycleDifficulty,
    Ready,
    Advance,
    Buy(UpgradeId),
    SellScrap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum Status {
    InvalidAddress,
    Connecting,
    PortBusy,
    HostFailed,
    ConnectFailed,
    Full,
    Incompatible,
    HostLost,
    GuestLost,
    Left,
}

impl Status {
    pub fn key(self) -> &'static str {
        match self {
            Self::InvalidAddress => "lan_invalid_ip",
            Self::Connecting => "lan_connecting",
            Self::PortBusy => "lan_port_busy",
            Self::HostFailed => "lan_host_failed",
            Self::ConnectFailed => "lan_connect_failed",
            Self::Full => "lan_full",
            Self::Incompatible => "lan_version",
            Self::HostLost => "lan_host_lost",
            Self::GuestLost => "lan_guest_lost",
            Self::Left => "lan_left",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot<G, N = PlayerNames> {
    pub game: G,
    pub phase: Phase,
    pub revision: u64,
    pub tick: u64,
    pub input_ack: [InputProgress; MAX_PILOTS],
    pub ready: [bool; MAX_PILOTS],
    pub names: N,
    pub mvp: Option<MatchMvp>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct MatchMvp {
    pub name: String,
    pub ship: ShipKind,
    pub points: u32,
}

type PlayerNames = [Option<String>; MAX_PILOTS];
pub(super) type SnapshotView<'a> = Snapshot<&'a Game, &'a PlayerNames>;

impl Snapshot<Game> {
    pub fn view(&self) -> SnapshotView<'_> {
        Snapshot {
            game: &self.game,
            phase: self.phase,
            revision: self.revision,
            tick: self.tick,
            input_ack: self.input_ack,
            ready: self.ready,
            names: &self.names,
            mvp: self.mvp.clone(),
        }
    }
}

impl SnapshotView<'_> {
    pub fn player_name(&self, slot: usize) -> &str {
        self.names[slot].as_deref().unwrap_or(DEFAULT_PLAYER_NAME)
    }

    pub fn ready_guests(&self) -> usize {
        self.game.pilots[1..]
            .iter()
            .zip(&self.ready[1..])
            .filter(|(pilot, ready)| pilot.is_some() && **ready)
            .count()
    }

    pub fn guests_ready(&self) -> bool {
        self.ready_guests() == self.game.pilot_count() - 1
    }
}

#[derive(Serialize, Deserialize)]
enum FromClient {
    // Recognize old handshakes so older clients get a version mismatch.
    Hello(u16),
    Input {
        revision: u64,
        sequence: u64,
        keys: PilotInput,
    },
    Command {
        revision: u64,
        action: Action,
    },
    Join {
        version: u16,
        name: String,
    },
}

#[derive(Serialize, Deserialize)]
enum FromHost<G, N = PlayerNames> {
    Welcome { version: u16, slot: usize },
    Reject(Status),
    State(Box<Snapshot<G, N>>),
    Audio(Vec<AudioCue>),
}

pub(super) struct Campaign {
    game: Game,
    phase: Phase,
    revision: u64,
    ready: [bool; MAX_PILOTS],
    names: PlayerNames,
    mvp: Option<MatchMvp>,
    needs_snapshot: bool,
    pending_time: f64,
    simulation_time: f64,
    simulation_tick: u64,
}

impl Campaign {
    fn new(difficulty: Difficulty, name: &str) -> Self {
        let mut game = Game::new(FIELD);
        game.difficulty = difficulty;
        let mut names = PlayerNames::default();
        names[HOST] = Some(lan_name(name));
        Self {
            game,
            phase: Phase::Lobby,
            revision: 0,
            ready: [false; MAX_PILOTS],
            names,
            mvp: None,
            needs_snapshot: false,
            pending_time: 0.0,
            simulation_time: 0.0,
            simulation_tick: 0,
        }
    }

    pub fn snapshot(&self) -> SnapshotView<'_> {
        Snapshot {
            game: &self.game,
            phase: self.phase,
            revision: self.revision,
            tick: self.simulation_tick,
            input_ack: Default::default(),
            ready: self.ready,
            names: &self.names,
            mvp: self.mvp.clone(),
        }
    }

    fn transition(&mut self, phase: Phase) {
        self.mvp = if phase == Phase::Success {
            self.choose_mvp()
        } else {
            None
        };
        self.phase = phase;
        self.revision += 1;
        self.ready = [false; MAX_PILOTS];
        self.needs_snapshot = true;
        self.pending_time = 0.0;
    }

    fn choose_mvp(&self) -> Option<MatchMvp> {
        self.game
            .pilots
            .iter()
            .enumerate()
            .filter_map(|(slot, pilot)| pilot.as_ref().map(|pilot| (slot, pilot)))
            .max_by_key(|&(slot, pilot)| {
                (
                    pilot.mission_points(),
                    self.game.pilot_is_alive(slot),
                    Reverse(slot),
                )
            })
            .map(|(slot, pilot)| MatchMvp {
                name: self.names[slot]
                    .as_deref()
                    .unwrap_or(DEFAULT_PLAYER_NAME)
                    .to_owned(),
                ship: pilot.ship.kind,
                points: pilot.mission_points(),
            })
    }

    fn add_guest(&mut self, slot: usize, name: &str) {
        self.game.set_pilot(slot, ShipKind::Alpha);
        self.names[slot] = Some(lan_name(name));
        self.ready[slot] = false;
        self.needs_snapshot = true;
    }

    fn remove_guest(&mut self, slot: usize) {
        self.game.remove_pilot(slot);
        self.names[slot] = None;
        self.ready[slot] = false;
        self.needs_snapshot = true;
        if self.phase == Phase::Briefing {
            self.game.prepare_lan_mission();
        } else if self.phase == Phase::Playing && !self.game.has_survivors() {
            self.defeat();
        }
    }

    fn defeat(&mut self) {
        self.transition(Phase::Defeat);
        self.game.audio_cues.push(AudioCue::GameOver);
    }

    fn command(&mut self, slot: usize, revision: u64, action: Action) {
        if self.revision != revision || self.game.pilots[slot].is_none() {
            return;
        }

        match (self.phase, action) {
            (Phase::Lobby, Action::SelectShip(kind)) => {
                self.game.set_pilot(slot, kind);
                self.ready[slot] = false;
            }
            (Phase::Lobby, Action::CycleDifficulty) if slot == HOST => self.game.cycle_difficulty(),
            (Phase::Lobby, Action::Ready) if slot != HOST => self.ready[slot] ^= true,
            (Phase::Lobby, Action::Advance)
                if slot == HOST
                    && self.game.pilot_count() > 1
                    && self.snapshot().guests_ready() =>
            {
                let host_kind = self.game.solo_pilot().ship.kind;
                let kinds = self
                    .game
                    .pilots
                    .each_ref()
                    .map(|pilot| pilot.as_ref().map(|pilot| pilot.ship.kind));
                self.game.reset(host_kind, FIELD);
                for (slot, kind) in kinds.into_iter().enumerate().skip(1) {
                    if let Some(kind) = kind {
                        self.game.set_pilot(slot, kind);
                    }
                }
                self.game.prepare_lan_mission();
                self.simulation_time = 0.0;
                self.simulation_tick = 0;
                self.transition(Phase::Briefing);
            }
            (Phase::Briefing, Action::Advance) if slot == HOST => {
                self.game.prepare_lan_mission();
                self.transition(Phase::Launching);
            }
            (Phase::UpgradeBay, Action::Buy(id)) if slot == HOST || !self.ready[slot] => {
                if let Some(pilot) = &mut self.game.pilots[slot] {
                    let _ = pilot.buy_upgrade(id);
                }
            }
            (Phase::UpgradeBay, Action::SellScrap) if slot == HOST || !self.ready[slot] => {
                if let Some(pilot) = &mut self.game.pilots[slot] {
                    let _ = pilot.sell_scrap();
                }
            }
            (Phase::UpgradeBay, Action::Ready) => self.ready[slot] ^= true,
            (Phase::UpgradeBay, Action::Advance)
                if slot == HOST && self.snapshot().guests_ready() =>
            {
                self.game.next_mission();
                self.game.prepare_lan_mission();
                self.transition(Phase::Briefing);
            }
            (Phase::Defeat, Action::Advance) if slot == HOST => self.transition(Phase::Lobby),
            _ => return,
        }
        self.needs_snapshot = true;
    }

    fn simulate(&mut self, dt: f32, mut inputs: impl FnMut() -> [PilotInput; MAX_PILOTS]) {
        if self.phase == Phase::Success {
            self.pending_time += f64::from(dt.max(0.0));
            if self.pending_time >= VICTORY_DURATION {
                self.transition(Phase::UpgradeBay);
            }
            return;
        }
        if self.phase == Phase::Launching {
            self.pending_time += f64::from(dt.clamp(0.0, 0.25));
            if self.pending_time >= f64::from(self.game.current_mission.arrival_duration()) {
                self.game.start_mission();
                self.transition(Phase::Playing);
            }
            return;
        }
        if self.phase != Phase::Playing {
            return;
        }
        self.pending_time += f64::from(dt.clamp(0.0, 0.25));
        while self.pending_time >= STEP {
            self.pending_time -= STEP;
            self.simulation_time += STEP;
            self.simulation_tick += 1;
            self.needs_snapshot = true;
            match self
                .game
                .step(inputs(), FIELD, STEP as f32, self.simulation_time)
            {
                BattleOutcome::Playing => {}
                BattleOutcome::Defeat => self.defeat(),
                BattleOutcome::Success => {
                    self.transition(Phase::Success);
                    self.game.audio_cues.push(AudioCue::MissionSuccess);
                }
            }
        }
    }
}

fn lan_name(name: &str) -> String {
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        DEFAULT_PLAYER_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

struct Handshake {
    peer: Connection,
    rejecting: bool,
}

struct GuestPeer {
    peer: Connection,
    input: PilotInput,
    pressed: PilotInput,
    input_revision: u64,
    input_sequence: u64,
    applied_input: InputProgress,
    input_at: Instant,
}

impl GuestPeer {
    fn record_input(&mut self, revision: u64, sequence: u64, keys: PilotInput, now: Instant) {
        if revision != self.input_revision {
            self.applied_input = InputProgress::default();
        }
        if revision != self.input_revision || now.duration_since(self.input_at) >= INPUT_MAX_AGE {
            self.input = PilotInput::default();
            self.pressed = PilotInput::default();
        }
        self.pressed.left |= keys.left && !self.input.left;
        self.pressed.right |= keys.right && !self.input.right;
        self.pressed.thrust |= keys.thrust && !self.input.thrust;
        self.pressed.brake |= keys.brake && !self.input.brake;
        self.pressed.fire |= keys.fire && !self.input.fire;
        if keys.fire && !self.input.fire {
            self.pressed.heading = keys.heading;
            self.pressed.ground.aim = keys.ground.aim;
        }
        for axis in 0..keys.ground.movement.len() {
            let movement = keys.ground.movement[axis];
            if movement != 0 && movement != self.input.ground.movement[axis] {
                self.pressed.ground.movement[axis] = movement;
            }
        }
        self.input = keys;
        self.input_revision = revision;
        self.input_sequence = sequence;
        self.input_at = now;
    }

    fn input_for_step(&mut self) -> PilotInput {
        if self.applied_input.sequence != self.input_sequence {
            self.applied_input = InputProgress {
                sequence: self.input_sequence,
                steps: 0,
            };
        }
        self.applied_input.steps += 1;
        let pressed = std::mem::take(&mut self.pressed);
        let fire_tap = pressed.fire && !self.input.fire;
        PilotInput {
            left: self.input.left || pressed.left,
            right: self.input.right || pressed.right,
            thrust: self.input.thrust || pressed.thrust,
            brake: self.input.brake || pressed.brake,
            fire: self.input.fire || pressed.fire,
            heading: if fire_tap {
                pressed.heading
            } else {
                self.input.heading
            },
            ground: crate::game::ground::GroundInput {
                aim: if fire_tap {
                    pressed.ground.aim.or(self.input.ground.aim)
                } else {
                    self.input.ground.aim
                },
                movement: std::array::from_fn(|axis| {
                    let held = self.input.ground.movement[axis];
                    if held == 0 {
                        pressed.ground.movement[axis]
                    } else {
                        held
                    }
                }),
            },
        }
    }

    fn send(
        &mut self,
        audio: Option<&Frame>,
        snapshot: Option<&Frame>,
        now: Instant,
    ) -> io::Result<()> {
        if let Some(audio) = audio {
            self.peer.queue_frame(audio.clone(), false, now)?;
        }
        if let Some(snapshot) = snapshot {
            self.peer.queue_frame(snapshot.clone(), true, now)?;
        }
        self.peer.flush(now)
    }
}

pub(super) struct Host {
    listener: TcpListener,
    advertiser: Option<Advertiser>,
    pending: Vec<Handshake>,
    guests: [Option<GuestPeer>; MAX_PILOTS],
    campaign: Campaign,
    next_heartbeat: Instant,
    pub status: Option<Status>,
    pub addresses: Vec<Ipv4Addr>,
}

impl Host {
    pub fn new(difficulty: Difficulty, name: &str, now: Instant) -> Result<Self, Status> {
        Self::listen(net::endpoint(Ipv4Addr::UNSPECIFIED), difficulty, name, now)
    }

    fn listen(
        address: SocketAddrV4,
        difficulty: Difficulty,
        name: &str,
        now: Instant,
    ) -> Result<Self, Status> {
        let listener = net::listen(address).map_err(|error| match error.kind() {
            ErrorKind::AddrInUse => Status::PortBusy,
            _ => Status::HostFailed,
        })?;
        Ok(Self {
            listener,
            advertiser: Advertiser::new(address).ok(),
            pending: Vec::new(),
            guests: std::array::from_fn(|_| None),
            campaign: Campaign::new(difficulty, name),
            next_heartbeat: now,
            status: None,
            addresses: net::local_addresses(),
        })
    }

    pub fn snapshot(&self) -> SnapshotView<'_> {
        self.campaign.snapshot()
    }

    pub fn discovery_available(&self) -> bool {
        self.advertiser.is_some()
    }

    pub fn command(&mut self, revision: u64, action: Action) {
        self.campaign.command(HOST, revision, action);
    }

    pub fn poll(&mut self, now: Instant) {
        for slot in 1..MAX_PILOTS {
            if self.receive_guest(slot, now).is_err() {
                self.lose_guest(slot);
            }
        }
        self.accept_connections(now);
        self.advance_handshakes(now);

        let available =
            self.campaign.game.pilot_count() < MAX_PILOTS && self.campaign.phase == Phase::Lobby;
        if let Some(advertiser) = &self.advertiser {
            let details = available.then(|| LobbyDetails {
                name: self.campaign.names[HOST]
                    .as_deref()
                    .unwrap_or(DEFAULT_PLAYER_NAME),
                ship: self.campaign.game.solo_pilot().ship.kind,
                difficulty: self.campaign.game.difficulty,
            });
            if advertiser.poll(details).is_err() {
                self.advertiser = None;
            }
        }
    }

    pub fn update(&mut self, dt: f32, host_input: PilotInput, now: Instant) -> Vec<AudioCue> {
        let revision = self.campaign.revision;
        let guests = &mut self.guests;
        self.campaign.simulate(dt, || {
            let mut inputs = [PilotInput::default(); MAX_PILOTS];
            inputs[HOST] = host_input;
            for (input, guest) in inputs.iter_mut().zip(guests.iter_mut()).skip(1) {
                if let Some(guest) = guest.as_mut().filter(|guest| {
                    guest.input_revision == revision
                        && guest.input_sequence != 0
                        && now.duration_since(guest.input_at) < INPUT_MAX_AGE
                }) {
                    *input = guest.input_for_step();
                }
            }
            inputs
        });
        let cues = self.campaign.game.drain_audio_cues();
        if self.send_guests(&cues, now).is_err() {
            for slot in 1..MAX_PILOTS {
                if self.guests[slot].is_some() {
                    self.lose_guest(slot);
                }
            }
        }
        cues
    }

    fn lose_guest(&mut self, slot: usize) {
        self.guests[slot] = None;
        self.campaign.remove_guest(slot);
        self.status = Some(Status::GuestLost);
    }

    fn receive_guest(&mut self, slot: usize, now: Instant) -> io::Result<()> {
        let Some(guest) = &mut self.guests[slot] else {
            return Ok(());
        };
        for message in guest.peer.receive::<FromClient>(now)? {
            match message {
                FromClient::Input {
                    revision,
                    sequence,
                    keys,
                } if self.campaign.phase == Phase::Playing
                    && revision == self.campaign.revision =>
                {
                    guest.record_input(revision, sequence, keys, now);
                }
                FromClient::Input { .. } => {}
                FromClient::Command { revision, action } => {
                    self.campaign.command(slot, revision, action)
                }
                FromClient::Hello(_) | FromClient::Join { .. } => {
                    return Err(ErrorKind::InvalidData.into());
                }
            }
        }
        Ok(())
    }

    fn send_guests(&mut self, cues: &[AudioCue], now: Instant) -> io::Result<()> {
        if self.guests.iter().all(Option::is_none) {
            return Ok(());
        }
        let audio = if cues.is_empty() {
            None
        } else {
            Some(Frame::compact(
                &FromHost::<()>::Audio(cues.to_vec()),
                SNAPSHOT_LIMIT,
            )?)
        };
        let snapshot = if self.campaign.needs_snapshot || now >= self.next_heartbeat {
            let mut state = self.campaign.snapshot();
            if state.phase == Phase::Playing {
                state.input_ack = self.guests.each_ref().map(|guest| {
                    guest
                        .as_ref()
                        .filter(|guest| guest.input_revision == state.revision)
                        .map_or(InputProgress::default(), |guest| guest.applied_input)
                });
            }
            let frame = Frame::compact(&FromHost::State(Box::new(state)), SNAPSHOT_LIMIT)?;
            self.campaign.needs_snapshot = false;
            self.next_heartbeat = now + HEARTBEAT_PERIOD;
            Some(frame)
        } else {
            None
        };
        for slot in 1..MAX_PILOTS {
            if let Some(guest) = &mut self.guests[slot] {
                if guest.send(audio.as_ref(), snapshot.as_ref(), now).is_err() {
                    self.lose_guest(slot);
                }
            }
        }
        Ok(())
    }

    fn accept_connections(&mut self, now: Instant) {
        for _ in 0..MAX_HANDSHAKES {
            if self.pending.len() == MAX_HANDSHAKES {
                break;
            }
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if let Ok(peer) = Connection::new(stream, COMMAND_LIMIT, now) {
                self.pending.push(Handshake {
                    peer,
                    rejecting: false,
                });
            }
        }
    }

    fn advance_handshakes(&mut self, now: Instant) {
        let mut index = 0;
        while index < self.pending.len() {
            let handshake = &mut self.pending[index];
            if handshake.rejecting {
                if handshake.peer.flush(now).is_err() || handshake.peer.is_flushed() {
                    self.pending.swap_remove(index);
                } else {
                    index += 1;
                }
                continue;
            }

            let messages = handshake.peer.receive::<FromClient>(now);
            let (version, name) = match messages.as_deref() {
                Ok([]) => {
                    index += 1;
                    continue;
                }
                Ok([FromClient::Hello(version)]) => (*version, None),
                Ok([FromClient::Join { version, name }]) => (*version, Some(name.as_str())),
                _ => {
                    self.pending.swap_remove(index);
                    continue;
                }
            };

            let admission = name
                .filter(|_| version == VERSION)
                .ok_or(Status::Incompatible)
                .and_then(|name| {
                    if self.campaign.phase != Phase::Lobby {
                        return Err(Status::Full);
                    }
                    (1..MAX_PILOTS)
                        .find(|&slot| self.guests[slot].is_none())
                        .map(|slot| (slot, name))
                        .ok_or(Status::Full)
                });
            let (slot, name) = match admission {
                Ok(admission) => admission,
                Err(status) => {
                    let result = handshake.peer.queue_handshake(
                        &FromHost::<()>::Reject(status),
                        SNAPSHOT_LIMIT,
                        now,
                    );
                    if result.is_ok() {
                        handshake.rejecting = true;
                    } else {
                        self.pending.swap_remove(index);
                    }
                    continue;
                }
            };

            let mut peer = self.pending.swap_remove(index).peer;
            if peer
                .queue_handshake(
                    &FromHost::<()>::Welcome {
                        version: VERSION,
                        slot,
                    },
                    SNAPSHOT_LIMIT,
                    now,
                )
                .is_ok()
            {
                self.campaign.add_guest(slot, name);
                self.status = None;
                self.guests[slot] = Some(GuestPeer {
                    peer,
                    input: PilotInput::default(),
                    pressed: PilotInput::default(),
                    input_revision: self.campaign.revision,
                    input_sequence: 0,
                    applied_input: InputProgress::default(),
                    input_at: now,
                });
            }
        }
    }
}

enum GuestConnection {
    Connecting(Receiver<io::Result<TcpStream>>, String),
    Peer(Connection),
}

pub(super) struct Guest {
    connection: GuestConnection,
    pub slot: Option<usize>,
    pub state: Option<Snapshot<Game>>,
    pub prediction: Prediction,
    pub playback: Playback,
    next_input: Instant,
    last_sent_input: Option<(u64, PilotInput)>,
}

impl Guest {
    pub fn new(address: SocketAddrV4, name: &str, now: Instant) -> Result<Self, Status> {
        let receiver = net::connect(address).map_err(|_| Status::ConnectFailed)?;
        Ok(Self {
            connection: GuestConnection::Connecting(receiver, lan_name(name)),
            slot: None,
            state: None,
            prediction: Prediction::default(),
            playback: Playback::default(),
            next_input: now,
            last_sent_input: None,
        })
    }

    pub fn poll(&mut self, now: Instant) -> Result<Vec<AudioCue>, Status> {
        if let GuestConnection::Connecting(receiver, name) = &mut self.connection {
            let stream = match receiver.try_recv() {
                Err(TryRecvError::Empty) => return Ok(Vec::new()),
                Ok(Ok(stream)) => stream,
                _ => return Err(Status::ConnectFailed),
            };
            let mut peer =
                Connection::new(stream, SNAPSHOT_LIMIT, now).map_err(|_| Status::ConnectFailed)?;
            let join = FromClient::Join {
                version: VERSION,
                name: std::mem::take(name),
            };
            peer.queue_handshake(&join, COMMAND_LIMIT, now)
                .map_err(|_| Status::ConnectFailed)?;
            self.connection = GuestConnection::Peer(peer);
        }

        let mut cues = Vec::new();
        let mut states = Vec::new();
        if let GuestConnection::Peer(peer) = &mut self.connection {
            let error = if self.slot.is_some() {
                Status::HostLost
            } else {
                Status::ConnectFailed
            };
            for message in peer.receive::<FromHost<Game>>(now).map_err(|_| error)? {
                match message {
                    FromHost::Welcome {
                        version: VERSION,
                        slot,
                    } if self.slot.is_none() && (1..MAX_PILOTS).contains(&slot) => {
                        self.slot = Some(slot);
                    }
                    FromHost::Welcome { .. } => return Err(Status::Incompatible),
                    FromHost::Reject(status) if self.slot.is_none() => return Err(status),
                    FromHost::State(state)
                        if self
                            .slot
                            .is_some_and(|slot| state.game.pilots[slot].is_some())
                            && state.game.bounds == FIELD
                            && state.game.pilots[HOST].is_some() =>
                    {
                        states.push(state);
                    }
                    FromHost::Audio(mut audio) if self.slot.is_some() => cues.append(&mut audio),
                    _ => return Err(error),
                }
            }
            peer.flush(now).map_err(|_| error)?;
        }
        if let (Some(newest), Some(slot)) = (states.pop(), self.slot) {
            self.prediction
                .reconcile(self.state.as_ref(), &newest, slot);
            for state in states.into_iter().chain(std::iter::once(newest)) {
                if let Some(previous) = self.state.take() {
                    self.playback.record(previous, &state, slot);
                }
                self.state = Some(*state);
            }
        }
        Ok(cues)
    }

    pub fn send(
        &mut self,
        command: Option<Action>,
        input: PilotInput,
        now: Instant,
    ) -> Result<(), Status> {
        let (GuestConnection::Peer(peer), Some(state)) = (&mut self.connection, &self.state) else {
            return Ok(());
        };
        let revision = state.revision;
        if let Some(action) = command {
            peer.queue(
                &FromClient::Command { revision, action },
                COMMAND_LIMIT,
                false,
                now,
            )
            .map_err(|_| Status::HostLost)?;
        }
        let sequence = self.prediction.set_input(revision, input);
        // Send button edges immediately. Sample continuous cursor motion at the input rate.
        let discrete = |mut input: PilotInput| {
            input.ground.aim = None;
            input
        };
        let edge = self
            .last_sent_input
            .is_none_or(|(last_revision, last_input)| {
                last_revision != revision || discrete(last_input) != discrete(input)
            });
        if now >= self.next_input || edge {
            peer.queue(
                &FromClient::Input {
                    revision,
                    sequence,
                    keys: input,
                },
                COMMAND_LIMIT,
                !edge,
                now,
            )
            .map_err(|_| Status::HostLost)?;
            self.last_sent_input = Some((revision, input));
            self.next_input = now
                + if state.phase == Phase::Playing {
                    INPUT_PERIOD
                } else {
                    HEARTBEAT_PERIOD
                };
        }
        peer.flush(now).map_err(|_| Status::HostLost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{Asteroid, EnemyType, MissionObjective};
    use crate::systems::get_mission;
    use std::net::SocketAddr;

    const GUEST: usize = 1;

    fn create_host() -> Host {
        Host::listen(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            Difficulty::Nebula,
            "Host",
            Instant::now(),
        )
        .unwrap()
    }

    fn address(host: &Host) -> SocketAddrV4 {
        let SocketAddr::V4(address) = host.listener.local_addr().unwrap() else {
            unreachable!()
        };
        address
    }

    fn wait_for(host: &mut Host, guest: &mut Guest, condition: impl Fn(&Host, &Guest) -> bool) {
        for _ in 0..500 {
            let now = Instant::now();
            host.poll(now);
            host.update(STEP as f32, PilotInput::default(), now);
            guest.poll(now).unwrap();
            if condition(host, guest) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("condition failed in phase {:?}", host.campaign.phase);
    }

    fn connect(host: &mut Host) -> Guest {
        connect_as(host, "Guest")
    }

    fn connect_as(host: &mut Host, name: &str) -> Guest {
        let mut guest = Guest::new(address(host), name, Instant::now()).unwrap();
        wait_for(host, &mut guest, |_, guest| {
            guest
                .state
                .as_ref()
                .is_some_and(|state| state.phase == Phase::Lobby)
        });
        guest
    }

    fn guest_command(guest: &mut Guest, action: Action) {
        guest
            .send(Some(action), PilotInput::default(), Instant::now())
            .unwrap();
    }

    fn host_command(host: &mut Host, action: Action) {
        host.command(host.campaign.revision, action);
    }

    fn wait_for_phase(host: &mut Host, guest: &mut Guest, phase: Phase) {
        wait_for(host, guest, |_, guest| {
            guest
                .state
                .as_ref()
                .is_some_and(|state| state.phase == phase)
        });
    }

    #[test]
    fn guest_buffers_world_frames_while_using_the_latest_host_state() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        host.campaign.transition(Phase::Playing);
        for tick in 1..=4 {
            host.campaign.simulation_tick = tick;
            host.campaign.game.score = tick as u32;
            host.campaign.needs_snapshot = true;
            host.send_guests(&[], Instant::now()).unwrap();
        }
        for _ in 0..100 {
            guest.poll(Instant::now()).unwrap();
            if guest.state.as_ref().unwrap().tick == 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        let latest = guest.state.as_ref().unwrap();
        assert_eq!(latest.tick, 4);
        assert_eq!(latest.game.score, 4);
        assert_eq!(guest.playback.world(latest, 0.0).score, 1);
        assert_eq!(guest.playback.world(latest, STEP as f32).score, 2);
    }

    #[test]
    fn lobby_keeps_names_and_selected_ships_in_their_slots() {
        let mut host = create_host();
        host_command(&mut host, Action::SelectShip(ShipKind::Vector));
        let mut first = connect_as(&mut host, "Ирина");
        let mut second = connect_as(&mut host, "Sam");
        guest_command(&mut first, Action::SelectShip(ShipKind::Specter));
        guest_command(&mut first, Action::Ready);
        wait_for(&mut host, &mut second, |_, guest| {
            guest.state.as_ref().unwrap().ready[1]
        });

        assert_eq!(second.slot, Some(2));
        let state = second.state.as_ref().unwrap();
        assert_eq!(
            state.names.each_ref().map(Option::as_deref),
            [Some("Host"), Some("Ирина"), Some("Sam"), None]
        );
        assert_eq!(state.game.solo_pilot().ship.kind, ShipKind::Vector);
        assert_eq!(
            state.game.pilots[1].as_ref().unwrap().ship.kind,
            ShipKind::Specter
        );
        assert!(!state.ready[2]);

        drop(first);
        wait_for(&mut host, &mut second, |_, guest| {
            let state = guest.state.as_ref().unwrap();
            state.names[1].is_none() && state.game.pilots[1].is_none()
        });
        let mut replacement = connect_as(&mut host, "  Alex\n  ");
        assert_eq!(replacement.slot, Some(1));
        let state = replacement.state.as_ref().unwrap();
        assert_eq!(state.names[1].as_deref(), Some("Alex"));
        assert_eq!(state.names[2].as_deref(), Some("Sam"));
        assert!(!state.ready[1]);
        assert_eq!(
            state.game.pilots[1].as_ref().unwrap().ship.kind,
            ShipKind::Alpha
        );

        guest_command(&mut replacement, Action::Ready);
        guest_command(&mut second, Action::SelectShip(ShipKind::Specter));
        guest_command(&mut second, Action::Ready);
        wait_for(&mut host, &mut second, |host, _| {
            host.snapshot().guests_ready()
        });
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut second, Phase::Briefing);
        let state = second.state.as_ref().unwrap();
        assert_eq!(state.game.solo_pilot().ship.kind, ShipKind::Vector);
        assert_eq!(
            state.game.pilots[2].as_ref().unwrap().ship.kind,
            ShipKind::Specter
        );
        assert_eq!(state.names[2].as_deref(), Some("Sam"));
    }

    #[test]
    fn guest_receives_each_battle_update_at_sixty_fps() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);

        let start = Instant::now();
        let input = PilotInput {
            right: true,
            ..PilotInput::default()
        };
        for frame in 1..=4 {
            let now = start + Duration::from_secs_f64(STEP * f64::from(frame));
            host.update(STEP as f32, input, now);
            let expected = host.campaign.game.solo_pilot().ship.rotation;
            for _ in 0..100 {
                guest.poll(now).unwrap();
                if guest
                    .state
                    .as_ref()
                    .unwrap()
                    .game
                    .solo_pilot()
                    .ship
                    .rotation
                    == expected
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(
                guest
                    .state
                    .as_ref()
                    .unwrap()
                    .game
                    .solo_pilot()
                    .ship
                    .rotation,
                expected,
                "guest missed simulation update on frame {frame}",
            );
        }
    }

    #[test]
    fn guest_tap_survives_a_batched_release_and_waits_for_a_simulation_step() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        host.campaign.pending_time = 0.0;
        host.campaign.game.asteroids.clear();

        let tap = PilotInput {
            fire: true,
            heading: Some(90),
            ..PilotInput::default()
        };
        guest.send(None, tap, Instant::now()).unwrap();
        guest
            .send(None, PilotInput::default(), Instant::now())
            .unwrap();
        for _ in 0..100 {
            host.poll(Instant::now());
            let remote = host.guests[GUEST].as_ref().unwrap();
            if remote.pressed.fire && !remote.input.fire {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let remote = host.guests[GUEST].as_ref().unwrap();
        assert!(remote.pressed.fire);
        assert!(!remote.input.fire);

        let start_rotation = host.campaign.game.pilots[GUEST]
            .as_ref()
            .unwrap()
            .ship
            .rotation;
        let half_step = (STEP / 2.0) as f32;
        assert!(!host
            .update(half_step, PilotInput::default(), Instant::now())
            .contains(&AudioCue::PlayerShot));
        assert_eq!(
            host.guests[GUEST].as_ref().unwrap().applied_input,
            InputProgress::default()
        );
        assert!(host
            .update(half_step, PilotInput::default(), Instant::now())
            .contains(&AudioCue::PlayerShot));
        assert!(
            host.campaign.game.pilots[GUEST]
                .as_ref()
                .unwrap()
                .ship
                .rotation
                > start_rotation
        );
        let remote = host.guests[GUEST].as_ref().unwrap();
        assert_eq!(remote.applied_input.sequence, remote.input_sequence);
        assert_eq!(remote.applied_input.steps, 1);

        host.campaign.game.pilots[GUEST]
            .as_mut()
            .unwrap()
            .ship
            .shoot_timer = 0.0;
        assert!(!host
            .update(STEP as f32, PilotInput::default(), Instant::now())
            .contains(&AudioCue::PlayerShot));
    }

    #[test]
    fn guest_moves_before_host_response_and_replays_only_unconfirmed_steps() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        host.campaign.pending_time = 0.0;
        host.campaign.game.asteroids.clear();

        let state = guest.state.as_ref().unwrap();
        let pilot = state.game.pilots[GUEST].as_ref().unwrap();
        let start = pilot.ship.pos;
        let input = PilotInput {
            thrust: true,
            heading: Some(90),
            ..PilotInput::default()
        };
        let half_step = (STEP / 2.0) as f32;
        let early = guest
            .prediction
            .advance(state.revision, pilot, FIELD, input, half_step)
            .unwrap();
        assert!(early.rotation > pilot.ship.rotation);
        assert!(early.pos.x > start.x);
        assert_eq!(
            host.campaign.game.pilots[GUEST].as_ref().unwrap().ship.pos,
            start
        );

        let two_steps = guest
            .prediction
            .advance(state.revision, pilot, FIELD, input, half_step * 3.0)
            .unwrap();
        let now = Instant::now();
        guest.send(None, input, now).unwrap();
        for _ in 0..100 {
            host.poll(Instant::now());
            if host.guests[GUEST].as_ref().unwrap().input == input {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let now = Instant::now();
        host.update(STEP as f32, PilotInput::default(), now);
        for _ in 0..100 {
            guest.poll(Instant::now()).unwrap();
            if guest.state.as_ref().unwrap().input_ack[GUEST].steps > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }

        let state = guest.state.as_ref().unwrap();
        let pilot = state.game.pilots[GUEST].as_ref().unwrap();
        assert_eq!(state.input_ack[GUEST].steps, 1);
        assert!(pilot.ship.pos.x > start.x && pilot.ship.pos.x < two_steps.pos.x);
        assert!(pilot.ship.vel.x > 0.0);
        assert_eq!(
            pilot.ship.engine.ramp_up,
            host.campaign.game.pilots[GUEST]
                .as_ref()
                .unwrap()
                .ship
                .engine
                .ramp_up
        );
        let replayed = guest
            .prediction
            .advance(state.revision, pilot, FIELD, input, 0.0)
            .unwrap();
        assert_eq!(replayed.pos, two_steps.pos);
        assert!((replayed.rotation - two_steps.rotation).abs() < 0.001);
        assert_eq!(replayed.vel, two_steps.vel);
    }

    #[test]
    fn loopback_campaign_synchronizes_combat_upgrades_and_returns_to_lobby() {
        let mut host = create_host();
        let mut guest = connect(&mut host);

        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.phase, Phase::Lobby);
        host_command(&mut host, Action::CycleDifficulty);
        guest_command(&mut guest, Action::SelectShip(ShipKind::Delta));
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |_, guest| {
            guest.state.as_ref().unwrap().ready[GUEST]
        });
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Briefing);
        let state = guest.state.as_ref().unwrap();
        assert_eq!(state.game.current_mission.objectives[0].target(), 12);
        assert_eq!(state.game.current_mission.asteroid_count, 14);
        assert!(state.game.difficulty == Difficulty::Supernova);
        assert!(state.game.pilots[GUEST].as_ref().unwrap().ship.kind == ShipKind::Delta);

        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        let initial = guest.state.as_ref().unwrap().game.pilots[GUEST]
            .as_ref()
            .unwrap()
            .ship
            .pos;
        guest
            .send(
                None,
                PilotInput {
                    right: true,
                    thrust: true,
                    fire: true,
                    ..PilotInput::default()
                },
                Instant::now(),
            )
            .unwrap();
        wait_for(&mut host, &mut guest, |_, guest| {
            let game = &guest.state.as_ref().unwrap().game;
            game.pilots[GUEST].as_ref().unwrap().ship.pos != initial && !game.bullets.is_empty()
        });
        {
            let game = &mut host.campaign.game;
            let pos = vec2(200.0, 300.0);
            let shot = game
                .bullets
                .iter_mut()
                .find(|bullet| bullet.owner == Some(GUEST))
                .unwrap();
            shot.pos = pos;
            shot.vel = Vec2::ZERO;
            game.asteroids = vec![Asteroid {
                pos,
                vel: Vec2::ZERO,
                radius: 10.0,
                is_rare: false,
            }];
            game.mission_progress.enemies_defeated = 12;
            game.mission_progress.asteroids_destroyed = 14;
            game.pilots[HOST].as_mut().unwrap().ship.rare_metal = 30;
            let guest_pilot = game.pilots[GUEST].as_mut().unwrap();
            guest_pilot.ship.rare_metal = 60;
            guest_pilot.ship.health = 0.0;
            game.score = 850;
        }
        wait_for_phase(&mut host, &mut guest, Phase::Success);
        let state = guest.state.as_ref().unwrap();
        let game = &state.game;
        assert_eq!(game.mission_progress.enemies_defeated, 12);
        assert_eq!(game.score, 950);
        assert_eq!(state.mvp, host.snapshot().mvp);
        assert_eq!(
            state.mvp,
            Some(MatchMvp {
                name: "Guest".to_owned(),
                ship: ShipKind::Delta,
                points: 10,
            })
        );
        let stale_revision = host.campaign.revision;
        wait_for_phase(&mut host, &mut guest, Phase::UpgradeBay);
        assert!(guest.state.as_ref().unwrap().mvp.is_none());

        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.phase, Phase::UpgradeBay);
        host.command(stale_revision, Action::Buy(UpgradeId::ReinforcedHull));
        assert_eq!(host.campaign.game.solo_pilot().ship.rare_metal, 30);
        host_command(&mut host, Action::Buy(UpgradeId::ReinforcedHull));
        guest_command(&mut guest, Action::Buy(UpgradeId::WeaponTuning));
        guest_command(&mut guest, Action::Buy(UpgradeId::DualCannons));
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |_, guest| {
            guest.state.as_ref().unwrap().ready[GUEST]
        });
        let game = &guest.state.as_ref().unwrap().game;
        let host_pilot = game.solo_pilot();
        let guest_pilot = game.pilots[GUEST].as_ref().unwrap();
        assert_eq!(host_pilot.ship.rare_metal, 18);
        assert_eq!(guest_pilot.ship.rare_metal, 12);
        assert_eq!(host_pilot.upgrade_level(UpgradeId::ReinforcedHull), 1);
        assert_eq!(guest_pilot.upgrade_level(UpgradeId::WeaponTuning), 1);
        assert_eq!(host_pilot.upgrade_level(UpgradeId::WeaponTuning), 0);
        assert_eq!(guest_pilot.upgrade_level(UpgradeId::DualCannons), 1);
        assert_eq!(host_pilot.upgrade_level(UpgradeId::DualCannons), 0);

        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Briefing);
        assert_eq!(
            guest.state.as_ref().unwrap().game.current_mission.level_id,
            2
        );
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        host.campaign.game.asteroids.clear();
        wait_for(&mut host, &mut guest, |_, guest| {
            guest
                .state
                .as_ref()
                .unwrap()
                .game
                .enemy_ships
                .iter()
                .any(|enemy| enemy.enemy_type == EnemyType::Interceptor)
        });
        host.campaign.game.pilots[HOST]
            .as_mut()
            .unwrap()
            .ship
            .health = 0.0;
        wait_for(&mut host, &mut guest, |_, guest| {
            guest
                .state
                .as_ref()
                .is_some_and(|state| !state.game.solo_pilot().is_alive())
        });
        let game = &guest.state.as_ref().unwrap().game;
        assert!(!game.solo_pilot().is_alive());
        assert!(game.pilots[GUEST].as_ref().unwrap().is_alive());
        host.campaign.game.pilots[GUEST]
            .as_mut()
            .unwrap()
            .ship
            .health = 0.0;
        wait_for_phase(&mut host, &mut guest, Phase::Defeat);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Lobby);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |_, guest| {
            guest.state.as_ref().unwrap().ready[GUEST]
        });
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Briefing);
        assert_eq!(guest.state.as_ref().unwrap().game.score, 0);
        assert_eq!(
            guest.state.as_ref().unwrap().game.current_mission.level_id,
            1
        );
    }

    #[test]
    fn dreadnought_pair_synchronizes_remaining_boss_and_mission_completion() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        host.campaign.game.current_mission = get_mission(7);
        host.campaign.transition(Phase::UpgradeBay);
        wait_for_phase(&mut host, &mut guest, Phase::UpgradeBay);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Briefing);
        let state = guest.state.as_ref().unwrap();
        assert_eq!(state.game.current_mission.level_id, 8);
        assert_eq!(state.game.current_mission.dreadnought_count(), 2);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        assert_eq!(guest.state.as_ref().unwrap().game.bosses.len(), 2);

        let game = &mut host.campaign.game;
        game.mission_progress.enemies_defeated = 9;
        game.bosses[0].health = 0.0;
        wait_for(&mut host, &mut guest, |_, guest| {
            let state = guest.state.as_ref().unwrap();
            state.phase == Phase::Playing
                && state.game.mission_progress.bosses_defeated == 1
                && state.game.bosses.len() == 1
        });

        host.campaign.game.bosses[0].health = 0.0;
        wait_for_phase(&mut host, &mut guest, Phase::Success);
        let game = &guest.state.as_ref().unwrap().game;
        assert_eq!(game.mission_progress.bosses_defeated, 2);
        assert!(game.bosses.is_empty());
    }

    #[test]
    fn ground_mission_runs_over_lan_and_returns_to_space_after_a_guest_leaves() {
        use crate::components::MissionKind;
        use crate::game::ground::{GroundInput, GroundPickupKind, GroundRobot, WAVE_COUNT};

        let mut host = create_host();
        let mut guest = connect(&mut host);
        host.campaign.game.current_mission = get_mission(2);
        host.campaign.transition(Phase::UpgradeBay);
        wait_for_phase(&mut host, &mut guest, Phase::UpgradeBay);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Briefing);
        assert_eq!(
            guest.state.as_ref().unwrap().game.current_mission.kind,
            MissionKind::Ground
        );
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);

        let ground = host.campaign.game.ground.as_mut().unwrap();
        assert_eq!(ground.remaining, 12);
        let state = guest.state.as_ref().unwrap();
        assert_eq!(state.game.ground.as_ref().unwrap().cover, ground.cover);
        assert_eq!(ground.cover.len(), 8);
        let initial = ground.pilots[GUEST].unwrap().pos;
        let target = initial + vec2(75.0, 0.0);
        ground.robots.push(GroundRobot::new(target, 0.0, false));
        ground.remaining += 1;
        let input = PilotInput {
            fire: true,
            ground: GroundInput {
                aim: Some((target.x as u16, target.y as u16)),
                movement: [0, -1],
            },
            ..PilotInput::default()
        };
        let state = guest.state.as_ref().unwrap();
        let predicted = guest
            .prediction
            .advance_ground(
                state.revision,
                state.game.ground.as_ref().unwrap().pilots[GUEST].unwrap(),
                input,
                STEP as f32,
                &state.game.ground.as_ref().unwrap().cover,
            )
            .unwrap();
        assert!(predicted.pos.y < initial.y);
        assert_eq!(
            host.campaign.game.ground.as_ref().unwrap().pilots[GUEST]
                .unwrap()
                .pos,
            initial
        );
        guest.send(None, input, Instant::now()).unwrap();
        wait_for(&mut host, &mut guest, |_, guest| {
            let game = &guest.state.as_ref().unwrap().game;
            let ground = game.ground.as_ref().unwrap();
            game.score > 0 && ground.pilots[GUEST].unwrap().pos.y < initial.y
        });
        assert!(
            host.campaign.game.pilots[GUEST]
                .as_ref()
                .unwrap()
                .mission_points()
                > 0
        );

        let ground = host.campaign.game.ground.as_mut().unwrap();
        ground.wave = WAVE_COUNT;
        ground.remaining = 0;
        ground.spawn_in = 10.0;
        ground.robots.clear();
        wait_for(&mut host, &mut guest, |_, guest| {
            let state = guest.state.as_ref().unwrap();
            state.phase == Phase::Playing && state.game.ground.as_ref().unwrap().reward_time > 0.0
        });
        let gold = guest
            .state
            .as_ref()
            .unwrap()
            .game
            .ground
            .as_ref()
            .unwrap()
            .pickups
            .iter()
            .find(|pickup| matches!(pickup.kind, GroundPickupKind::Gold(_)))
            .copied()
            .unwrap();
        let host_gold = host.campaign.game.solo_pilot().ship.rare_metal;
        let guest_gold = host.campaign.game.pilots[GUEST]
            .as_ref()
            .unwrap()
            .ship
            .rare_metal;
        host.campaign.game.ground.as_mut().unwrap().pilots[GUEST]
            .as_mut()
            .unwrap()
            .pos = gold.pos;
        wait_for(&mut host, &mut guest, |_, guest| {
            let game = &guest.state.as_ref().unwrap().game;
            game.pilots[GUEST].as_ref().unwrap().ship.rare_metal == guest_gold + 3
                && game.solo_pilot().ship.rare_metal == host_gold
                && !game.ground.as_ref().unwrap().pickups.iter().any(|pickup| {
                    matches!(pickup.kind, GroundPickupKind::Gold(_)) && pickup.pos == gold.pos
                })
        });

        host.campaign.game.ground.as_mut().unwrap().pilots[GUEST]
            .as_mut()
            .unwrap()
            .health = 0.0;
        wait_for(&mut host, &mut guest, |_, guest| {
            let state = guest.state.as_ref().unwrap();
            state.phase == Phase::Playing && !state.game.pilot_is_alive(GUEST)
        });
        drop(guest);
        for _ in 0..100 {
            host.poll(Instant::now());
            if host.guests[GUEST].is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let ground = host.campaign.game.ground.as_mut().unwrap();
        assert!(ground.pilots[GUEST].is_none());
        let gold_positions: Vec<_> = ground
            .pickups
            .iter()
            .filter_map(|pickup| {
                matches!(pickup.kind, GroundPickupKind::Gold(_)).then_some(pickup.pos)
            })
            .collect();
        assert_eq!(gold_positions.len(), 5);
        let now = Instant::now();
        for pos in gold_positions {
            host.campaign.game.ground.as_mut().unwrap().pilots[HOST]
                .as_mut()
                .unwrap()
                .pos = pos;
            host.update(STEP as f32, PilotInput::default(), now);
        }
        assert_eq!(host.campaign.phase, Phase::Success);
        assert_eq!(
            host.campaign.game.solo_pilot().ship.rare_metal,
            host_gold + 15
        );
        host.update(VICTORY_DURATION as f32, PilotInput::default(), now);
        assert_eq!(host.campaign.phase, Phase::UpgradeBay);
        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.game.current_mission.level_id, 4);
        assert_eq!(host.campaign.game.current_mission.kind, MissionKind::Space);
        assert!(host.campaign.game.ground.is_none());
        assert_eq!(
            host.campaign.game.solo_pilot().ship.rare_metal,
            host_gold + 15
        );
    }

    #[test]
    fn four_pilots_share_a_battle_with_independent_input_and_disconnects() {
        let mut host = create_host();
        let [mut first, mut second, mut third] = std::array::from_fn(|_| connect(&mut host));
        assert_eq!(
            [first.slot, second.slot, third.slot],
            [Some(1), Some(2), Some(3)]
        );

        guest_command(&mut first, Action::Ready);
        guest_command(&mut third, Action::Ready);
        wait_for(&mut host, &mut first, |host, _| {
            host.snapshot().ready_guests() == 2
        });
        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.phase, Phase::Lobby);
        guest_command(&mut second, Action::Ready);
        wait_for(&mut host, &mut second, |host, _| {
            host.snapshot().guests_ready()
        });
        host_command(&mut host, Action::Advance);
        host_command(&mut host, Action::Advance);
        for guest in [&mut first, &mut second, &mut third] {
            wait_for_phase(&mut host, guest, Phase::Playing);
            let game = &guest.state.as_ref().unwrap().game;
            assert_eq!(game.bounds, FIELD);
            assert_eq!(game.pilot_count(), MAX_PILOTS);
        }
        let mut input = PilotInput {
            left: true,
            ..PilotInput::default()
        };
        first.send(None, input, Instant::now()).unwrap();
        input.left = false;
        input.right = true;
        third.send(None, input, Instant::now()).unwrap();
        let both_turning = |_: &Host, guest: &Guest| {
            let pilots = &guest.state.as_ref().unwrap().game.pilots;
            pilots[1].as_ref().unwrap().ship.rotation < 0.0
                && pilots[2].as_ref().unwrap().ship.rotation == 0.0
                && pilots[3].as_ref().unwrap().ship.rotation > 0.0
        };
        wait_for(&mut host, &mut third, both_turning);
        wait_for(&mut host, &mut first, both_turning);

        drop(second);
        wait_for(&mut host, &mut third, |_, guest| {
            guest.state.as_ref().unwrap().game.pilots[2].is_none()
        });
        assert_eq!(host.campaign.phase, Phase::Playing);
        assert!(host.guests[1].is_some() && host.guests[3].is_some());
        assert_eq!(third.slot, Some(3));
    }

    #[test]
    fn loopback_declines_extra_guest_and_incompatible_protocol() {
        let mut host = create_host();
        let guests: [_; MAX_PILOTS - 1] = std::array::from_fn(|_| connect(&mut host));
        let mut extra = Guest::new(address(&host), "Extra", Instant::now()).unwrap();
        let wrong = TcpStream::connect(address(&host)).unwrap();
        let mut incompatible = Connection::new(wrong, SNAPSHOT_LIMIT, Instant::now()).unwrap();
        let now = Instant::now();
        incompatible
            .queue_handshake(
                &FromClient::Join {
                    version: VERSION - 1,
                    name: "Previous version".to_owned(),
                },
                COMMAND_LIMIT,
                now,
            )
            .unwrap();
        incompatible.flush(now).unwrap();
        let mut full = false;
        let mut version = false;
        for _ in 0..500 {
            let now = Instant::now();
            host.poll(now);
            if !full {
                full = matches!(extra.poll(now), Err(Status::Full));
            }
            if !version {
                version = matches!(
                    incompatible
                        .receive::<FromHost<Game>>(now)
                        .unwrap()
                        .as_slice(),
                    [FromHost::Reject(Status::Incompatible)]
                );
            }
            if full && version {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(full && version);
        assert_eq!(host.campaign.game.pilot_count(), MAX_PILOTS);
        assert!(guests
            .iter()
            .enumerate()
            .all(|(index, guest)| guest.slot == Some(index + 1)));
    }

    #[test]
    fn guest_disconnect_in_battle_preserves_current_scaling() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        host_command(&mut host, Action::Advance);
        host_command(&mut host, Action::Advance);
        wait_for_phase(&mut host, &mut guest, Phase::Playing);
        drop(guest);
        wait_until_guest_leaves(&mut host);

        assert_eq!(host.campaign.phase, Phase::Playing);
        assert_eq!(host.campaign.game.current_mission.asteroid_count, 14);
        let now = Instant::now();
        host.update(0.0, PilotInput::default(), now);
        host.campaign.transition(Phase::Success);
        host.update(VICTORY_DURATION as f32, PilotInput::default(), now);
        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.phase, Phase::Briefing);
        let mission = &host.campaign.game.current_mission;
        assert_eq!(mission.asteroid_count, 8);
        assert_eq!(mission.objectives[1].target(), 5);
    }

    #[test]
    fn guest_disconnect_unblocks_upgrade_bay_and_rescales_pending_briefing() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        host.campaign.transition(Phase::UpgradeBay);
        host.campaign.game.solo_pilot_mut().ship.rare_metal = 55;
        host_command(&mut host, Action::Ready);
        wait_for_phase(&mut host, &mut guest, Phase::UpgradeBay);
        guest_command(&mut guest, Action::Ready);
        wait_for(&mut host, &mut guest, |host, _| host.campaign.ready[GUEST]);
        assert!(host.campaign.ready[HOST]);
        host_command(&mut host, Action::Buy(UpgradeId::ReinforcedHull));
        assert_eq!(host.campaign.game.solo_pilot().ship.rare_metal, 43);

        drop(guest);
        wait_until_guest_leaves(&mut host);
        host_command(&mut host, Action::Buy(UpgradeId::WeaponTuning));
        assert_eq!(host.campaign.game.solo_pilot().ship.rare_metal, 25);
        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.phase, Phase::Briefing);

        let mut host = create_host();
        let guest = connect(&mut host);
        host.campaign.ready[GUEST] = true;
        host_command(&mut host, Action::Advance);
        assert_eq!(host.campaign.game.current_mission.asteroid_count, 14);
        drop(guest);
        wait_until_guest_leaves(&mut host);
        assert_eq!(host.campaign.phase, Phase::Briefing);
        assert_eq!(host.campaign.game.current_mission.asteroid_count, 9);
    }

    fn wait_until_guest_leaves(host: &mut Host) {
        for _ in 0..500 {
            host.poll(Instant::now());
            if host.guests[GUEST].is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(host.status, Some(Status::GuestLost));
    }

    #[test]
    fn guest_reports_loss_of_host() {
        let mut host = create_host();
        let mut guest = connect(&mut host);
        drop(host);
        for _ in 0..500 {
            match guest.poll(Instant::now()) {
                Err(Status::HostLost) => return,
                Err(status) => panic!("unexpected status {status:?}"),
                Ok(_) => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        panic!("guest did not detect loss of host");
    }

    #[test]
    fn surviving_pilot_can_finish_and_destroyed_pilot_respawns() {
        let mut campaign = Campaign::new(Difficulty::Nebula, "Host");
        campaign.add_guest(GUEST, "Guest");
        campaign.game.solo_pilot_mut().ship.rare_metal = 21;
        assert!(matches!(
            campaign
                .game
                .solo_pilot_mut()
                .buy_upgrade(UpgradeId::ReinforcedHull),
            crate::game::BuyUpgradeResult::Bought
        ));

        campaign.game.start_mission();
        campaign.transition(Phase::Playing);
        campaign.game.solo_pilot_mut().ship.health = 0.0;
        campaign.game.mission_progress.enemies_defeated = 100;
        campaign.game.mission_progress.asteroids_destroyed = 100;
        campaign.simulate(0.05, || [PilotInput::default(); MAX_PILOTS]);
        assert_eq!(campaign.phase, Phase::Success);
        assert_eq!(campaign.snapshot().mvp.as_ref().unwrap().name, "Guest");

        campaign.simulate(VICTORY_DURATION as f32, || {
            [PilotInput::default(); MAX_PILOTS]
        });
        campaign.command(GUEST, campaign.revision, Action::Ready);
        campaign.command(HOST, campaign.revision, Action::Advance);
        campaign.command(HOST, campaign.revision, Action::Advance);
        for _ in 0..18 {
            campaign.simulate(0.25, || [PilotInput::default(); MAX_PILOTS]);
        }
        let pilot = campaign.game.solo_pilot();
        assert!(pilot.is_alive());
        assert_eq!(pilot.ship.health, pilot.ship.max_health);
        assert_eq!(pilot.ship.rare_metal, 9);
        assert_eq!(pilot.upgrade_level(UpgradeId::ReinforcedHull), 1);
    }

    #[test]
    fn victory_opens_the_upgrade_bay_after_three_seconds_without_input() {
        let mut campaign = Campaign::new(Difficulty::Nebula, "Host");
        campaign.transition(Phase::Success);
        let victory_revision = campaign.revision;

        campaign.command(HOST, victory_revision, Action::Advance);
        campaign.simulate(2.75, || panic!("victory should not run combat"));
        assert_eq!(campaign.phase, Phase::Success);
        assert_eq!(campaign.revision, victory_revision);
        assert!(campaign.snapshot().mvp.is_some());

        campaign.needs_snapshot = false;
        campaign.simulate(0.25, || panic!("victory should not run combat"));
        assert_eq!(campaign.phase, Phase::UpgradeBay);
        assert_eq!(campaign.revision, victory_revision + 1);
        assert!(campaign.needs_snapshot);
        assert!(campaign.snapshot().mvp.is_none());
    }

    #[test]
    fn mvp_stays_on_the_victory_screen_after_the_winner_disconnects() {
        let mut campaign = Campaign::new(Difficulty::Nebula, "Host");
        campaign.add_guest(GUEST, "Guest");
        campaign.game.solo_pilot_mut().ship.health = 0.0;
        campaign.transition(Phase::Success);

        let mvp = campaign.snapshot().mvp.unwrap();
        assert_eq!(mvp.name, "Guest");
        campaign.remove_guest(GUEST);
        assert_eq!(campaign.snapshot().mvp, Some(mvp));
    }

    #[test]
    fn dreadnought_health_scales_but_its_wave_schedule_does_not() {
        let mut campaign = Campaign::new(Difficulty::Supernova, "Host");
        campaign.game.current_mission = get_mission(5);
        campaign.game.start_mission();
        let (hp, delay) = {
            let boss = campaign.game.bosses.first().unwrap();
            (boss.max_health, boss.summon_timer)
        };
        campaign.add_guest(GUEST, "Guest");
        campaign.game.prepare_lan_mission();
        campaign.game.start_mission();
        let boss = campaign.game.bosses.first().unwrap();
        assert_eq!(boss.health, hp * 1.5);
        assert_eq!(boss.health, boss.max_health);
        assert_eq!(boss.summon_timer, delay);
        assert!(campaign
            .game
            .current_mission
            .objectives
            .contains(&MissionObjective::DefeatBosses(1)));
    }
}

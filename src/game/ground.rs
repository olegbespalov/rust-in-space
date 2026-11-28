mod cover;

use super::{physics::circle_contact_time, BattleOutcome, PilotInput, MAX_PILOTS};
use crate::audio::AudioCue;
use crate::components::Difficulty;
pub use cover::{CoverKind, GroundCover};
use macroquad::{prelude::*, rand::RandGenerator};
use serde::{Deserialize, Serialize};
use std::{collections::hash_map::RandomState, f32::consts::TAU, hash::BuildHasher};

pub const FIELD: Vec2 = vec2(1920.0, 1080.0);
pub const WAVE_COUNT: u32 = 3;
pub const MAX_HEALTH: f32 = 100.0;
pub const GATES: [Vec2; 4] = [
    vec2(FIELD.x / 2.0, 120.0),
    vec2(FIELD.x - 160.0, FIELD.y / 2.0),
    vec2(FIELD.x / 2.0, FIELD.y - 120.0),
    vec2(160.0, FIELD.y / 2.0),
];
const ARENA_INSET: Vec2 = vec2(150.0, 112.0);
const WALK_SPEED: f32 = 305.0;
const MAX_STEP: f32 = 1.0 / 60.0;
const ROBOT_SPEED: f32 = 160.0;
const ACTOR_RADIUS: f32 = 21.0;
const ROBOT_HEALTH: u32 = 36;
const CARBINE_DAMAGE: u32 = 18;
const SHOT_SPEED: f32 = 980.0;
const ROBOT_SHOT_SPEED: f32 = 380.0;
const ROBOT_SHOT_RANGE: f32 = 680.0;
const ROBOT_SHOT_DAMAGE: f32 = 13.0;
const ROBOT_WINDUP: f32 = 0.36;
const CONTACT_RADIUS: f32 = 38.0;
const CONTACT_DAMAGE: f32 = 18.0;
const SPAWN_INTERVAL: f32 = 0.63;
const WAVE_BREAK: f32 = 4.0;
const PICKUP_RADIUS: f32 = 37.0;
const RAPID_FIRE_DURATION: f32 = 9.0;
const HEALTH_STATION: Vec2 = vec2(FIELD.x / 2.0 - 175.0, FIELD.y / 2.0 + 85.0);
const RAPID_FIRE_STATION: Vec2 = vec2(FIELD.x / 2.0 + 175.0, FIELD.y / 2.0 - 85.0);
pub(super) const GOLD_PILES: usize = 6;
pub(super) const GOLD_PER_PILE: u32 = 3;
const REWARD_DURATION: f32 = 15.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GroundInput {
    pub movement: [i8; 2],
    pub aim: Option<(u16, u16)>,
}

impl GroundInput {
    fn direction(self) -> Vec2 {
        let [x, y] = self.movement.map(|axis| axis.clamp(-1, 1));
        vec2(f32::from(x), f32::from(y)).normalize_or_zero()
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct GroundPilot {
    pub pos: Vec2,
    pub facing: f32,
    pub health: f32,
    pub walk_phase: f32,
    pub rapid_fire: f32,
    pub hurt_timer: f32,
    #[serde(skip)]
    shot_timer: f32,
}

impl GroundPilot {
    fn new(pos: Vec2) -> Self {
        Self {
            pos,
            facing: -std::f32::consts::FRAC_PI_2,
            health: MAX_HEALTH,
            walk_phase: 0.0,
            rapid_fire: 0.0,
            hurt_timer: 0.0,
            shot_timer: 0.0,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.health > 0.0
    }

    pub fn advance_movement(&mut self, input: GroundInput, dt: f32, cover: &[GroundCover]) {
        let old_pos = self.pos;
        self.correct_position(input.direction() * WALK_SPEED * dt, cover);
        self.point_at(input.aim);
        if self.pos.distance_squared(old_pos) > 0.0001 {
            self.walk_phase = (self.walk_phase + dt * 3.6) % 1.0;
        } else {
            self.walk_phase = 0.0;
        }
    }

    pub fn correct_position(&mut self, delta: Vec2, cover: &[GroundCover]) {
        self.pos = cover::move_actor(cover, self.pos, delta);
    }

    pub fn point_at(&mut self, aim: Option<(u16, u16)>) {
        if let Some((x, y)) = aim {
            let target = vec2(f32::from(x), f32::from(y)).clamp(Vec2::ZERO, FIELD);
            let aim = target - self.pos;
            if aim.length_squared() > 4.0 {
                self.facing = aim.to_angle();
            }
        }
    }

    fn hurt(&mut self, damage: f32, cues: &mut Vec<AudioCue>) {
        if self.hurt_timer == 0.0 {
            self.health = (self.health - damage).max(0.0);
            self.hurt_timer = 0.60;
            cues.push(AudioCue::ShipHit);
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct GroundRobot {
    pub pos: Vec2,
    pub facing: f32,
    pub health: u32,
    pub ranged: bool,
    pub winding_up: bool,
    #[serde(skip)]
    shot_timer: f32,
}

impl GroundRobot {
    pub fn new(pos: Vec2, facing: f32, ranged: bool) -> Self {
        Self {
            pos,
            facing,
            health: ROBOT_HEALTH,
            ranged,
            winding_up: false,
            shot_timer: 1.25,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct GroundShot {
    pub pos: Vec2,
    pub velocity: Vec2,
    pub owner: Option<usize>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum GroundPickupKind {
    Health(f32),
    RapidFire,
    Scrap(u32),
    Gold(u32),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct GroundPickup {
    pub pos: Vec2,
    pub kind: GroundPickupKind,
}

#[derive(Serialize, Deserialize)]
pub struct GroundImpact {
    pub pos: Vec2,
    pub ttl: f32,
    pub destroyed: bool,
}

#[derive(Serialize, Deserialize)]
pub struct GroundBattle {
    pub pilots: [Option<GroundPilot>; MAX_PILOTS],
    pub robots: Vec<GroundRobot>,
    pub shots: Vec<GroundShot>,
    pub impacts: Vec<GroundImpact>,
    pub pickups: Vec<GroundPickup>,
    pub cover: Vec<GroundCover>,
    pub wave: u32,
    pub waves_cleared: u32,
    pub remaining: u32,
    pub elapsed: f32,
    pub next_gate: usize,
    pub spawn_in: f32,
    pub reward_time: f32,
    #[serde(skip)]
    left_to_spawn: u32,
    #[serde(skip)]
    initial_pilot_count: usize,
    #[serde(skip, default = "RandGenerator::new")]
    random: RandGenerator,
}

pub(super) struct GroundTick {
    pub outcome: BattleOutcome,
    pub damage: [u32; MAX_PILOTS],
    pub scrap: [u32; MAX_PILOTS],
    pub gold: [u32; MAX_PILOTS],
}

impl GroundBattle {
    pub fn new(slots: [bool; MAX_PILOTS]) -> Self {
        let random = RandGenerator::new();
        random.srand(RandomState::new().hash_one(()));
        let initial_pilot_count = slots.iter().filter(|&&present| present).count();
        let offsets = [
            vec2(-52.0, -48.0),
            vec2(52.0, -48.0),
            vec2(-52.0, 48.0),
            vec2(52.0, 48.0),
        ];
        let pilots = std::array::from_fn(|slot| {
            slots[slot].then(|| {
                let offset = if initial_pilot_count == 1 {
                    Vec2::ZERO
                } else {
                    offsets[slot]
                };
                GroundPilot::new(FIELD / 2.0 + offset)
            })
        });
        let mut battle = Self {
            pilots,
            robots: Vec::new(),
            shots: Vec::new(),
            impacts: Vec::new(),
            pickups: Vec::new(),
            cover: cover::generate_cover(&random),
            wave: 1,
            waves_cleared: 0,
            remaining: 0,
            elapsed: 0.0,
            next_gate: 0,
            spawn_in: 1.6,
            reward_time: 0.0,
            left_to_spawn: 0,
            initial_pilot_count,
            random,
        };
        battle.queue_wave();
        battle
    }

    fn queue_wave(&mut self) {
        self.left_to_spawn = 4 * (self.wave + self.initial_pilot_count.max(1) as u32);
        self.remaining = self.left_to_spawn;
    }

    pub fn has_survivors(&self) -> bool {
        self.pilots.iter().flatten().any(GroundPilot::is_alive)
    }

    pub fn warning_gate(&self) -> Option<usize> {
        (self.remaining > self.robots.len() as u32 && self.spawn_in <= 0.85)
            .then_some(self.next_gate)
    }

    pub fn intermission(&self) -> bool {
        self.waves_cleared > 0 && self.spawn_in > 0.85 && self.robots.is_empty()
    }

    pub(super) fn step(
        &mut self,
        inputs: [PilotInput; MAX_PILOTS],
        difficulty: Difficulty,
        dt: f32,
        cues: &mut Vec<AudioCue>,
    ) -> GroundTick {
        let mut tick = GroundTick {
            outcome: BattleOutcome::Playing,
            damage: [0; MAX_PILOTS],
            scrap: [0; MAX_PILOTS],
            gold: [0; MAX_PILOTS],
        };
        // Use small steps for hit tests on slow frames in solo play.
        let mut remaining_time = dt.clamp(0.0, 0.25);
        while remaining_time > f32::EPSILON {
            let step = remaining_time.min(MAX_STEP);
            remaining_time -= step;
            tick.outcome = self.tick(inputs, difficulty, step, &mut tick, cues);
            if !matches!(tick.outcome, BattleOutcome::Playing) {
                break;
            }
        }
        tick
    }

    fn tick(
        &mut self,
        inputs: [PilotInput; MAX_PILOTS],
        difficulty: Difficulty,
        dt: f32,
        tick: &mut GroundTick,
        cues: &mut Vec<AudioCue>,
    ) -> BattleOutcome {
        let collecting_reward = self.waves_cleared == WAVE_COUNT;
        self.elapsed += dt;
        self.impacts.retain_mut(|impact| {
            impact.ttl -= dt;
            impact.ttl > 0.0
        });
        self.update_pilots(inputs, dt, cues);
        if !collecting_reward {
            self.spawn_robots(dt, difficulty);
            self.update_shots(dt, difficulty, &mut tick.damage, cues);
            self.update_robots(dt, difficulty, cues);
        }

        if !self.has_survivors() {
            return BattleOutcome::Defeat;
        }
        self.collect_pickups(tick, cues);
        if collecting_reward {
            self.reward_time = (self.reward_time - dt).max(0.0);
            if self.reward_time == 0.0
                || !self
                    .pickups
                    .iter()
                    .any(|pickup| matches!(pickup.kind, GroundPickupKind::Gold(_)))
            {
                self.reward_time = 0.0;
                self.pickups.clear();
                return BattleOutcome::Success;
            }
            return BattleOutcome::Playing;
        }
        if self.remaining > 0 {
            return BattleOutcome::Playing;
        }

        self.waves_cleared = self.wave;
        if self.wave == WAVE_COUNT {
            self.scatter_gold();
            self.shots.clear();
            self.reward_time = REWARD_DURATION;
        } else {
            self.pickups.push(if self.wave == 1 {
                GroundPickup {
                    pos: HEALTH_STATION,
                    kind: GroundPickupKind::Health(35.0),
                }
            } else {
                GroundPickup {
                    pos: RAPID_FIRE_STATION,
                    kind: GroundPickupKind::RapidFire,
                }
            });
            self.wave += 1;
            self.spawn_in = WAVE_BREAK;
            self.queue_wave();
        }
        BattleOutcome::Playing
    }

    fn scatter_gold(&mut self) {
        let center = FIELD / 2.0;
        let phase = self.random.gen_range(0.0, TAU);
        for pile in 0..GOLD_PILES {
            let angle =
                phase + TAU * pile as f32 / GOLD_PILES as f32 + self.random.gen_range(-0.15, 0.15);
            let offset = Vec2::from_angle(angle) * self.random.gen_range(160.0, 320.0);
            self.pickups.push(GroundPickup {
                pos: cover::move_actor(&self.cover, center, offset),
                kind: GroundPickupKind::Gold(GOLD_PER_PILE),
            });
        }
    }

    fn collect_pickups(&mut self, tick: &mut GroundTick, cues: &mut Vec<AudioCue>) {
        self.pickups.retain(|pickup| {
            let Some((slot, pilot, _)) = self
                .pilots
                .iter_mut()
                .enumerate()
                .filter_map(|(slot, pilot)| {
                    let pilot = pilot.as_mut()?;
                    let offset = pickup.pos - pilot.pos;
                    let distance = offset.length_squared();
                    (pilot.is_alive()
                        && (!matches!(pickup.kind, GroundPickupKind::Health(_))
                            || pilot.health < MAX_HEALTH)
                        && distance <= PICKUP_RADIUS.powi(2)
                        && cover::first_hit(&self.cover, pilot.pos, offset, 0.0).is_none())
                    .then_some((slot, pilot, distance))
                })
                .min_by(|(_, _, first), (_, _, second)| first.total_cmp(second))
            else {
                return true;
            };
            let cue = match pickup.kind {
                GroundPickupKind::Health(amount) => {
                    pilot.health = (pilot.health + amount).min(MAX_HEALTH);
                    AudioCue::PickupHealth
                }
                GroundPickupKind::RapidFire => {
                    pilot.rapid_fire = RAPID_FIRE_DURATION;
                    AudioCue::ShieldOn
                }
                GroundPickupKind::Scrap(amount) => {
                    tick.scrap[slot] += amount;
                    AudioCue::PickupScrap
                }
                GroundPickupKind::Gold(amount) => {
                    tick.gold[slot] += amount;
                    AudioCue::PickupScrap
                }
            };
            cues.push(cue);
            false
        });
    }

    fn update_pilots(
        &mut self,
        inputs: [PilotInput; MAX_PILOTS],
        dt: f32,
        cues: &mut Vec<AudioCue>,
    ) {
        for (slot, (pilot, input)) in self.pilots.iter_mut().zip(inputs).enumerate() {
            let Some(pilot) = pilot.as_mut().filter(|pilot| pilot.is_alive()) else {
                continue;
            };
            pilot.advance_movement(input.ground, dt, &self.cover);
            pilot.shot_timer = (pilot.shot_timer - dt).max(0.0);
            pilot.rapid_fire = (pilot.rapid_fire - dt).max(0.0);
            pilot.hurt_timer = (pilot.hurt_timer - dt).max(0.0);
            if input.fire && pilot.shot_timer == 0.0 && self.waves_cleared < WAVE_COUNT {
                let direction = Vec2::from_angle(pilot.facing);
                pilot.shot_timer = if pilot.rapid_fire > 0.0 { 0.10 } else { 0.21 };
                self.shots.push(GroundShot {
                    pos: pilot.pos + direction * ACTOR_RADIUS,
                    velocity: direction * SHOT_SPEED,
                    owner: Some(slot),
                });
                cues.push(AudioCue::PlayerShot);
            }
        }
    }

    fn spawn_robots(&mut self, dt: f32, difficulty: Difficulty) {
        if self.left_to_spawn == 0 {
            return;
        }
        self.spawn_in -= dt;
        if self.spawn_in > 0.0 {
            return;
        }
        let pos = GATES[self.next_gate];
        self.robots.push(GroundRobot::new(
            pos,
            (FIELD / 2.0 - pos).to_angle(),
            self.wave > 1 && self.left_to_spawn.is_multiple_of(5),
        ));
        self.next_gate = (self.next_gate + 1) % GATES.len();
        self.left_to_spawn -= 1;
        self.spawn_in += SPAWN_INTERVAL / difficulty.spawn_rate_mult();
    }

    fn update_shots(
        &mut self,
        dt: f32,
        difficulty: Difficulty,
        damage: &mut [u32; MAX_PILOTS],
        cues: &mut Vec<AudioCue>,
    ) {
        self.shots.retain_mut(|shot| {
            let travel = shot.velocity * dt;
            let hit = if shot.owner.is_some() {
                actor_hit(
                    shot.pos,
                    travel,
                    self.robots
                        .iter()
                        .enumerate()
                        .map(|(index, robot)| (index, robot.pos)),
                )
            } else {
                actor_hit(
                    shot.pos,
                    travel,
                    self.pilots.iter().enumerate().filter_map(|(slot, pilot)| {
                        pilot
                            .filter(GroundPilot::is_alive)
                            .map(|pilot| (slot, pilot.pos))
                    }),
                )
            };
            if let Some(time) = cover::first_hit(&self.cover, shot.pos, travel, 0.0)
                .filter(|&time| hit.is_none_or(|(_, actor_time)| time <= actor_time))
            {
                self.impacts.push(GroundImpact {
                    pos: shot.pos + travel * time,
                    ttl: 0.12,
                    destroyed: false,
                });
                return false;
            }
            if let Some((index, time)) = hit {
                let mut impact = GroundImpact {
                    pos: shot.pos + travel * time,
                    ttl: 0.12,
                    destroyed: false,
                };
                if let Some(owner) = shot.owner {
                    let robot = &mut self.robots[index];
                    let dealt = CARBINE_DAMAGE.min(robot.health);
                    robot.health -= dealt;
                    damage[owner] += dealt;
                    if robot.health == 0 {
                        impact = GroundImpact {
                            pos: robot.pos,
                            ttl: 0.34,
                            destroyed: true,
                        };
                        self.robots.swap_remove(index);
                        self.remaining -= 1;
                        self.pickups.extend(robot_drop(impact.pos, &self.random));
                        cues.push(AudioCue::ExplosionSmall);
                    }
                } else if let Some(pilot) = &mut self.pilots[index] {
                    pilot.hurt(ROBOT_SHOT_DAMAGE * difficulty.damage_mult(), cues);
                }
                self.impacts.push(impact);
                return false;
            }
            shot.pos += travel;
            Rect::new(0.0, 0.0, FIELD.x, FIELD.y).contains(shot.pos)
        });
    }

    fn update_robots(&mut self, dt: f32, difficulty: Difficulty, cues: &mut Vec<AudioCue>) {
        let pilot_positions = self
            .pilots
            .map(|pilot| pilot.filter(GroundPilot::is_alive).map(|pilot| pilot.pos));
        let mut routes = None;
        for index in 0..self.robots.len() {
            let pos = self.robots[index].pos;
            let Some(target) = self
                .pilots
                .iter_mut()
                .flatten()
                .filter(|pilot| pilot.is_alive())
                .min_by(|first, second| {
                    first
                        .pos
                        .distance_squared(pos)
                        .total_cmp(&second.pos.distance_squared(pos))
                })
            else {
                break;
            };
            let delta = target.pos - pos;
            let to_target = delta.normalize_or_zero();
            let direct = cover::first_hit(&self.cover, pos, delta, ACTOR_RADIUS).is_none();
            let next = if direct {
                delta
            } else {
                routes
                    .get_or_insert_with(|| {
                        cover::Routes::new(&self.cover, pilot_positions.into_iter().flatten())
                    })
                    .next_offset(&self.cover, pos)
            };
            let direction = next.normalize_or_zero();
            let separation = self
                .robots
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, robot)| pos - robot.pos)
                .filter(|delta| delta.length_squared() < (ACTOR_RADIUS * 2.0).powi(2))
                .map(|delta| delta.normalize_or_zero() * 0.20)
                .sum::<Vec2>()
                .clamp_length_max(0.25);
            let robot = &mut self.robots[index];
            robot.winding_up = false;
            if robot.ranged && delta.length_squared() <= ROBOT_SHOT_RANGE.powi(2) {
                robot.shot_timer -= dt;
                robot.winding_up = robot.shot_timer <= ROBOT_WINDUP;
                if robot.shot_timer <= 0.0 && to_target != Vec2::ZERO {
                    self.shots.push(GroundShot {
                        pos: pos + to_target * ACTOR_RADIUS,
                        velocity: to_target * ROBOT_SHOT_SPEED,
                        owner: None,
                    });
                    robot.shot_timer = 2.6;
                    cues.push(AudioCue::EnemyShot);
                }
            }
            let facing = if robot.winding_up {
                to_target
            } else {
                direction
            };
            if facing != Vec2::ZERO {
                robot.facing = facing.to_angle();
            }
            let stride = (direction + separation).clamp_length_max(1.0);
            let speed = if robot.winding_up {
                ROBOT_SPEED * 0.35
            } else {
                ROBOT_SPEED
            };
            let travel = (stride * speed * dt).clamp_length_max(next.length());
            robot.pos = cover::move_actor(&self.cover, pos, travel);
            if target.pos.distance_squared(robot.pos) <= CONTACT_RADIUS.powi(2) {
                target.hurt(CONTACT_DAMAGE * difficulty.damage_mult(), cues);
            }
        }
    }
}

fn robot_drop(pos: Vec2, random: &RandGenerator) -> Option<GroundPickup> {
    let kind = match random.gen_range(0, 12) {
        0 => GroundPickupKind::Scrap(5),
        1 => GroundPickupKind::Health(15.0),
        2 => GroundPickupKind::RapidFire,
        _ => return None,
    };
    Some(GroundPickup { pos, kind })
}

fn actor_hit(
    start: Vec2,
    travel: Vec2,
    actors: impl Iterator<Item = (usize, Vec2)>,
) -> Option<(usize, f32)> {
    actors
        .filter_map(|(index, pos)| {
            circle_contact_time(start - pos, travel, ACTOR_RADIUS).map(|time| (index, time))
        })
        .min_by(|(_, first), (_, second)| first.total_cmp(second))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_normalizes_diagonals_and_clamps_at_the_perimeter() {
        let mut pilot = GroundPilot::new(FIELD / 2.0);
        pilot.advance_movement(
            GroundInput {
                movement: [i8::MIN, i8::MAX],
                aim: Some((1920, 540)),
            },
            0.1,
            &[],
        );
        assert!((pilot.pos.distance(FIELD / 2.0) - WALK_SPEED * 0.1).abs() < 0.01);
        assert!(pilot.facing.abs() < 0.03);
        assert!(pilot.walk_phase > 0.0);
        pilot.advance_movement(
            GroundInput {
                movement: [-1, 1],
                aim: None,
            },
            30.0,
            &[],
        );
        assert_eq!(pilot.pos, vec2(ARENA_INSET.x, FIELD.y - ARENA_INSET.y));
    }

    #[test]
    fn cover_blocks_both_teams_and_lets_a_pilot_slide_along_it() {
        let wall = GroundCover {
            center: vec2(600.0, 500.0),
            kind: CoverKind::Crate,
        };
        let mut battle = GroundBattle::new([true, false, false, false]);
        battle.cover = vec![wall];
        let pilot = battle.pilots[0].as_mut().unwrap();
        pilot.pos = vec2(480.0, 500.0);
        pilot.correct_position(vec2(140.0, 16.0), &battle.cover);
        assert!(pilot.pos.x < wall.bounds().x - ACTOR_RADIUS);
        assert!((pilot.pos.x - (wall.bounds().x - ACTOR_RADIUS)).abs() < 0.1);
        assert_eq!(pilot.pos.y, 516.0);
        pilot.pos = vec2(480.0, 500.0);
        let robot_pos = vec2(720.0, 500.0);
        battle.robots.push(GroundRobot::new(robot_pos, 0.0, true));
        battle.shots = vec![
            GroundShot {
                pos: pilot.pos,
                velocity: vec2(980.0, 0.0),
                owner: Some(0),
            },
            GroundShot {
                pos: robot_pos,
                velocity: vec2(-380.0, 0.0),
                owner: None,
            },
        ];
        let mut damage = [0; MAX_PILOTS];
        let mut cues = Vec::new();
        battle.update_shots(1.0, Difficulty::Supernova, &mut damage, &mut cues);
        assert!(battle.shots.is_empty());
        assert_eq!(battle.impacts.len(), 2);
        assert_eq!(battle.robots[0].health, ROBOT_HEALTH);
        assert_eq!(battle.pilots[0].unwrap().health, MAX_HEALTH);
        assert_eq!(damage, [0; MAX_PILOTS]);

        battle.cover.clear();
        battle.robots[0].shot_timer = 0.2;
        battle.update_robots(0.1, Difficulty::Supernova, &mut cues);
        assert!(battle.robots[0].winding_up);
        battle.update_robots(0.11, Difficulty::Supernova, &mut cues);
        assert_eq!(battle.shots.len(), 1);
        assert!(battle.shots[0].owner.is_none());
        battle.update_shots(1.0, Difficulty::Supernova, &mut damage, &mut cues);
        assert_eq!(
            battle.pilots[0].unwrap().health,
            MAX_HEALTH - ROBOT_SHOT_DAMAGE
        );
    }

    #[test]
    fn robot_reaches_a_pilot_by_walking_around_cover() {
        let wall = GroundCover {
            center: vec2(600.0, 500.0),
            kind: CoverKind::Compressor,
        };
        let mut battle = GroundBattle::new([true, false, false, false]);
        battle.cover = vec![wall];
        battle.pilots[0].as_mut().unwrap().pos = vec2(770.0, 500.0);
        battle
            .robots
            .push(GroundRobot::new(vec2(430.0, 500.0), 0.0, false));
        let mut cues = Vec::new();
        for _ in 0..240 {
            battle.update_robots(MAX_STEP, Difficulty::Supernova, &mut cues);
            let pos = battle.robots[0].pos;
            assert!(cover::first_hit(&battle.cover, pos, Vec2::ZERO, ACTOR_RADIUS).is_none());
            if battle.pilots[0].unwrap().health < MAX_HEALTH {
                return;
            }
        }
        panic!(
            "Robot stayed behind the compressor at {:?}",
            battle.robots[0].pos
        );
    }

    #[test]
    fn four_pilot_wave_budget_is_fixed_at_deployment() {
        let mut battle = GroundBattle::new([true; MAX_PILOTS]);
        let mut cues = Vec::new();
        assert_eq!(battle.remaining, 20);
        battle.pilots[2] = None;
        for expected in [24, 28] {
            battle.left_to_spawn = 0;
            battle.remaining = 0;
            battle.step(
                [PilotInput::default(); MAX_PILOTS],
                Difficulty::Nebula,
                MAX_STEP,
                &mut cues,
            );
            assert_eq!(battle.remaining, expected);
            assert!(battle.intermission());
        }
        assert_eq!(battle.waves_cleared, 2);
        battle.pilots[0].as_mut().unwrap().health = 0.0;
        battle.pilots[3].as_mut().unwrap().health = 0.0;
        battle.left_to_spawn = 0;
        battle.remaining = 0;
        let tick = battle.step(
            [PilotInput::default(); MAX_PILOTS],
            Difficulty::Nebula,
            MAX_STEP,
            &mut cues,
        );
        assert!(matches!(tick.outcome, BattleOutcome::Playing));
        assert_eq!(battle.waves_cleared, WAVE_COUNT);
        assert_eq!(battle.reward_time, REWARD_DURATION);
        let gold: Vec<_> = battle
            .pickups
            .iter()
            .filter(|pickup| matches!(pickup.kind, GroundPickupKind::Gold(GOLD_PER_PILE)))
            .collect();
        assert_eq!(gold.len(), GOLD_PILES);
        assert!(gold.iter().all(|pickup| {
            pickup.pos.clamp(ARENA_INSET, FIELD - ARENA_INSET) == pickup.pos
                && cover::first_hit(&battle.cover, pickup.pos, Vec2::ZERO, ACTOR_RADIUS).is_none()
        }));

        battle.reward_time = MAX_STEP;
        let tick = battle.step(
            [PilotInput::default(); MAX_PILOTS],
            Difficulty::Nebula,
            MAX_STEP,
            &mut cues,
        );
        assert!(matches!(tick.outcome, BattleOutcome::Success));
        assert_eq!(tick.gold, [0; MAX_PILOTS]);
        assert!(battle.pickups.is_empty());
    }

    #[test]
    fn a_robot_drop_goes_to_the_pilot_who_collects_it() {
        let mut battle = GroundBattle::new([true; MAX_PILOTS]);
        battle.cover.clear();
        battle.random.srand(4); // The first roll produces scrap.
        let robot_pos = FIELD / 2.0 + vec2(120.0, 0.0);
        let mut robot = GroundRobot::new(robot_pos, 0.0, false);
        robot.health = CARBINE_DAMAGE;
        battle.robots.push(robot);
        battle.shots.push(GroundShot {
            pos: robot_pos - vec2(ACTOR_RADIUS + 5.0, 0.0),
            velocity: vec2(SHOT_SPEED, 0.0),
            owner: Some(0),
        });

        let idle = [PilotInput::default(); MAX_PILOTS];
        let mut cues = Vec::new();
        let kill = battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(kill.damage, [CARBINE_DAMAGE, 0, 0, 0]);
        assert_eq!(kill.scrap, [0; MAX_PILOTS]);
        assert_eq!(battle.pickups.len(), 1);
        assert_eq!(battle.pickups[0].pos, robot_pos);
        assert!(matches!(battle.pickups[0].kind, GroundPickupKind::Scrap(5)));

        let collector = battle.pilots[1].as_mut().unwrap();
        collector.pos = robot_pos - vec2(39.0, 0.0);
        let mut inputs = idle;
        inputs[1].ground.movement = [1, 0];
        let collected = battle.step(inputs, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(collected.scrap, [0, 5, 0, 0]);
        assert!(battle.pickups.is_empty());
        let next = battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(next.scrap, [0; MAX_PILOTS]);
    }

    #[test]
    fn ground_pickups_and_contact_apply_only_to_eligible_pilots() {
        let mut battle = GroundBattle::new([true, true, false, false]);
        let mut cues = Vec::new();
        let health = GroundPickup {
            pos: HEALTH_STATION,
            kind: GroundPickupKind::Health(35.0),
        };
        let rapid = GroundPickup {
            pos: RAPID_FIRE_STATION,
            kind: GroundPickupKind::RapidFire,
        };
        battle.pilots[0].as_mut().unwrap().pos = health.pos;
        let injured = battle.pilots[1].as_mut().unwrap();
        injured.pos = health.pos + vec2(9.0, 0.0);
        injured.health = 57.0;
        battle.pickups.push(health);
        let idle = [PilotInput::default(); MAX_PILOTS];
        battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(battle.pilots[0].unwrap().health, MAX_HEALTH);
        assert_eq!(battle.pilots[1].unwrap().health, 92.0);
        assert!(battle.pickups.is_empty());

        battle.pilots[1].as_mut().unwrap().pos = rapid.pos;
        battle.pickups.push(rapid);
        battle.robots.push(GroundRobot::new(rapid.pos, 0.0, false));
        battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(battle.pilots[1].unwrap().rapid_fire, RAPID_FIRE_DURATION);
        assert_eq!(battle.pilots[0].unwrap().rapid_fire, 0.0);
        assert_eq!(battle.pilots[1].unwrap().health, 74.0);
        battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert_eq!(battle.pilots[1].unwrap().health, 74.0);

        battle.pilots[0].as_mut().unwrap().health = 0.0;
        battle.pilots[1].as_mut().unwrap().health = 0.0;
        let tick = battle.step(idle, Difficulty::Supernova, MAX_STEP, &mut cues);
        assert!(matches!(tick.outcome, BattleOutcome::Defeat));
    }
}

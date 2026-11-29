pub mod constants;
pub mod ground;
mod npc;
mod physics;
mod player;

use crate::audio::AudioCue;
use crate::components::*;
use crate::systems::get_mission;
use constants::*;
use macroquad::prelude::*;

use serde::{Deserialize, Serialize};

pub(crate) use player::advance_ship_movement;
use player::create_ship;
pub use player::{FlightControls, PilotInput};

pub const MAX_PILOTS: usize = 4;
const SPAWN_OFFSETS: [Vec2; MAX_PILOTS] = [
    vec2(-60.0, 0.0),
    vec2(60.0, 0.0),
    vec2(0.0, -60.0),
    vec2(0.0, 60.0),
];

pub const UPGRADABLE_IDS: [UpgradeId; 6] = [
    UpgradeId::ReinforcedHull,
    UpgradeId::WeaponTuning,
    UpgradeId::DualCannons,
    UpgradeId::EngineOverdrive,
    UpgradeId::MagnetArray,
    UpgradeId::ShieldCapacitor,
];

pub struct UpgradeDefinition {
    pub name_key: &'static str,
    pub desc_key: &'static str,
    pub max_level: u8,
}

pub enum BuyUpgradeResult {
    Bought,
    Maxed,
    NotEnoughResources,
}

pub fn upgrade_definition(id: UpgradeId) -> UpgradeDefinition {
    match id {
        UpgradeId::ReinforcedHull => UpgradeDefinition {
            name_key: "upgrade_hull_name",
            desc_key: "upgrade_hull_desc",
            max_level: 3,
        },
        UpgradeId::WeaponTuning => UpgradeDefinition {
            name_key: "upgrade_weapon_name",
            desc_key: "upgrade_weapon_desc",
            max_level: 3,
        },
        UpgradeId::DualCannons => UpgradeDefinition {
            name_key: "upgrade_cannon_name",
            desc_key: "upgrade_cannon_desc",
            max_level: 1,
        },
        UpgradeId::EngineOverdrive => UpgradeDefinition {
            name_key: "upgrade_engine_name",
            desc_key: "upgrade_engine_desc",
            max_level: 3,
        },
        UpgradeId::MagnetArray => UpgradeDefinition {
            name_key: "upgrade_magnet_name",
            desc_key: "upgrade_magnet_desc",
            max_level: 2,
        },
        UpgradeId::ShieldCapacitor => UpgradeDefinition {
            name_key: "upgrade_shield_name",
            desc_key: "upgrade_shield_desc",
            max_level: 1,
        },
    }
}

pub fn upgrade_cost(id: UpgradeId, next_level: u8) -> UpgradeCost {
    match id {
        UpgradeId::ReinforcedHull => UpgradeCost {
            scrap: 0,
            rare_metal: 12 + 15 * (next_level as u32 - 1),
        },
        UpgradeId::WeaponTuning => UpgradeCost {
            scrap: 0,
            rare_metal: 18 + 15 * (next_level as u32 - 1),
        },
        UpgradeId::DualCannons => UpgradeCost {
            scrap: 0,
            rare_metal: 30,
        },
        UpgradeId::EngineOverdrive => UpgradeCost {
            scrap: 0,
            rare_metal: 15 + 12 * (next_level as u32 - 1),
        },
        UpgradeId::MagnetArray => UpgradeCost {
            scrap: 0,
            rare_metal: 12 + 12 * (next_level as u32 - 1),
        },
        UpgradeId::ShieldCapacitor => UpgradeCost {
            scrap: 0,
            rare_metal: 36,
        },
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct MissionProgress {
    pub enemies_defeated: u32,
    pub asteroids_destroyed: u32,
    pub scrap_collected: u32,
    pub elapsed_seconds: f64,
    pub bosses_defeated: u32,
    pub waves_cleared: u32,
    interceptors_defeated: u32,
    heavy_ships_defeated: u32,
}

impl MissionProgress {
    pub fn record_enemy_defeat(&mut self, enemy_type: EnemyType) {
        self.enemies_defeated += 1;
        match enemy_type {
            EnemyType::Interceptor => self.interceptors_defeated += 1,
            EnemyType::Heavy => self.heavy_ships_defeated += 1,
            EnemyType::Regular | EnemyType::Kamikaze | EnemyType::Guardian => {}
        }
    }

    pub fn amount(&self, objective: MissionObjective) -> u32 {
        match objective {
            MissionObjective::DefeatEnemies(_) => self.enemies_defeated,
            MissionObjective::DestroyAsteroids(_) => self.asteroids_destroyed,
            MissionObjective::DefeatInterceptors(_) => self.interceptors_defeated,
            MissionObjective::DefeatHeavyShips(_) => self.heavy_ships_defeated,
            MissionObjective::CollectScrap(_) => self.scrap_collected,
            MissionObjective::Survive(_) => self.elapsed_seconds as u32,
            MissionObjective::DefeatBosses(_) => self.bosses_defeated,
            MissionObjective::DefeatGroundWaves(_) => self.waves_cleared,
        }
    }

    pub fn meets(&self, objective: MissionObjective) -> bool {
        self.amount(objective) >= objective.target()
    }

    fn completes(&self, mission: &Mission) -> bool {
        mission
            .objectives
            .iter()
            .all(|&objective| self.meets(objective))
    }
}

// LAN guests use this state for display. Simulation-only fields can be skipped
// here and on its entity types.
#[derive(Serialize, Deserialize)]
pub struct Game {
    pub pilots: [Option<Pilot>; MAX_PILOTS],
    pub bounds: Vec2,
    pub bullets: Vec<Bullet>,
    pub asteroids: Vec<Asteroid>,
    pub enemy_ships: Vec<EnemyShip>,
    pub loot_items: Vec<LootItem>,
    pub explosions: Vec<Explosion>,
    pub score: u32,
    pub current_mission: Mission,
    pub mission_progress: MissionProgress,
    #[serde(skip)]
    enemy_spawn_timer: f32,
    #[serde(skip)]
    enemy_spawn_count: u32,
    #[serde(skip)]
    enemy_hint_delay: f64,
    pub difficulty: Difficulty,
    pub pending_enemy_hint: Option<(bool, f32, f64)>,
    pub bosses: Vec<Boss>,
    pub ground: Option<ground::GroundBattle>,
    #[serde(skip)]
    pub audio_cues: Vec<AudioCue>,
}

pub enum BattleOutcome {
    Playing,
    Defeat,
    Success,
}

impl Game {
    pub fn new(bounds: Vec2) -> Self {
        Self {
            pilots: std::array::from_fn(|slot| {
                (slot == 0).then(|| Pilot::new(ShipKind::Alpha, bounds / 2.0))
            }),
            bounds,
            bullets: Vec::new(),
            asteroids: Vec::new(),
            enemy_ships: Vec::new(),
            loot_items: Vec::new(),
            explosions: Vec::new(),
            score: 0,
            current_mission: get_mission(1),
            mission_progress: MissionProgress::default(),
            enemy_spawn_timer: 0.0,
            enemy_spawn_count: 0,
            enemy_hint_delay: ENEMY_HINT_DELAY,
            difficulty: Difficulty::Supernova,
            pending_enemy_hint: None,
            bosses: Vec::new(),
            ground: None,
            audio_cues: Vec::new(),
        }
    }

    pub fn drain_audio_cues(&mut self) -> Vec<AudioCue> {
        std::mem::take(&mut self.audio_cues)
    }

    pub fn reset(&mut self, ship_kind: ShipKind, bounds: Vec2) {
        let difficulty = self.difficulty;
        *self = Self::new(bounds);
        self.difficulty = difficulty;
        self.set_pilot(0, ship_kind);
    }

    pub fn set_pilot(&mut self, slot: usize, kind: ShipKind) {
        self.pilots[slot] = Some(Pilot::new(kind, self.bounds / 2.0));
    }

    pub fn solo_pilot(&self) -> &Pilot {
        self.pilots[0].as_ref().expect("solo pilot exists")
    }

    pub fn solo_pilot_mut(&mut self) -> &mut Pilot {
        self.pilots[0].as_mut().expect("solo pilot exists")
    }

    pub fn start_mission(&mut self) {
        self.bullets.clear();
        self.enemy_ships.clear();
        self.loot_items.clear();
        self.bosses.clear();
        self.mission_progress = MissionProgress::default();
        if self.current_mission.kind == MissionKind::Ground {
            self.asteroids.clear();
            self.explosions.clear();
            self.pending_enemy_hint = None;
            for pilot in self.pilots.iter_mut().flatten() {
                pilot.mission_points = 0.0;
            }
            self.ground = Some(ground::GroundBattle::new(
                self.pilots.each_ref().map(Option::is_some),
            ));
            return;
        }
        self.ground = None;
        let cooperative = self.pilot_count() > 1;
        let boss_count = self.current_mission.dreadnought_count();
        for index in 0..boss_count {
            let x = self.bounds.x * (index as f32 + 0.5) / boss_count as f32;
            let mut boss = Boss::new(
                vec2(x, BOSS_SIZE / 2.0),
                npc::boss_summon_delay(BossPhase::Opening, self.difficulty),
            );
            if boss_count == 2 {
                boss.patrol_in_left_half = Some(index == 0);
                if index == 1 {
                    const SECOND_BOSS_DELAY: f32 = 1.5;
                    boss.shoot_timer += SECOND_BOSS_DELAY;
                    boss.summon_timer += SECOND_BOSS_DELAY;
                }
            }
            if cooperative {
                boss.max_health *= 1.5;
                boss.health = boss.max_health;
            }
            self.bosses.push(boss);
        }
        self.enemy_spawn_timer = self.current_mission.enemy_spawn_interval;
        self.enemy_spawn_count = 0;
        self.enemy_hint_delay = if cooperative {
            ENEMY_HINT_DELAY / f64::from(COOP_ENEMY_SPAWN_RATE)
        } else {
            ENEMY_HINT_DELAY
        };
        self.pending_enemy_hint = None;

        for (pilot, offset) in self.pilots.iter_mut().zip(SPAWN_OFFSETS) {
            if let Some(pilot) = pilot {
                let offset = if cooperative { offset } else { Vec2::ZERO };
                pilot.start_mission(self.bounds / 2.0 + offset);
            }
        }

        let pilot_positions: Vec<Vec2> = self
            .pilots
            .iter()
            .flatten()
            .filter(|pilot| pilot.is_alive())
            .map(|pilot| pilot.ship.pos)
            .collect();
        self.asteroids = (0..self.current_mission.asteroid_count)
            .map(|_| {
                let mut asteroid = Asteroid::new_large(self.bounds);
                for _ in 0..32 {
                    if pilot_positions
                        .iter()
                        .all(|&pos| (asteroid.pos - pos).length() >= asteroid.radius + 80.0)
                    {
                        break;
                    }
                    asteroid = Asteroid::new_large(self.bounds);
                }
                asteroid
            })
            .collect();
    }

    pub fn next_mission(&mut self) {
        self.ground = None;
        self.current_mission = get_mission(self.current_mission.level_id + 1);
    }

    pub fn prepare_lan_mission(&mut self) {
        self.current_mission = lan_mission(
            get_mission(self.current_mission.level_id),
            self.pilot_count() > 1,
        );
    }

    pub fn step(
        &mut self,
        inputs: [PilotInput; MAX_PILOTS],
        bounds: Vec2,
        dt: f32,
        now: f64,
    ) -> BattleOutcome {
        if let Some(ground) = &mut self.ground {
            let tick = ground.step(inputs, self.difficulty, dt, &mut self.audio_cues);
            self.mission_progress.waves_cleared = ground.waves_cleared;
            self.mission_progress.elapsed_seconds = f64::from(ground.elapsed);
            self.score = self
                .score
                .saturating_add(tick.damage.iter().sum::<u32>() * SCORE_PER_ENEMY_HP);
            for (slot, pilot) in self.pilots.iter_mut().enumerate() {
                if let Some(pilot) = pilot {
                    pilot.mission_points += tick.damage[slot] as f32;
                    pilot.ship.scrap += tick.scrap[slot];
                    pilot.ship.rare_metal += tick.gold[slot];
                }
            }
            return tick.outcome;
        }

        self.bounds = bounds;
        physics::update_timers(self, dt);
        player::update_pilots(self, inputs, dt);
        npc::update_enemies(self, dt, now);
        npc::update_bosses(self, dt);
        physics::update_loot(self, dt);
        if self.has_survivors() {
            physics::update_physics(self, dt);
            physics::update_collisions(self, dt);
        }
        if !self.has_survivors() {
            return BattleOutcome::Defeat;
        }
        npc::update_boss_encounters(self, dt);

        if self.mission_progress.completes(&self.current_mission) {
            BattleOutcome::Success
        } else {
            BattleOutcome::Playing
        }
    }

    pub fn has_survivors(&self) -> bool {
        self.ground.as_ref().map_or_else(
            || self.pilots.iter().flatten().any(Pilot::is_alive),
            ground::GroundBattle::has_survivors,
        )
    }

    pub fn pilot_is_alive(&self, slot: usize) -> bool {
        self.ground.as_ref().map_or_else(
            || self.pilots[slot].as_ref().is_some_and(Pilot::is_alive),
            |battle| {
                battle.pilots[slot]
                    .as_ref()
                    .is_some_and(ground::GroundPilot::is_alive)
            },
        )
    }

    pub fn remove_pilot(&mut self, slot: usize) {
        self.pilots[slot] = None;
        if let Some(ground) = &mut self.ground {
            ground.pilots[slot] = None;
        }
    }

    pub fn pilot_count(&self) -> usize {
        self.pilots.iter().flatten().count()
    }

    pub fn cycle_difficulty(&mut self) {
        self.difficulty = match self.difficulty {
            Difficulty::Nebula => Difficulty::Supernova,
            Difficulty::Supernova => Difficulty::BlackHole,
            Difficulty::BlackHole => Difficulty::Nebula,
        };
    }
}

fn nearest_pilot(
    pilots: &[Option<Pilot>; MAX_PILOTS],
    pos: Vec2,
    eligible: impl Fn(&Pilot) -> bool,
) -> Option<usize> {
    pilots
        .iter()
        .enumerate()
        .filter_map(|(slot, pilot)| {
            let pilot = pilot
                .as_ref()
                .filter(|pilot| pilot.is_alive() && eligible(pilot))?;
            Some((slot, pilot.ship.pos.distance_squared(pos)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)))
        .map(|(slot, _)| slot)
}

fn lan_mission(mut mission: Mission, cooperative: bool) -> Mission {
    use MissionObjective::*;
    if cooperative {
        let scale = |n: u32| n.saturating_add(n.div_ceil(2));
        for objective in &mut mission.objectives {
            *objective = match *objective {
                DefeatEnemies(n) => DefeatEnemies(scale(n)),
                DestroyAsteroids(n) => DestroyAsteroids(scale(n)),
                DefeatInterceptors(n) => DefeatInterceptors(scale(n)),
                DefeatHeavyShips(n) => DefeatHeavyShips(scale(n)),
                CollectScrap(n) => CollectScrap(scale(n)),
                Survive(_) | DefeatBosses(_) | DefeatGroundWaves(_) => *objective,
            };
        }
        mission.asteroid_count = mission
            .asteroid_count
            .saturating_add(mission.asteroid_count.div_ceil(2));
        mission.enemy_spawn_interval /= COOP_ENEMY_SPAWN_RATE;
    }
    mission
}

#[derive(Default)]
pub struct UpgradeSelection(pub usize);

impl UpgradeSelection {
    pub const SELL_SCRAP_INDEX: usize = UPGRADABLE_IDS.len();
    pub const CONTINUE_INDEX: usize = UPGRADABLE_IDS.len() + 1;

    pub fn selected(&self) -> Option<UpgradeId> {
        UPGRADABLE_IDS.get(self.0).copied()
    }

    pub fn next(&mut self) {
        self.0 = (self.0 + 1) % (UPGRADABLE_IDS.len() + 2);
    }

    pub fn prev(&mut self) {
        self.0 = (self.0 + UPGRADABLE_IDS.len() + 1) % (UPGRADABLE_IDS.len() + 2);
    }
}

#[derive(Serialize, Deserialize)]
pub struct Pilot {
    pub ship: Ship,
    pub upgrade_levels: UpgradeLevels,
    #[serde(skip)]
    mission_points: f32,
}

impl Pilot {
    fn new(kind: ShipKind, pos: Vec2) -> Self {
        Self {
            ship: create_ship(kind, pos),
            upgrade_levels: UpgradeLevels::default(),
            mission_points: 0.0,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.ship.health > 0.0
    }

    pub fn mission_points(&self) -> u32 {
        self.mission_points.round() as u32
    }

    fn start_mission(&mut self, pos: Vec2) {
        self.mission_points = 0.0;
        self.ship.pos = pos;
        self.ship.vel = Vec2::ZERO;
        self.ship.rotation = 0.0;
        self.ship.engine.current_thrust = 0.0;
        self.apply_permanent_upgrades();
        self.ship.health = self.ship.max_health;
        if self.upgrade_levels.get(UpgradeId::ShieldCapacitor) > 0 && !self.ship.has_shield() {
            self.ship.activate_shield(
                ShieldKind::Standard,
                SHIELD_CAPACITOR_HP,
                SHIELD_CAPACITOR_DURATION,
            );
        }
    }

    pub fn upgrade_level(&self, id: UpgradeId) -> u8 {
        self.upgrade_levels.get(id)
    }

    pub fn can_buy_upgrade(&self, id: UpgradeId) -> bool {
        let level = self.upgrade_level(id);
        let def = upgrade_definition(id);
        if level >= def.max_level {
            return false;
        }

        let cost = upgrade_cost(id, level + 1);
        self.ship.scrap >= cost.scrap && self.ship.rare_metal >= cost.rare_metal
    }

    pub fn buy_upgrade(&mut self, id: UpgradeId) -> BuyUpgradeResult {
        let current_level = self.upgrade_level(id);
        let def = upgrade_definition(id);
        if current_level >= def.max_level {
            return BuyUpgradeResult::Maxed;
        }

        let cost = upgrade_cost(id, current_level + 1);
        if self.ship.scrap < cost.scrap || self.ship.rare_metal < cost.rare_metal {
            return BuyUpgradeResult::NotEnoughResources;
        }

        self.ship.scrap -= cost.scrap;
        self.ship.rare_metal -= cost.rare_metal;
        self.upgrade_levels.set(id, current_level + 1);
        self.apply_permanent_upgrades();
        BuyUpgradeResult::Bought
    }

    pub fn sell_scrap(&mut self) -> u32 {
        const SCRAP_PER_GOLD: u32 = 7;
        let gold = self.ship.scrap / SCRAP_PER_GOLD;
        if gold > 0 {
            self.ship.scrap -= gold * SCRAP_PER_GOLD;
            self.ship.rare_metal += gold;
        }
        gold
    }

    fn apply_permanent_upgrades(&mut self) {
        let hull_bonus = self.upgrade_level(UpgradeId::ReinforcedHull) as f32 * HULL_HP_PER_LEVEL;
        self.ship.max_health = BASE_SHIP_HP + hull_bonus;
        self.ship.health = self.ship.health.min(self.ship.max_health);
    }

    fn damage_mult(&self) -> f32 {
        1.0 + (self.upgrade_level(UpgradeId::WeaponTuning) as f32 * WEAPON_DAMAGE_BONUS_PER_LEVEL)
    }

    pub(crate) fn acceleration(&self) -> f32 {
        let mult = 1.0
            + (self.upgrade_level(UpgradeId::EngineOverdrive) as f32
                * ENGINE_ACCEL_BONUS_PER_LEVEL);
        ACCELERATION * mult
    }

    fn loot_magnet_radius(&self) -> f32 {
        BASE_LOOT_MAGNET_RADIUS
            + (self.upgrade_level(UpgradeId::MagnetArray) as f32 * MAGNET_RADIUS_PER_LEVEL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_objectives_are_reachable_in_solo_and_coop() {
        let bounds = vec2(1280.0, 720.0);
        let asteroid_target = vec2(200.0, 200.0);
        for cooperative in [false, true] {
            for difficulty in [
                Difficulty::Nebula,
                Difficulty::Supernova,
                Difficulty::BlackHole,
            ] {
                let mut game = Game::new(bounds);
                game.difficulty = difficulty;
                if cooperative {
                    game.set_pilot(1, ShipKind::Alpha);
                }

                // Cover the handcrafted space missions and every generated objective set.
                for level in 1..=15 {
                    if game.current_mission.kind == MissionKind::Ground {
                        game.next_mission();
                        continue;
                    }
                    if cooperative {
                        game.prepare_lan_mission();
                    }
                    game.start_mission();
                    let objectives = game.current_mission.objectives.clone();
                    for &objective in &objectives {
                        if let MissionObjective::CollectScrap(target) = objective {
                            // Exercise scrap pickup without relying on random drops.
                            let pos = game.solo_pilot().ship.pos;
                            let mut scrap =
                                crate::systems::spawn_loot(pos, LootType::Scrap(target), 10.0);
                            scrap.vel = Vec2::ZERO;
                            scrap.drift_vel = Vec2::ZERO;
                            game.loot_items.push(scrap);
                        }
                    }

                    let mut outcome = BattleOutcome::Playing;
                    let dt = 0.25;
                    for tick in 1..=720 {
                        // Remove combat difficulty while retaining the actual spawn and objective logic.
                        for enemy in &mut game.enemy_ships {
                            enemy.health = 0.0;
                        }
                        for boss in &mut game.bosses {
                            boss.health = 0.0;
                        }
                        for asteroid in &mut game.asteroids {
                            asteroid.pos = asteroid_target;
                            asteroid.vel = Vec2::ZERO;
                        }
                        if !game.asteroids.is_empty()
                            && objectives.iter().any(|&objective| {
                                matches!(objective, MissionObjective::DestroyAsteroids(_))
                                    && !game.mission_progress.meets(objective)
                            })
                        {
                            game.bullets.push(Bullet {
                                pos: asteroid_target,
                                vel: Vec2::ZERO,
                                owner: Some(0),
                                life_time: BULLET_LIFETIME,
                                style: BulletStyle::Player,
                                homing: false,
                                damage: PLAYER_BULLET_DAMAGE,
                                radius: PLAYER_BULLET_RADIUS,
                            });
                        }

                        outcome = game.step(
                            [PilotInput::default(); MAX_PILOTS],
                            bounds,
                            dt,
                            f64::from(tick) * f64::from(dt),
                        );
                        if !matches!(outcome, BattleOutcome::Playing) {
                            break;
                        }
                    }

                    for objective in objectives {
                        let amount = game.mission_progress.amount(objective);
                        assert!(
                            game.mission_progress.meets(objective),
                            "mission {level}, coop={cooperative}: {objective:?} at {amount}/{}",
                            objective.target(),
                        );
                    }
                    assert!(
                        matches!(outcome, BattleOutcome::Success),
                        "mission {level}, coop={cooperative}"
                    );
                    game.next_mission();
                }
            }
        }
    }

    #[test]
    fn coop_scales_every_count_and_preserves_duration_and_boss_objectives() {
        use MissionObjective::*;
        let base = Mission {
            level_id: 1,
            kind: MissionKind::Space,
            title: String::new(),
            objectives: vec![
                DefeatEnemies(8),
                DestroyAsteroids(3),
                DefeatInterceptors(5),
                DefeatHeavyShips(1),
                CollectScrap(35),
                Survive(60),
                DefeatBosses(2),
            ],
            enemy_spawn_interval: 5.0,
            asteroid_count: 9,
        };
        let coop = lan_mission(base.clone(), true);
        assert_eq!(
            coop.objectives
                .iter()
                .map(|objective| objective.target())
                .collect::<Vec<_>>(),
            vec![12, 5, 8, 2, 53, 60, 2]
        );
        assert!(coop.objectives.contains(&DefeatBosses(2)));
        assert_eq!(coop.asteroid_count, 14);
        assert_eq!(coop.enemy_spawn_interval, 4.0);
        let solo = lan_mission(base, false);
        assert_eq!(solo.asteroid_count, 9);
        assert_eq!(solo.enemy_spawn_interval, 5.0);
    }

    #[test]
    fn ground_mission_clears_three_waves_and_returns_to_the_same_ship() {
        let mut game = Game::new(ground::FIELD);
        game.set_pilot(0, ShipKind::Delta);
        game.current_mission = get_mission(2);
        game.solo_pilot_mut().ship.rare_metal = 62;
        assert!(matches!(
            game.solo_pilot_mut().buy_upgrade(UpgradeId::WeaponTuning),
            BuyUpgradeResult::Bought
        ));
        let rare_metal = game.solo_pilot().ship.rare_metal;

        game.next_mission();
        game.start_mission();
        assert_eq!(game.current_mission.level_id, 3);
        assert_eq!(game.ground.as_ref().unwrap().remaining, 8);
        assert!(game.asteroids.is_empty());
        let dt = 1.0 / 60.0;
        let mut outcome = BattleOutcome::Playing;
        for frame in 0..7200 {
            let battle = game.ground.as_ref().unwrap();
            let pilot = battle.pilots[0].unwrap();
            let target = battle.robots.iter().min_by(|first, second| {
                pilot
                    .pos
                    .distance_squared(first.pos)
                    .total_cmp(&pilot.pos.distance_squared(second.pos))
            });
            let mut inputs = [PilotInput::default(); MAX_PILOTS];
            if let Some(robot) = target {
                inputs[0].ground.aim =
                    Some((robot.pos.x.round() as u16, robot.pos.y.round() as u16));
                inputs[0].fire = true;
            }
            outcome = game.step(inputs, ground::FIELD, dt, f64::from(frame) * f64::from(dt));
            game.drain_audio_cues();
            if !matches!(outcome, BattleOutcome::Playing)
                || game.mission_progress.waves_cleared == ground::WAVE_COUNT
            {
                break;
            }
        }

        assert!(matches!(outcome, BattleOutcome::Playing));
        assert_eq!(game.mission_progress.waves_cleared, 3);
        assert_eq!(game.score, (8 + 12 + 16) * 36 * SCORE_PER_ENEMY_HP);
        assert_eq!(game.solo_pilot().ship.rare_metal, rare_metal);
        let battle = game.ground.as_ref().unwrap();
        assert_eq!(battle.reward_time, 15.0);
        assert!(battle.shots.is_empty());
        let gold_positions: Vec<_> = battle
            .pickups
            .iter()
            .filter_map(|pickup| {
                matches!(pickup.kind, ground::GroundPickupKind::Gold(_)).then_some(pickup.pos)
            })
            .collect();
        assert_eq!(gold_positions.len(), ground::GOLD_PILES);
        for pos in gold_positions {
            game.ground.as_mut().unwrap().pilots[0]
                .as_mut()
                .unwrap()
                .pos = pos;
            outcome = game.step([PilotInput::default(); MAX_PILOTS], ground::FIELD, dt, 0.0);
        }
        assert!(matches!(outcome, BattleOutcome::Success));
        game.next_mission();
        game.start_mission();
        assert_eq!(game.current_mission.level_id, 4);
        assert!(game.ground.is_none());
        assert_eq!(game.solo_pilot().ship.kind, ShipKind::Delta);
        assert_eq!(
            game.solo_pilot().ship.rare_metal,
            rare_metal + ground::GOLD_PILES as u32 * ground::GOLD_PER_PILE
        );
        assert_eq!(game.solo_pilot().upgrade_level(UpgradeId::WeaponTuning), 1);
    }

    #[test]
    fn asteroid_clearing_requires_both_objectives() {
        let mission = get_mission(1);
        let mut progress = MissionProgress {
            enemies_defeated: 8,
            asteroids_destroyed: 9,
            ..Default::default()
        };
        assert!(!progress.completes(&mission));
        progress.asteroids_destroyed += 1;
        assert!(progress.completes(&mission));
    }

    #[test]
    fn patrol_requires_full_survival_time_and_interceptor_kills() {
        let mission = get_mission(2);
        let mut progress = MissionProgress {
            elapsed_seconds: 59.99,
            ..Default::default()
        };
        progress.record_enemy_defeat(EnemyType::Interceptor);
        progress.record_enemy_defeat(EnemyType::Interceptor);
        progress.record_enemy_defeat(EnemyType::Regular);
        progress.record_enemy_defeat(EnemyType::Interceptor);
        assert!(!progress.completes(&mission));

        progress.elapsed_seconds = 60.0;
        assert!(!progress.completes(&mission));
        progress.record_enemy_defeat(EnemyType::Interceptor);
        progress.record_enemy_defeat(EnemyType::Interceptor);
        assert!(progress.completes(&mission));
        assert!(!MissionProgress {
            elapsed_seconds: 60.0,
            enemies_defeated: 12,
            ..Default::default()
        }
        .completes(&mission));
    }

    #[test]
    fn dreadnought_and_salvage_each_require_two_objectives() {
        let boss_mission = get_mission(5);
        let mut progress = MissionProgress {
            bosses_defeated: 1,
            ..Default::default()
        };
        assert!(!progress.completes(&boss_mission));
        for _ in 0..6 {
            progress.record_enemy_defeat(EnemyType::Regular);
        }
        assert!(progress.completes(&boss_mission));

        progress.bosses_defeated = 0;
        assert!(!progress.completes(&boss_mission));
        progress.bosses_defeated = 1;
        assert!(progress.completes(&boss_mission));

        let mut progress = MissionProgress {
            scrap_collected: 35,
            ..Default::default()
        };
        progress.record_enemy_defeat(EnemyType::Heavy);
        assert!(!progress.completes(&get_mission(4)));
        progress.record_enemy_defeat(EnemyType::Heavy);
        assert!(!progress.completes(&get_mission(4)));
        progress.record_enemy_defeat(EnemyType::Heavy);
        assert!(progress.completes(&get_mission(4)));
    }

    #[test]
    fn dreadnought_appears_in_mission_five_and_awards_loot_on_defeat() {
        let bounds = vec2(1280.0, 720.0);
        let mut game = Game::new(bounds);
        for level in 1..5 {
            assert_eq!(game.current_mission.level_id, level);
            game.start_mission();
            assert!(game.bosses.is_empty(), "mission {level}");
            game.next_mission();
        }
        assert_eq!(game.current_mission.level_id, 5);
        game.start_mission();
        for _ in 0..6 {
            game.mission_progress
                .record_enemy_defeat(EnemyType::Regular);
        }

        let boss = game.bosses.first_mut().unwrap();
        boss.health = 1.0;
        let pos = boss.pos + vec2(80.0, 24.0);
        game.bullets.push(Bullet {
            pos,
            vel: Vec2::ZERO,
            owner: Some(0),
            life_time: BULLET_LIFETIME,
            style: BulletStyle::Player,
            homing: false,
            damage: PLAYER_BULLET_DAMAGE,
            radius: PLAYER_BULLET_RADIUS,
        });

        let outcome = game.step([PilotInput::default(); MAX_PILOTS], bounds, 0.0, 0.0);
        assert!(matches!(outcome, BattleOutcome::Success));
        assert!(game.bosses.is_empty());
        assert_eq!(game.score, BOSS_MAX_HEALTH as u32 * SCORE_PER_ENEMY_HP);
        assert_eq!(game.solo_pilot().mission_points(), 1);
        assert!(matches!(
            game.loot_items[0].item_type,
            LootType::RareMetal(10..=49)
        ));

        game.next_mission();
        assert_eq!(game.current_mission.level_id, 6);
        game.start_mission();
        assert!(game.bosses.is_empty());
        assert_eq!(game.solo_pilot().mission_points(), 0);
    }

    #[test]
    fn campaign_repeats_ground_missions_and_escalates_dreadnought_encounters() {
        let mut game = Game::new(vec2(1280.0, 720.0));
        for level in 1..=18 {
            game.start_mission();
            assert_eq!(game.current_mission.level_id, level);
            assert_eq!(
                game.ground.is_some(),
                [3, 6, 9, 12, 15, 18].contains(&level)
            );
            assert_eq!(
                game.bosses.len(),
                match level {
                    5 => 1,
                    8 | 11 | 14 | 17 => 2,
                    _ => 0,
                },
                "mission {level}"
            );
            if !game.bosses.is_empty() {
                assert_eq!(
                    game.current_mission.extra_boss_reinforcements(),
                    match level {
                        11 => 1,
                        14 | 17 => 2,
                        _ => 0,
                    }
                );
            }
            game.next_mission();
        }
    }

    #[test]
    fn dreadnought_pair_requires_both_kills_and_rewards_each_even_in_the_same_frame() {
        let bounds = vec2(1280.0, 720.0);
        for simultaneous in [false, true] {
            let mut game = Game::new(bounds);
            game.current_mission = get_mission(8);
            game.start_mission();
            game.mission_progress.enemies_defeated = 6;
            for boss in &mut game.bosses {
                boss.health = 1.0;
            }
            let shot_at = |boss: &Boss| Bullet {
                pos: boss.pos + vec2(0.0, 24.0),
                vel: Vec2::ZERO,
                owner: Some(0),
                life_time: BULLET_LIFETIME,
                style: BulletStyle::Player,
                homing: false,
                damage: PLAYER_BULLET_DAMAGE,
                radius: PLAYER_BULLET_RADIUS,
            };
            game.bullets.push(shot_at(&game.bosses[0]));
            if simultaneous {
                game.bullets.push(shot_at(&game.bosses[1]));
            } else {
                let outcome = game.step([PilotInput::default(); MAX_PILOTS], bounds, 0.0, 0.0);
                assert!(matches!(outcome, BattleOutcome::Playing));
                assert_eq!(game.mission_progress.bosses_defeated, 1);
                assert_eq!(game.bosses.len(), 1);
                game.bullets.push(shot_at(&game.bosses[0]));
            }
            let outcome = game.step([PilotInput::default(); MAX_PILOTS], bounds, 0.0, 0.0);
            assert!(matches!(outcome, BattleOutcome::Success));
            assert_eq!(game.mission_progress.bosses_defeated, 2);
            assert!(game.bosses.is_empty());
            assert_eq!(game.score, 2 * BOSS_MAX_HEALTH as u32 * SCORE_PER_ENEMY_HP);
            assert_eq!(game.solo_pilot().mission_points(), 2);
            assert_eq!(
                game.loot_items
                    .iter()
                    .filter(|loot| matches!(loot.item_type, LootType::RareMetal(10..=49)))
                    .count(),
                2
            );
        }
    }
}

use crate::draw::{draw_menu_label, draw_text_with_font};
use crate::game::ground::{
    self, CoverKind, GroundBattle, GroundCover, GroundInput, GroundPickup, GroundPilot,
};
use crate::game::{PilotInput, MAX_PILOTS};
use crate::resources::Resources;
use macroquad::prelude::*;
use std::f32::consts::TAU;

const PIXEL_WIDTH: u32 = 480;
const PIXEL_HEIGHT: u32 = 270;
const ACTOR_FRAME: f32 = 48.0;
const GATE_FRAME: f32 = 96.0;
const TEAM_COLORS: [Color; MAX_PILOTS] = [SKYBLUE, GOLD, LIME, VIOLET];

pub struct GroundArt {
    field: RenderTarget,
    floor: Option<Texture2D>,
    pilot: Option<Texture2D>,
    robot: Option<Texture2D>,
    gate: Option<Texture2D>,
}

impl GroundArt {
    pub async fn load() -> Self {
        async fn texture(name: &str) -> Option<Texture2D> {
            let path = format!("assets/ground/{name}.png");
            match load_texture(&path).await {
                Ok(texture) => {
                    texture.set_filter(FilterMode::Nearest);
                    Some(texture)
                }
                Err(error) => {
                    eprintln!("Could not load {path}: {error}");
                    None
                }
            }
        }

        let field = render_target(PIXEL_WIDTH, PIXEL_HEIGHT);
        field.texture.set_filter(FilterMode::Nearest);
        Self {
            field,
            floor: texture("rust_mine").await,
            pilot: texture("pilot").await,
            robot: texture("robot").await,
            gate: texture("gate").await,
        }
    }

    fn draw_floor(&self, warning: Option<usize>, time: f32) {
        if let Some(floor) = &self.floor {
            draw_texture_ex(
                floor,
                0.0,
                0.0,
                WHITE,
                DrawTextureParams {
                    dest_size: Some(ground::FIELD),
                    ..Default::default()
                },
            );
        } else {
            draw_rectangle(0.0, 0.0, ground::FIELD.x, ground::FIELD.y, color(0x322c32));
            draw_rectangle(100.0, 76.0, 1720.0, 928.0, color(0x70514a));
            draw_rectangle_lines(140.0, 105.0, 1640.0, 870.0, 6.0, color(0xa28260));
        }

        for (index, gate) in ground::GATES.into_iter().enumerate() {
            let active = warning == Some(index);
            let light = if active && ((time * 12.0) as u32).is_multiple_of(2) {
                color(0xffac38)
            } else if active {
                color(0x9e3d28)
            } else {
                color(0x547573)
            };
            let direction = (ground::FIELD / 2.0 - gate).normalize();
            let across = direction.perp();
            if active {
                for step in 1..=3 {
                    let point = gate + direction * (step as f32 * 23.0 + 26.0);
                    world_line(point - direction * 12.0 - across * 19.0, point, 6.0, light);
                    world_line(point - direction * 12.0 + across * 19.0, point, 6.0, light);
                }
            }
            let mut center = gate - direction * 48.0 + vec2(0.0, -6.0);
            center.y = center.y.max(96.0);
            if let Some(texture) = &self.gate {
                draw_frame(texture, center, GATE_FRAME, index, 0, 238.0, WHITE);
            } else {
                let a = center - across * 58.0;
                let b = center + across * 58.0;
                world_line(a, b, 21.0, color(0x383039));
                block(a, vec2(34.0, 36.0), color(0x7f5142));
                block(b, vec2(34.0, 36.0), color(0x7f5142));
            }
            for side in [-1.0, 1.0] {
                block(gate + across * (side * 52.0), vec2(12.0, 12.0), light);
            }
        }
    }

    pub fn pilot(&self, pos: Vec2, facing: f32, walk: f32, size: f32, tint: Color) {
        if let Some(texture) = &self.pilot {
            draw_frame(
                texture,
                pos,
                ACTOR_FRAME,
                direction_index(facing),
                walk_frame(walk),
                size,
                tint,
            );
        } else {
            draw_fallback_actor(pos, facing, size, color(0xd59a54), color(0x97dbd9));
        }
    }

    pub fn robot(&self, pos: Vec2, facing: f32, walk: f32, size: f32, tint: Color) {
        if let Some(texture) = &self.robot {
            draw_frame(
                texture,
                pos,
                ACTOR_FRAME,
                direction_index(facing),
                walk_frame(walk),
                size,
                tint,
            );
        } else {
            draw_fallback_actor(pos, facing, size, color(0xa85438), color(0xff6746));
        }
    }
}

struct Viewport {
    offset: Vec2,
    scale: f32,
}

impl Viewport {
    fn new(window: Vec2) -> Self {
        let scale = (window / ground::FIELD).min_element().max(f32::EPSILON);
        Self {
            offset: (window - ground::FIELD * scale) / 2.0,
            scale,
        }
    }

    fn screen(&self, world: Vec2) -> Vec2 {
        self.offset + world * self.scale
    }

    fn cursor(&self, point: Vec2) -> Option<Vec2> {
        let world = (point - self.offset) / self.scale;
        Rect::new(0.0, 0.0, ground::FIELD.x, ground::FIELD.y)
            .contains(world)
            .then_some(world)
    }
}

fn viewport() -> Viewport {
    Viewport::new(vec2(screen_width(), screen_height()))
}

pub fn controls() -> PilotInput {
    let axis = |backward: [KeyCode; 2], forward: [KeyCode; 2]| {
        i8::from(forward.into_iter().any(is_key_down))
            - i8::from(backward.into_iter().any(is_key_down))
    };
    let aim = viewport()
        .cursor(mouse_position().into())
        .map(|pos| (pos.x.round() as u16, pos.y.round() as u16));
    let keyboard_fire = is_key_down(KeyCode::Space) || is_key_pressed(KeyCode::Space);
    let mouse_fire = aim.is_some()
        && (is_mouse_button_down(MouseButton::Left) || is_mouse_button_pressed(MouseButton::Left));
    PilotInput {
        fire: keyboard_fire || mouse_fire,
        ground: GroundInput {
            movement: [
                axis([KeyCode::A, KeyCode::Left], [KeyCode::D, KeyCode::Right]),
                axis([KeyCode::W, KeyCode::Up], [KeyCode::S, KeyCode::Down]),
            ],
            aim,
        },
        ..PilotInput::default()
    }
}

pub fn draw_cursor() {
    let point: Vec2 = mouse_position().into();
    if viewport().cursor(point).is_none() {
        return;
    }
    for dir in [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y] {
        world_line(point + dir * 5.0, point + dir * 12.0, 3.0, color(0x241e24));
        world_line(point + dir * 6.0, point + dir * 11.0, 1.0, color(0xf8db8c));
    }
}

pub fn render(
    battle: &GroundBattle,
    hud: &GroundBattle,
    slot: usize,
    names: Option<[&str; MAX_PILOTS]>,
    local: Option<GroundPilot>,
    res: &Resources,
) {
    let art = &res.ground_art;
    let view = viewport();
    let mut camera =
        Camera2D::from_display_rect(Rect::new(0.0, 0.0, ground::FIELD.x, ground::FIELD.y));
    camera.render_target = Some(art.field.clone());
    set_camera(&camera);
    clear_background(BLACK);
    art.draw_floor(battle.warning_gate(), battle.elapsed);
    for cover in &battle.cover {
        draw_cover(*cover);
    }

    for &pickup in &battle.pickups {
        let position = pickup.position();
        let pulse = 0.6 + 0.25 * (battle.elapsed * 5.0).cos();
        let (sprite, light) = match pickup {
            GroundPickup::Health => (&res.loot_health, color(0x67bd9d)),
            GroundPickup::RapidFire => (&res.loot_rapid_fire, color(0x84d0f0)),
        };
        draw_circle(
            position.x,
            position.y,
            29.0,
            Color {
                a: pulse * 0.34,
                ..light
            },
        );
        draw_circle_lines(
            position.x,
            position.y,
            28.0,
            3.0,
            Color { a: pulse, ..light },
        );
        sprite.draw(position, 44.0, 0.0);
    }

    for robot in &battle.robots {
        shadow(robot.pos, 23.0);
        if robot.ranged {
            let light = if robot.winding_up { 0xff76ad } else { 0x92365c };
            draw_circle_lines(robot.pos.x, robot.pos.y, 26.0, 4.0, color(light));
        }
        art.robot(
            robot.pos,
            robot.facing,
            (battle.elapsed * 3.5 + robot.pos.x * 0.009).fract(),
            83.0,
            WHITE,
        );
    }

    let mut positions = [None; MAX_PILOTS];
    for (index, pilot) in battle.pilots.iter().enumerate() {
        let pilot = if index == slot {
            local.or(*pilot)
        } else {
            *pilot
        };
        let Some(pilot) = pilot.filter(GroundPilot::is_alive) else {
            continue;
        };
        positions[index] = Some(pilot.pos);
        shadow(pilot.pos, 20.0);
        draw_circle_lines(pilot.pos.x, pilot.pos.y, 28.0, 4.0, TEAM_COLORS[index]);
        let tint = if pilot.hurt_timer > 0.25 && ((battle.elapsed * 24.0) as u32).is_multiple_of(2)
        {
            Color::from_rgba(255, 150, 142, 205)
        } else {
            WHITE
        };
        art.pilot(pilot.pos, pilot.facing, pilot.walk_phase, 92.0, tint);
    }

    for shot in &battle.shots {
        let (tail_size, edge, core) = if shot.owner.is_some() {
            (28.0, 0xc76e3c, 0xffebae)
        } else {
            (19.0, 0xaa3567, 0xffa4c6)
        };
        let tail = shot.velocity.normalize_or_zero() * tail_size;
        world_line(shot.pos - tail, shot.pos, 9.0, color(edge));
        world_line(shot.pos - tail * 0.68, shot.pos, 4.0, color(core));
        if shot.owner.is_none() {
            block(shot.pos, Vec2::splat(10.0), color(core));
        }
    }

    for impact in &battle.impacts {
        let duration = if impact.destroyed { 0.34 } else { 0.12 };
        let progress = 1.0 - impact.ttl / duration;
        for index in 0..(if impact.destroyed { 9 } else { 4 }) {
            let dir = Vec2::from_angle(index as f32 * 2.4 + impact.pos.x * 0.05);
            let distance = if impact.destroyed { 44.0 } else { 20.0 };
            let pos = impact.pos + dir * (4.0 + distance * progress);
            let px = (8.0 - progress * 4.0).max(4.0);
            let shade = if index % 3 == 0 { 0xffdb83 } else { 0xca5940 };
            block(
                pos,
                Vec2::splat(px),
                Color {
                    a: (1.0 - progress) * 0.88,
                    ..color(shade)
                },
            );
        }
    }

    set_default_camera();
    draw_field(art, &view);
    if let Some(names) = names {
        for (index, position) in positions.into_iter().enumerate() {
            if let Some(position) = position {
                let point = view.screen(position - vec2(0.0, 63.0));
                draw_menu_label(
                    names[index],
                    Rect::new(point.x - 82.0, point.y - 9.0, 164.0, 18.0),
                    12,
                    TEAM_COLORS[index],
                    res,
                );
            }
        }
    }
    render_hud(hud, slot, names, &view, res);
}

fn draw_cover(cover: GroundCover) {
    let Rect { x, y, w, h } = cover.bounds();
    let plate = |x0, y0, width, height, shade| {
        draw_rectangle(x + x0, y + y0, width, height, color(shade));
    };
    plate(8.0, 8.0, w, h, 0x30252b);
    plate(0.0, 0.0, w, h, 0x26232b);

    match cover.kind {
        CoverKind::Crate => {
            plate(4.0, 4.0, w - 8.0, h - 8.0, 0x90533b);
            plate(8.0, 8.0, w - 16.0, h - 24.0, 0xa86748);
            for stripe in [20.0, 32.0, 44.0] {
                plate(12.0, stripe, w - 24.0, 4.0, 0x694337);
            }
            for rib in [8.0, w - 20.0] {
                plate(rib, 4.0, 12.0, h - 8.0, 0xc18660);
                plate(rib + 8.0, 12.0, 4.0, h - 24.0, 0x6a4439);
            }
            plate(32.0, h - 20.0, 20.0, 8.0, 0x352d37);
        }
        CoverKind::Compressor => {
            plate(4.0, 4.0, w - 8.0, h - 8.0, 0x435156);
            plate(8.0, 8.0, w - 16.0, 12.0, 0x7c8780);
            plate(12.0, 24.0, 56.0, h - 44.0, 0x283337);
            for vent in [28.0, 40.0, 52.0, 64.0] {
                plate(16.0, vent, 48.0, 4.0, 0x636d64);
            }
            plate(76.0, 24.0, 20.0, h - 44.0, 0x8c563c);
            plate(80.0, 28.0, 8.0, h - 52.0, 0xc48559);
            plate(72.0, h - 16.0, 24.0, 8.0, 0x355054);
            plate(76.0, h - 16.0, 8.0, 4.0, 0x93cfbc);
        }
        CoverKind::Barrier => {
            plate(4.0, 4.0, w - 8.0, h - 8.0, 0x555357);
            plate(8.0, 8.0, w - 16.0, 8.0, 0x9c9080);
            plate(12.0, 20.0, w - 24.0, 20.0, 0x343139);
            for index in 0..6 {
                let stripe = 16.0 + index as f32 * 20.0;
                for line in 0..4 {
                    plate(
                        stripe + line as f32 * 4.0,
                        32.0 - line as f32 * 4.0,
                        10.0,
                        4.0,
                        0xcc9b51,
                    );
                }
            }
            for end in [4.0, w - 16.0] {
                plate(end, 4.0, 12.0, h - 8.0, 0x80533e);
                plate(end, 4.0, 12.0, 8.0, 0xba7b55);
            }
        }
    }
    plate(8.0, h - 8.0, w - 16.0, 4.0, 0x393036);
}

pub fn arrival(elapsed: f32, res: &Resources) {
    let view = viewport();
    let art = &res.ground_art;
    let mut camera =
        Camera2D::from_display_rect(Rect::new(0.0, 0.0, ground::FIELD.x, ground::FIELD.y));
    camera.render_target = Some(art.field.clone());
    set_camera(&camera);
    clear_background(BLACK);
    art.draw_floor(None, elapsed);
    set_default_camera();
    draw_field(art, &view);
    draw_rectangle(
        view.offset.x,
        view.offset.y,
        ground::FIELD.x * view.scale,
        ground::FIELD.y * view.scale,
        Color::new(0.12, 0.08, 0.09, 0.73),
    );
    let window = vec2(screen_width(), screen_height());
    let text_scale = (window / vec2(960.0, 540.0)).min_element().min(1.2);
    let center = window / 2.0;
    art.pilot(
        center - vec2(0.0, 62.0 * text_scale),
        1.57,
        0.0,
        152.0 * text_scale,
        WHITE,
    );
    draw_menu_label(
        &res.lang.t("mission_rust_mine"),
        Rect::new(0.0, center.y + 11.0, window.x, 57.0 * text_scale),
        49,
        color(0xf6dc9e),
        res,
    );
    draw_menu_label(
        &res.lang.t("ground_deploying"),
        Rect::new(
            0.0,
            center.y + 69.0 * text_scale,
            window.x,
            33.0 * text_scale,
        ),
        18,
        SKYBLUE,
        res,
    );
}

fn render_hud(
    battle: &GroundBattle,
    slot: usize,
    names: Option<[&str; MAX_PILOTS]>,
    view: &Viewport,
    res: &Resources,
) {
    let width = ground::FIELD.x * view.scale;
    let hud_scale = (width / 1280.0).clamp(0.42, 1.3);
    let top = view.offset.y + 12.0 * hud_scale;
    let left = view.offset.x + 16.0 * hud_scale;
    let foreground = color(0xffe4ac);
    let panel = color(0x271f26);
    let accent = color(0xa36549);

    let wave_width = 314.0 * hud_scale;
    let wave_left = view.offset.x + width - wave_width - 16.0 * hud_scale;
    draw_rectangle(wave_left, top, wave_width, 54.0 * hud_scale, panel);
    draw_rectangle(wave_left, top, wave_width, 2.0 * hud_scale, accent);
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("wave", battle.wave);
    args.set("total", ground::WAVE_COUNT);
    args.set("remaining", battle.remaining);
    args.set("seconds", battle.spawn_in.ceil() as u32);
    draw_menu_label(
        &res.lang.format("ground_wave", Some(&args)),
        Rect::new(
            wave_left,
            top + 5.0 * hud_scale,
            wave_width,
            21.0 * hud_scale,
        ),
        (18.0 * hud_scale) as u16,
        foreground,
        res,
    );
    let status = res.lang.format(
        if battle.intermission() {
            "ground_next_wave"
        } else {
            "ground_remaining"
        },
        Some(&args),
    );
    draw_menu_label(
        &status,
        Rect::new(
            wave_left,
            top + 27.0 * hud_scale,
            wave_width,
            19.0 * hud_scale,
        ),
        (13.0 * hud_scale) as u16,
        color(0xaec9c3),
        res,
    );

    let row = 22.0 * hud_scale;
    let roster_width = 160.0 * hud_scale;
    let row_stride = row + 4.0 * hud_scale;
    let pilots = battle
        .pilots
        .iter()
        .enumerate()
        .filter_map(|(slot, pilot)| pilot.as_ref().map(|pilot| (slot, pilot)));
    for (card, (index, pilot)) in pilots.enumerate() {
        let left = left + (card % 2) as f32 * (roster_width + 6.0 * hud_scale);
        let y = top + (card / 2) as f32 * row_stride;
        let health = pilot.health / ground::MAX_HEALTH;
        let label = names.map_or_else(
            || res.lang.t("ground_suit"),
            |players| players[index].into(),
        );
        draw_rectangle(left, y, roster_width, row, panel);
        draw_rectangle(left, y, 3.0 * hud_scale, row, TEAM_COLORS[index]);
        draw_menu_label(
            &label,
            Rect::new(
                left + 5.0 * hud_scale,
                y + 2.0 * hud_scale,
                roster_width - 43.0 * hud_scale,
                12.0 * hud_scale,
            ),
            (12.0 * hud_scale) as u16,
            WHITE,
            res,
        );
        draw_menu_label(
            &(pilot.health.ceil() as u32).to_string(),
            Rect::new(
                left + roster_width - 36.0 * hud_scale,
                y + 2.0 * hud_scale,
                31.0 * hud_scale,
                12.0 * hud_scale,
            ),
            (11.0 * hud_scale) as u16,
            WHITE,
            res,
        );
        let bar = roster_width - 14.0 * hud_scale;
        draw_rectangle(
            left + 7.0 * hud_scale,
            y + 16.0 * hud_scale,
            bar,
            3.0 * hud_scale,
            color(0x583740),
        );
        draw_rectangle(
            left + 7.0 * hud_scale,
            y + 16.0 * hud_scale,
            bar * health,
            3.0 * hud_scale,
            if health > 0.32 {
                TEAM_COLORS[index]
            } else {
                color(0xff7a62)
            },
        );
    }

    if let Some(pilot) = &battle.pilots[slot] {
        let note = if !pilot.is_alive() && names.is_some() {
            Some(res.lang.t("ground_spectating"))
        } else if pilot.is_alive() && pilot.rapid_fire > 0.0 {
            args.set("seconds", pilot.rapid_fire.ceil() as u32);
            Some(res.lang.format("ground_rapid_fire", Some(&args)))
        } else {
            None
        };
        if let Some(note) = note {
            let count = battle.pilots.iter().flatten().count();
            let y = top + count.div_ceil(2) as f32 * row_stride;
            draw_text_with_font(
                &note,
                left + 2.0 * hud_scale,
                y + 14.0 * hud_scale,
                13.0 * hud_scale,
                SKYBLUE,
                res,
            );
        }
    }
}

fn draw_field(art: &GroundArt, view: &Viewport) {
    draw_rectangle(0.0, 0.0, screen_width(), screen_height(), color(0x211a21));
    draw_texture_ex(
        &art.field.texture,
        view.offset.x,
        view.offset.y,
        WHITE,
        DrawTextureParams {
            dest_size: Some(ground::FIELD * view.scale),
            flip_y: true,
            ..Default::default()
        },
    );
}

fn direction_index(facing: f32) -> usize {
    ((facing.rem_euclid(TAU) * 8.0 / TAU).round() as usize) % 8
}

fn walk_frame(walk: f32) -> usize {
    if walk == 0.0 {
        0
    } else {
        1 + (walk * 4.0).floor() as usize % 4
    }
}

fn draw_frame(
    texture: &Texture2D,
    pos: Vec2,
    frame: f32,
    column: usize,
    row: usize,
    size: f32,
    tint: Color,
) {
    draw_texture_ex(
        texture,
        pos.x - size / 2.0,
        pos.y - size * 0.57,
        tint,
        DrawTextureParams {
            source: Some(Rect::new(
                column as f32 * frame,
                row as f32 * frame,
                frame,
                frame,
            )),
            dest_size: Some(Vec2::splat(size)),
            ..Default::default()
        },
    );
}

fn shadow(pos: Vec2, radius: f32) {
    draw_ellipse(
        pos.x + 5.0,
        pos.y + 13.0,
        radius,
        radius * 0.51,
        0.0,
        Color::from_rgba(29, 19, 26, 122),
    );
}

fn draw_fallback_actor(pos: Vec2, facing: f32, size: f32, body: Color, light: Color) {
    let direction = Vec2::from_angle(facing);
    block(pos, Vec2::splat(size * 0.47), color(0x352934));
    block(pos, Vec2::splat(size * 0.36), body);
    block(
        pos + direction * size * 0.16,
        Vec2::splat(size * 0.14),
        light,
    );
}

fn block(center: Vec2, size: Vec2, color: Color) {
    draw_rectangle(
        center.x - size.x / 2.0,
        center.y - size.y / 2.0,
        size.x,
        size.y,
        color,
    );
}

fn world_line(start: Vec2, end: Vec2, width: f32, color: Color) {
    draw_line(start.x, start.y, end.x, end.y, width, color);
}

const fn color(rgb: u32) -> Color {
    Color::from_rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255)
}

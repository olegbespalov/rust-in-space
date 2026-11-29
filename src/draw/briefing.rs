use crate::components::{Mission, MissionKind, MissionObjective};
use crate::resources::Resources;
use macroquad::prelude::*;

const SPEECH_PATTERN: [usize; 8] = [1, 2, 0, 3, 2, 1, 3, 0];
const CHARACTERS_PER_SECOND: f64 = 32.0;

pub(super) fn draw_transmission(
    mission: &Mission,
    bounds: Rect,
    scale: f32,
    elapsed: f64,
    res: &Resources,
) {
    let dialogue = res.lang.t(dialogue_key(mission));
    let mut visible_chars = (elapsed * CHARACTERS_PER_SECOND) as usize;
    let speaking = visible_chars < dialogue.chars().count();
    let frame = if speaking {
        SPEECH_PATTERN[(elapsed * 9.0) as usize % SPEECH_PATTERN.len()]
    } else {
        0
    };

    draw_rectangle(
        bounds.x,
        bounds.y,
        bounds.w,
        bounds.h,
        Color::from_rgba(17, 24, 37, 248),
    );
    draw_rectangle_lines(bounds.x, bounds.y, bounds.w, bounds.h, 1.5 * scale, ORANGE);
    let portrait_pos = vec2(bounds.x, bounds.y) + vec2(8.0, 8.0) * scale;
    draw_dealer_portrait(portrait_pos, 108.0 * scale, frame, res);

    let x = bounds.x + 136.0 * scale;
    let width = bounds.right() - x - 20.0 * scale;
    let speaker = res.lang.t("briefing_scrap_dealer");
    draw_dialogue_line(
        &speaker,
        &speaker,
        vec2(x, bounds.y + 27.0 * scale),
        width,
        18.0 * scale,
        ORANGE,
        res,
    );
    for (row, line) in dialogue.lines().enumerate() {
        let end = line
            .char_indices()
            .nth(visible_chars)
            .map_or(line.len(), |(index, _)| index);
        draw_dialogue_line(
            line,
            &line[..end],
            vec2(x, bounds.y + (55.0 + row as f32 * 24.0) * scale),
            width,
            16.0 * scale,
            WHITE,
            res,
        );
        visible_chars = visible_chars.saturating_sub(line.chars().count() + 1);
    }
}

pub(super) fn draw_dealer_portrait(pos: Vec2, size: f32, frame: usize, res: &Resources) {
    let portrait = &res.scrap_dealer_portrait;
    let tile = vec2(portrait.width(), portrait.height()) / 2.0;
    draw_texture_ex(
        portrait,
        pos.x,
        pos.y,
        WHITE,
        DrawTextureParams {
            source: Some(Rect::new(
                (frame % 2) as f32 * tile.x,
                (frame / 2) as f32 * tile.y,
                tile.x,
                tile.y,
            )),
            dest_size: Some(Vec2::splat(size)),
            ..Default::default()
        },
    );
    draw_rectangle_lines(pos.x, pos.y, size, size, 1.0, ORANGE);
}

fn draw_dialogue_line(
    line: &str,
    visible: &str,
    position: Vec2,
    width: f32,
    size: f32,
    color: Color,
    res: &Resources,
) {
    const FONT_SIZE: u16 = 24;
    let font = res.text_font(line);
    let dimensions = measure_text(line, font, FONT_SIZE, 1.0);
    draw_text_ex(
        visible,
        position.x,
        position.y,
        TextParams {
            font,
            font_size: FONT_SIZE,
            font_scale: (width / dimensions.width).min(size / f32::from(FONT_SIZE)),
            color,
            ..Default::default()
        },
    );
}

fn dialogue_key(mission: &Mission) -> &'static str {
    use MissionObjective::*;

    match mission.level_id {
        1 => "briefing_dust",
        2 => "briefing_kamikaze",
        3 => "briefing_first_mine",
        4 => "briefing_scrap_yard",
        Mission::FIRST_DREADNOUGHT_LEVEL => "briefing_first_dreadnought",
        6 => "briefing_first_route",
        _ if mission.kind == MissionKind::Ground => "briefing_mine",
        _ if mission.dreadnought_count() > 0 => "briefing_dreadnoughts",
        _ => match mission.objectives.first() {
            Some(CollectScrap(_)) => "briefing_salvage",
            Some(Survive(_)) => "briefing_hold",
            _ => "briefing_patrol",
        },
    }
}

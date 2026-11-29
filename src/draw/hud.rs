use super::draw_menu_label;
use crate::components::Ship;
use crate::resources::Resources;
use macroquad::prelude::*;

pub(super) const PANEL_OPACITY: f32 = 0.35;
const PANEL: Color = Color {
    a: PANEL_OPACITY,
    ..Color::from_hex(0x271f26)
};
const ACCENT: Color = Color::from_hex(0xa36549);
const HEADING: Color = Color::from_hex(0xffe4ac);
pub const DETAIL: Color = Color::from_hex(0xaec9c3);
const DANGER: Color = Color::from_hex(0xff7a62);
const EMPTY_METER: Color = Color::from_hex(0x583740);

const STATUS_WIDTH: f32 = 202.0;
const METER_HEIGHT: f32 = 28.0;
pub const METER_STRIDE: f32 = METER_HEIGHT + 4.0;
const DETAIL_HEIGHT: f32 = 20.0;

pub fn inventory_label(ship: &Ship, res: &Resources) -> String {
    format!(
        "{} {} · {} {}",
        res.lang.t("rust"),
        ship.scrap,
        res.lang.t("gold"),
        ship.rare_metal
    )
}

pub struct Hud {
    origin: Vec2,
    width: f32,
    scale: f32,
}

impl Hud {
    pub fn new(area: Rect) -> Self {
        let scale = (area.size() / vec2(1280.0, 720.0))
            .min_element()
            .clamp(0.01, 1.3);
        Self {
            origin: area.point() + vec2(16.0, 12.0) * scale,
            width: area.w / scale - 32.0,
            scale,
        }
    }

    pub fn meter(
        &self,
        column: usize,
        top: f32,
        label: &str,
        (current, maximum): (f32, f32),
        tint: Color,
        res: &Resources,
    ) {
        let x = column as f32 * (STATUS_WIDTH + 6.0);
        self.fill(x, top, STATUS_WIDTH, METER_HEIGHT, PANEL);
        self.fill(x, top, 3.0, METER_HEIGHT, tint);
        self.label(
            label,
            Rect::new(x + 4.0, top, 108.0, 20.0),
            14.0,
            WHITE,
            res,
        );
        self.label(
            &format!("{:.0}/{maximum:.0}", current.max(0.0).ceil()),
            Rect::new(x + 108.0, top, 94.0, 20.0),
            14.0,
            WHITE,
            res,
        );
        let fill = (current / maximum).clamp(0.0, 1.0);
        let width = STATUS_WIDTH - 14.0;
        self.fill(x + 7.0, top + 21.0, width, 3.0, EMPTY_METER);
        self.fill(
            x + 7.0,
            top + 21.0,
            width * fill,
            3.0,
            if fill > 0.32 { tint } else { DANGER },
        );
    }

    pub fn status(&self, top: f32, rows: &[(&str, Color)], res: &Resources) -> f32 {
        let height = DETAIL_HEIGHT * rows.len() as f32 + 4.0;
        self.fill(0.0, top, STATUS_WIDTH, height, PANEL);
        self.rows(0.0, top + 2.0, STATUS_WIDTH, rows, res);
        top + height + 4.0
    }

    pub fn objectives(
        &self,
        title: &str,
        rows: &[(impl AsRef<str>, Color)],
        res: &Resources,
    ) -> Vec2 {
        const WIDTH: f32 = 314.0;
        let x = self.width - WIDTH;
        let height = 34.0 + DETAIL_HEIGHT * rows.len() as f32;
        self.fill(x, 0.0, WIDTH, height, PANEL);
        self.fill(x, 0.0, WIDTH, 2.0, ACCENT);
        self.label(title, Rect::new(x, 4.0, WIDTH, 24.0), 18.0, HEADING, res);
        self.rows(x, 27.0, WIDTH, rows, res);
        self.origin + vec2(self.width, height + 6.0) * self.scale
    }

    fn rows(
        &self,
        x: f32,
        top: f32,
        width: f32,
        rows: &[(impl AsRef<str>, Color)],
        res: &Resources,
    ) {
        for (index, (text, color)) in rows.iter().enumerate() {
            let y = top + index as f32 * DETAIL_HEIGHT;
            self.label(
                text.as_ref(),
                Rect::new(x, y, width, DETAIL_HEIGHT),
                14.0,
                *color,
                res,
            );
        }
    }

    fn label(&self, text: &str, rect: Rect, size: f32, color: Color, res: &Resources) {
        let pos = self.origin + rect.point() * self.scale;
        draw_menu_label(
            text,
            Rect::new(pos.x, pos.y, rect.w * self.scale, rect.h * self.scale),
            (size * self.scale).max(1.0) as u16,
            color,
            res,
        );
    }

    fn fill(&self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        let pos = self.origin + vec2(x, y) * self.scale;
        draw_rectangle(pos.x, pos.y, width * self.scale, height * self.scale, color);
    }
}

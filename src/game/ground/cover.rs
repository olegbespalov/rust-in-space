use super::{ACTOR_RADIUS, ARENA_INSET, FIELD};
use macroquad::{prelude::*, rand::RandGenerator};
use serde::{Deserialize, Serialize};
use std::{
    collections::{hash_map::RandomState, VecDeque},
    hash::BuildHasher,
};

const CELL: f32 = 40.0;
const COLUMNS: usize = ((FIELD.x - ARENA_INSET.x * 2.0) / CELL) as usize + 1;
const ROWS: usize = ((FIELD.y - ARENA_INSET.y * 2.0) / CELL) as usize + 1;
const CELLS: usize = COLUMNS * ROWS;
const UNREACHED: u16 = u16::MAX;
const BLOCKED: u16 = u16::MAX - 1;
const EDGE_GAP: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoverKind {
    Crate,
    Compressor,
    Barrier,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroundCover {
    pub center: Vec2,
    pub kind: CoverKind,
}

impl GroundCover {
    pub fn bounds(self) -> Rect {
        let size = match self.kind {
            CoverKind::Crate => vec2(84.0, 72.0),
            CoverKind::Compressor => vec2(112.0, 96.0),
            CoverKind::Barrier => vec2(152.0, 56.0),
        };
        let corner = self.center - size / 2.0;
        Rect::new(corner.x, corner.y, size.x, size.y)
    }

    fn expanded(self, margin: f32) -> Rect {
        let bounds = self.bounds();
        Rect::new(
            bounds.x - margin,
            bounds.y - margin,
            bounds.w + 2.0 * margin,
            bounds.h + 2.0 * margin,
        )
    }
}

pub(super) fn generate_cover() -> Vec<GroundCover> {
    generate_layout(RandomState::new().hash_one(()))
}

fn generate_layout(seed: u64) -> Vec<GroundCover> {
    let random = RandGenerator::new();
    random.srand(seed);
    // Slots leave the center, pickups, and all four entrances free. Jitter moves
    // the cover inside each slot while keeping corridors wide enough for robots.
    let mut slots = [
        vec2(390.0, 270.0),
        vec2(730.0, 270.0),
        vec2(1190.0, 270.0),
        vec2(1530.0, 270.0),
        vec2(500.0, 540.0),
        vec2(1420.0, 540.0),
        vec2(390.0, 810.0),
        vec2(730.0, 810.0),
        vec2(1190.0, 810.0),
        vec2(1530.0, 810.0),
    ];
    let kinds = [CoverKind::Crate, CoverKind::Compressor, CoverKind::Barrier];
    (0..8)
        .map(|index| {
            let selected = random.gen_range(index, slots.len());
            slots.swap(index, selected);
            let dx = random.gen_range(0, 23) - 11;
            let dy = random.gen_range(0, 17) - 8;
            let jitter = vec2(dx as f32, dy as f32) * 4.0;
            GroundCover {
                center: slots[index] + jitter,
                kind: kinds[index % kinds.len()],
            }
        })
        .collect()
}

pub(super) fn first_hit(
    cover: &[GroundCover],
    start: Vec2,
    travel: Vec2,
    radius: f32,
) -> Option<f32> {
    cover
        .iter()
        .filter_map(|obstacle| segment_hit(obstacle.expanded(radius), start, travel))
        .min_by(f32::total_cmp)
}

fn segment_hit(bounds: Rect, start: Vec2, travel: Vec2) -> Option<f32> {
    let min = vec2(bounds.x, bounds.y);
    let max = min + vec2(bounds.w, bounds.h);
    let mut entry: f32 = 0.0;
    let mut exit: f32 = 1.0;
    for i in 0..2 {
        if travel[i] == 0.0 {
            if start[i] < min[i] || start[i] > max[i] {
                return None;
            }
            continue;
        }
        let t1 = (min[i] - start[i]) / travel[i];
        let t2 = (max[i] - start[i]) / travel[i];
        entry = entry.max(t1.min(t2));
        exit = exit.min(t1.max(t2));
        if entry > exit {
            return None;
        }
    }
    Some(entry)
}

pub(super) fn move_actor(cover: &[GroundCover], mut pos: Vec2, delta: Vec2) -> Vec2 {
    let desired = (pos + delta).clamp(ARENA_INSET, FIELD - ARENA_INSET);
    // Sweep each axis independently so a diagonal input slides along the face.
    for axis in 0..2 {
        let mut step = Vec2::ZERO;
        step[axis] = desired[axis] - pos[axis];
        if step[axis] == 0.0 {
            continue;
        }
        if let Some(hit) = first_hit(cover, pos, step, ACTOR_RADIUS) {
            step[axis] *= (hit - EDGE_GAP / step[axis].abs()).max(0.0);
        }
        pos += step;
    }
    pos
}

pub(super) struct Routes {
    distance: [u16; CELLS],
}

impl Routes {
    pub fn new(cover: &[GroundCover], pilots: impl Iterator<Item = Vec2>) -> Self {
        let mut distance = std::array::from_fn(|cell| {
            if cover
                .iter()
                .any(|obstacle| obstacle.expanded(ACTOR_RADIUS + 2.0).contains(point(cell)))
            {
                BLOCKED
            } else {
                UNREACHED
            }
        });
        let mut pending = VecDeque::new();
        for pilot in pilots {
            for cell in nearby(pilot) {
                if distance[cell] == UNREACHED
                    && first_hit(cover, pilot, point(cell) - pilot, ACTOR_RADIUS).is_none()
                {
                    distance[cell] = 0;
                    pending.push_back(cell);
                }
            }
        }
        while let Some(cell) = pending.pop_front() {
            let col = cell % COLUMNS;
            let row = cell / COLUMNS;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                if let Some(next) = map_cell(col as i32 + dx, row as i32 + dy) {
                    if distance[next] == UNREACHED {
                        distance[next] = distance[cell] + 1;
                        pending.push_back(next);
                    }
                }
            }
        }
        Self { distance }
    }

    pub fn next_offset(&self, cover: &[GroundCover], pos: Vec2) -> Vec2 {
        nearby(pos)
            .filter_map(|cell| {
                let offset = point(cell) - pos;
                let distance = self.distance[cell];
                (distance < BLOCKED
                    && offset.length_squared() > 1.0
                    && first_hit(cover, pos, offset, ACTOR_RADIUS).is_none())
                .then(|| (offset, f32::from(distance) * CELL + offset.length()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(Vec2::ZERO, |(offset, _)| offset)
    }
}

fn nearby(pos: Vec2) -> impl Iterator<Item = usize> {
    let grid = ((pos - ARENA_INSET) / CELL).round();
    (-1..=1).flat_map(move |dy| {
        (-1..=1).filter_map(move |dx| map_cell(grid.x as i32 + dx, grid.y as i32 + dy))
    })
}

fn map_cell(col: i32, row: i32) -> Option<usize> {
    ((0..COLUMNS as i32).contains(&col) && (0..ROWS as i32).contains(&row))
        .then(|| row as usize * COLUMNS + col as usize)
}

fn point(cell: usize) -> Vec2 {
    ARENA_INSET + vec2((cell % COLUMNS) as f32, (cell / COLUMNS) as f32) * CELL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::ground::{GroundPickup, GATES};

    #[test]
    fn layouts_vary_and_leave_clear_entrances_and_pickups() {
        let first = generate_layout(0);
        let mut varied = false;
        for seed in 1..=24 {
            let layout = generate_layout(seed);
            varied |= layout != first;
            assert_eq!(layout.len(), 8);
            let reserved = GATES.into_iter().chain([
                FIELD / 2.0,
                GroundPickup::Health.position(),
                GroundPickup::RapidFire.position(),
            ]);
            for position in reserved {
                assert!(layout
                    .iter()
                    .all(|cover| !cover.expanded(70.0).contains(position)));
            }
            for (index, cover) in layout.iter().enumerate() {
                let bounds = cover.expanded(45.0);
                assert!(layout[..index]
                    .iter()
                    .all(|other| !other.expanded(45.0).overlaps(&bounds)));
            }
            let routes = Routes::new(&layout, std::iter::once(FIELD / 2.0));
            for gate in GATES {
                assert_ne!(routes.next_offset(&layout, gate), Vec2::ZERO);
            }
        }
        assert!(varied);
    }
}

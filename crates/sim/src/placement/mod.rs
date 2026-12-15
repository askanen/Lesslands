#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod rules;

use lesslands_proto::packets::common::Vec3;
use lesslands_types::BlockPos;
use lesslands_world::{BlockStates, ItemId, ItemTable, PropertyValue, Region, Stack, StateId};

use crate::movement::Aabb;
use crate::movement::aabb::vec3;
use rules::{DOUBLE_PLANTS, LIQUIDS, REPLACEABLE, is_door, is_interactable, prop, with};
pub use rules::{Direction, Entry, Face, Kind, Table, Value};

pub const CLICK_SLACK: f32 = 0.01;
pub const STRIKE_MARGIN: f32 = 4.0;
pub const HOTBAR_SLOTS: i32 = 9;
pub const MAX_PLACED: usize = 3;

pub trait Blocks {
    fn block(&self, pos: BlockPos) -> Option<StateId>;
}

impl Blocks for Region {
    fn block(&self, pos: BlockPos) -> Option<StateId> {
        Region::block(self, pos)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Request {
    pub clicked: BlockPos,
    pub face: u8,
    pub click: Vec3,
    pub hotbar_slot: i32,
    pub hand: u8,
    pub held_network_id: i16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Actor {
    pub eye: Vec3,
    pub yaw: f32,
    pub sneaking: bool,
    pub creative: bool,
    pub reach: f32,
    pub held: Option<Stack>,
}

pub struct World<'a, B: Blocks + ?Sized> {
    pub blocks: &'a B,
    pub states: &'a BlockStates,
    pub table: &'a Table,
    pub items: &'a ItemTable,
    pub bodies: &'a [Aabb],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Malformed(&'static str),
    TooFar,
    FarTooFar,
    ClickedAir,
    NotLoaded,
    NotReplaceable,
    Obstructed,
    NeedsSupport,
    Desync,
    NoState,
    Unsupported(ItemId),
}

impl Refusal {
    pub const fn strikes(self) -> bool {
        matches!(self, Self::Malformed(_) | Self::FarTooFar)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub blocks: Vec<(BlockPos, StateId)>,
    pub item: ItemId,
    pub consume: bool,
}

impl Plan {
    pub fn main(&self) -> Option<(BlockPos, StateId)> {
        self.blocks.first().copied()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Place(Plan),
    Interact {
        pos: BlockPos,
        state: StateId,
    },
    Ignore,
    Refuse {
        refusal: Refusal,
        resend: Vec<BlockPos>,
    },
}

pub fn within_reach(eye: Vec3, pos: BlockPos, reach: f32) -> bool {
    let dx = f64::from(eye.x) - (f64::from(pos.x) + 0.5);
    let dy = f64::from(eye.y) - (f64::from(pos.y) + 0.5);
    let dz = f64::from(eye.z) - (f64::from(pos.z) + 0.5);
    let reach = f64::from(reach);
    dx * dx + dy * dy + dz * dz <= reach * reach
}

fn click_ok(click: Vec3) -> bool {
    [click.x, click.y, click.z]
        .iter()
        .all(|v| v.is_finite() && (-CLICK_SLACK..=1.0 + CLICK_SLACK).contains(v))
}

struct Ctx<'w, 'a, B: Blocks + ?Sized> {
    w: &'w World<'a, B>,
    actor: &'w Actor,
    req: &'w Request,
    face: Face,
    clicked_state: StateId,
}

impl<B: Blocks + ?Sized> Ctx<'_, '_, B> {
    fn name(&self, id: StateId) -> &str {
        self.w.states.state(id).map_or("", |s| &*s.name)
    }

    fn at(&self, pos: BlockPos) -> Result<StateId, Refusal> {
        self.w.blocks.block(pos).ok_or(Refusal::NotLoaded)
    }

    fn replaceable(&self, id: StateId) -> bool {
        REPLACEABLE.contains(&self.name(id))
    }

    fn solid(&self, pos: BlockPos) -> bool {
        self.w
            .blocks
            .block(pos)
            .is_some_and(|id| self.w.states.is_solid(id) && !self.replaceable(id))
    }

    fn side(&self, pos: BlockPos, face: Face) -> Result<BlockPos, Refusal> {
        face.offset(pos).ok_or(Refusal::NotLoaded)
    }

    fn first_replaceable(&self) -> Result<(BlockPos, Face), Refusal> {
        if self.replaceable(self.clicked_state) {
            return Ok((self.req.clicked, Face::Up));
        }
        let side = self.side(self.req.clicked, self.face)?;
        if self.replaceable(self.at(side)?) {
            Ok((side, self.face))
        } else {
            Err(Refusal::NotReplaceable)
        }
    }

    fn direction(&self) -> Direction {
        Direction::from_yaw(self.actor.yaw)
    }

    fn state(&self, base: StateId, overrides: &[(&str, Value)]) -> Result<StateId, Refusal> {
        with(self.w.states, base, overrides).ok_or(Refusal::NoState)
    }

    fn facing_all(&self, pos: BlockPos) -> Face {
        let eye = self.actor.eye;
        let near = (f64::from(eye.x).floor() - f64::from(pos.x)).abs() < 2.0
            && (f64::from(eye.z).floor() - f64::from(pos.z)).abs() < 2.0;
        if near {
            let y = f64::from(eye.y);
            let base = f64::from(pos.y);
            if y - base > 2.0 {
                return Face::Up;
            }
            if base - y > 0.0 {
                return Face::Down;
            }
        }
        self.direction().opposite().face()
    }

    fn top_half(&self, face: Face) -> bool {
        face == Face::Down || (self.req.click.y > 0.5 && face != Face::Up)
    }

    fn slab(&self, entry: Entry) -> Result<Vec<(BlockPos, StateId)>, Refusal> {
        let double = entry.double.ok_or(Refusal::NotReplaceable)?;
        let same = |id: StateId| self.name(id) == self.name(entry.base);
        let half = |id: StateId| prop(self.w.states, id, "minecraft:vertical_half").cloned();
        let top = PropertyValue::String("top".into());
        let merged = |id: StateId| -> Result<StateId, Refusal> {
            let is_top = half(id) == Some(top.clone());
            self.state(
                double,
                &[(
                    "minecraft:vertical_half",
                    Value::Text(if is_top { "top" } else { "bottom" }),
                )],
            )
        };
        let clicked = self.clicked_state;
        if same(clicked) {
            let is_top = half(clicked) == Some(top.clone());
            if (self.face == Face::Up && !is_top) || (self.face == Face::Down && is_top) {
                return Ok(vec![(self.req.clicked, merged(clicked)?)]);
            }
        }
        if !self.replaceable(clicked) {
            let side = self.side(self.req.clicked, self.face)?;
            let there = self.at(side)?;
            if same(there) {
                return Ok(vec![(side, merged(there)?)]);
            }
        }
        let (pos, face) = self.first_replaceable()?;
        let half = if self.top_half(face) { "top" } else { "bottom" };
        Ok(vec![(
            pos,
            self.state(
                entry.base,
                &[("minecraft:vertical_half", Value::Text(half))],
            )?,
        )])
    }

    fn torch(&self, entry: Entry) -> Result<Vec<(BlockPos, StateId)>, Refusal> {
        let (pos, mut face) = self.first_replaceable()?;
        if face == Face::Down {
            return Err(Refusal::NeedsSupport);
        }
        if !self.solid(self.side(pos, face.opposite())?) {
            let fallback = [Face::South, Face::West, Face::North, Face::East, Face::Down]
                .into_iter()
                .find(|f| f.offset(pos).is_some_and(|p| self.solid(p)))
                .ok_or(Refusal::NeedsSupport)?;
            face = fallback.opposite();
        }
        let facing = face.opposite();
        let value = if facing == Face::Down {
            "top"
        } else {
            facing.name()
        };
        Ok(vec![(
            pos,
            self.state(
                entry.base,
                &[("torch_facing_direction", Value::Text(value))],
            )?,
        )])
    }

    fn hinge_side(&self, pos: BlockPos) -> (u8, bool) {
        let mut solid = 0;
        let mut door = false;
        for p in [Some(pos), Face::Up.offset(pos)].into_iter().flatten() {
            let Some(id) = self.w.blocks.block(p) else {
                continue;
            };
            if is_door(self.name(id)) {
                door = true;
            } else if self.w.states.is_solid(id) && !self.replaceable(id) {
                solid += 1;
            }
        }
        (solid, door)
    }

    fn door(&self, entry: Entry) -> Result<Vec<(BlockPos, StateId)>, Refusal> {
        let (pos, face) = self.first_replaceable()?;
        if face != Face::Up {
            return Err(Refusal::NeedsSupport);
        }
        let upper = self.side(pos, Face::Up)?;
        if !self.replaceable(self.at(upper)?) {
            return Err(Refusal::NotReplaceable);
        }
        if !self.solid(self.side(pos, Face::Down)?) {
            return Err(Refusal::NeedsSupport);
        }
        let facing = self.direction();
        let (left_count, left_door) = self.hinge_side(self.side(pos, facing.rotate_left().face())?);
        let (right_count, right_door) =
            self.hinge_side(self.side(pos, facing.rotate_right().face())?);
        let right = (left_door && !right_door) || right_count > left_count;
        let cardinal = Value::Text(facing.rotate_right().name());
        let half = |top: bool| {
            self.state(
                entry.base,
                &[
                    ("minecraft:cardinal_direction", cardinal),
                    ("door_hinge_bit", Value::Bit(right)),
                    ("open_bit", Value::Bit(false)),
                    ("upper_block_bit", Value::Bit(top)),
                ],
            )
        };
        Ok(vec![(pos, half(false)?), (upper, half(true)?)])
    }

    fn blocks(&self, entry: Entry) -> Result<Vec<(BlockPos, StateId)>, Refusal> {
        let single = |overrides: &[(&str, Value)]| -> Result<Vec<(BlockPos, StateId)>, Refusal> {
            let (pos, _) = self.first_replaceable()?;
            Ok(vec![(pos, self.state(entry.base, overrides)?)])
        };
        match entry.kind {
            Kind::Plain => single(&[]),
            Kind::Leaves => single(&[
                ("persistent_bit", Value::Bit(true)),
                ("update_bit", Value::Bit(false)),
            ]),
            Kind::Pillar => {
                let (pos, face) = self.first_replaceable()?;
                Ok(vec![(
                    pos,
                    self.state(entry.base, &[("pillar_axis", Value::Text(face.axis()))])?,
                )])
            }
            Kind::Stairs => {
                let (pos, face) = self.first_replaceable()?;
                Ok(vec![(
                    pos,
                    self.state(
                        entry.base,
                        &[
                            ("weirdo_direction", Value::Int(self.direction().weirdo())),
                            ("upside_down_bit", Value::Bit(self.top_half(face))),
                            ("minecraft:corner", Value::Text("none")),
                        ],
                    )?,
                )])
            }
            Kind::Slab => self.slab(entry),
            Kind::Door => self.door(entry),
            Kind::Torch => self.torch(entry),
            Kind::FacingOut => single(&[(
                "minecraft:cardinal_direction",
                Value::Text(self.direction().opposite().name()),
            )]),
            Kind::FacingLeft => single(&[(
                "minecraft:cardinal_direction",
                Value::Text(self.direction().rotate_left().name()),
            )]),
            Kind::FacingAll => {
                let (pos, _) = self.first_replaceable()?;
                let face = self.facing_all(pos);
                let index = Face::ALL.iter().position(|f| *f == face).unwrap_or(0);
                Ok(vec![(
                    pos,
                    self.state(
                        entry.base,
                        &[
                            (
                                "facing_direction",
                                Value::Int(i32::try_from(index).unwrap_or(0)),
                            ),
                            ("open_bit", Value::Bit(false)),
                        ],
                    )?,
                )])
            }
        }
    }

    fn collision(&self, entry: Entry, pos: BlockPos, id: StateId) -> Option<Aabb> {
        if entry.kind == Kind::Torch || !self.w.states.is_solid(id) || self.replaceable(id) {
            return None;
        }
        let full = Aabb::block(pos);
        if entry.kind == Kind::Slab && self.name(id) == self.name(entry.base) {
            let mid = pos.y as f32 + 0.5;
            let top = prop(self.w.states, id, "minecraft:vertical_half")
                == Some(&PropertyValue::String("top".into()));
            return Some(if top {
                Aabb::new(vec3(full.min.x, mid, full.min.z), full.max)
            } else {
                Aabb::new(full.min, vec3(full.max.x, mid, full.max.z))
            });
        }
        Some(full)
    }

    fn companions(&self, placed: &mut Vec<(BlockPos, StateId)>) {
        let air = self.w.states.air();
        let mut extra = Vec::new();
        for &(pos, _) in placed.iter() {
            let Some(old) = self.w.blocks.block(pos) else {
                continue;
            };
            let name = self.name(old);
            if !DOUBLE_PLANTS.contains(&name) {
                continue;
            }
            let upper = matches!(
                prop(self.w.states, old, "upper_block_bit"),
                Some(PropertyValue::Byte(1))
            );
            let other = if upper { Face::Down } else { Face::Up }.offset(pos);
            if let Some(other) = other
                && self
                    .w
                    .blocks
                    .block(other)
                    .is_some_and(|o| self.name(o) == name)
                && !placed.iter().any(|(p, _)| *p == other)
            {
                extra.push((other, air));
            }
        }
        placed.extend(extra);
    }
}

pub fn resend(req: &Request) -> Vec<BlockPos> {
    let mut out = vec![req.clicked];
    if let Some(side) = Face::from_wire(req.face).and_then(|f| f.offset(req.clicked)) {
        out.push(side);
        if let Some(up) = Face::Up.offset(side) {
            out.push(up);
        }
    }
    out
}

fn refuse(req: &Request, refusal: Refusal) -> Decision {
    Decision::Refuse {
        refusal,
        resend: resend(req),
    }
}

fn check_reach(actor: &Actor, pos: BlockPos) -> Result<(), Refusal> {
    if within_reach(actor.eye, pos, actor.reach) {
        Ok(())
    } else if within_reach(actor.eye, pos, actor.reach + STRIKE_MARGIN) {
        Err(Refusal::TooFar)
    } else {
        Err(Refusal::FarTooFar)
    }
}

pub fn decide<B: Blocks + ?Sized>(w: &World<'_, B>, actor: &Actor, req: &Request) -> Decision {
    let Some(face) = Face::from_wire(req.face) else {
        return refuse(req, Refusal::Malformed("block face out of range"));
    };
    if !click_ok(req.click) {
        return refuse(req, Refusal::Malformed("click position out of the block"));
    }
    if req.hand > 1 {
        return refuse(req, Refusal::Malformed("hand out of range"));
    }
    if !(0..HOTBAR_SLOTS).contains(&req.hotbar_slot) {
        return refuse(req, Refusal::Malformed("hotbar slot out of range"));
    }
    let Some(clicked_state) = w.blocks.block(req.clicked) else {
        return refuse(req, Refusal::NotLoaded);
    };
    if let Err(r) = check_reach(actor, req.clicked) {
        return refuse(req, r);
    }
    let ctx = Ctx {
        w,
        actor,
        req,
        face,
        clicked_state,
    };
    let clicked_name = ctx.name(clicked_state);
    if clicked_state == w.states.air() || LIQUIDS.contains(&clicked_name) {
        return refuse(req, Refusal::ClickedAir);
    }
    if is_interactable(clicked_name) && (!actor.sneaking || actor.held.is_none()) {
        return Decision::Interact {
            pos: req.clicked,
            state: clicked_state,
        };
    }
    if req.hand != 0 {
        return Decision::Ignore;
    }
    let def = actor.held.and_then(|s| Some((s, w.items.get(s.item)?)));
    if def.map_or(0, |(_, d)| d.network_id) != req.held_network_id {
        return refuse(req, Refusal::Desync);
    }
    let Some((held, def)) = def else {
        return Decision::Ignore;
    };
    let Some(entry) = w.table.get(held.item) else {
        return if def.block.is_some() {
            refuse(req, Refusal::Unsupported(held.item))
        } else {
            Decision::Ignore
        };
    };
    let mut placed = match ctx.blocks(entry) {
        Ok(p) => p,
        Err(Refusal::NoState) => return refuse(req, Refusal::Unsupported(held.item)),
        Err(r) => return refuse(req, r),
    };
    for &(pos, id) in &placed {
        if let Err(r) = check_reach(actor, pos) {
            return refuse(req, r);
        }
        if let Some(shape) = ctx.collision(entry, pos, id)
            && w.bodies.iter().any(|b| b.intersects(&shape))
        {
            return refuse(req, Refusal::Obstructed);
        }
    }
    ctx.companions(&mut placed);
    if placed.len() > MAX_PLACED {
        return refuse(req, Refusal::NotReplaceable);
    }
    Decision::Place(Plan {
        blocks: placed,
        item: held.item,
        consume: !actor.creative,
    })
}

#[cfg(test)]
mod tests;

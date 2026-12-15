use super::aabb::Aabb;
use super::constants::{
    SNEAKING_HEIGHT, STANDING_HEIGHT, SWIM_AMOUNT_STEP, SWIM_WATER_GRACE_TICKS,
};
use super::fluid::{self, Contact};
use super::physics::{Body, Controls};
use super::world::{BlockQuery, FluidKind, intersects_any};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Immersion {
    pub water: Contact,
    pub lava: Contact,
}

fn fits<W: BlockQuery + ?Sized>(b: &Body, world: &W, height: f32) -> Option<bool> {
    let mut max = b.bounds.max;
    max.y = b.bounds.min.y + height;
    intersects_any(world, &Aabb::new(b.bounds.min, max)).map(|hit| !hit)
}

fn restore_upright<W: BlockQuery + ?Sized>(b: &mut Body, world: &W) -> Option<()> {
    if fits(b, world, STANDING_HEIGHT)? {
        b.sneaking = false;
        b.crawling = false;
    } else if fits(b, world, SNEAKING_HEIGHT)? {
        b.sneaking = true;
        b.crawling = false;
    } else {
        b.sneaking = false;
        b.crawling = true;
    }
    Some(())
}

fn swim_flags(b: &mut Body) {
    b.sneaking = false;
    b.crawling = false;
}

pub(super) fn apply_input<W: BlockQuery + ?Sized>(
    b: &mut Body,
    c: &Controls,
    world: &W,
) -> Option<bool> {
    let want_sneak = (c.sneak_down || c.sneak_start) && !c.sneak_stop;
    if c.sneak_start {
        b.sneaking = true;
    } else if c.sneak_stop {
        b.sneaking = !b.crawling && !fits(b, world, STANDING_HEIGHT)?;
    } else if b.crawling {
        b.sneaking = false;
    } else if c.sneak_down {
        b.sneaking = true;
    } else if b.sneaking {
        b.sneaking = !fits(b, world, STANDING_HEIGHT)?;
    }
    if c.crawl_start {
        if !fits(b, world, STANDING_HEIGHT)? {
            b.crawling = true;
            b.sneaking = false;
        }
    } else if c.crawl_stop {
        let target = if want_sneak {
            SNEAKING_HEIGHT
        } else {
            STANDING_HEIGHT
        };
        if fits(b, world, target)? {
            b.crawling = false;
            b.sneaking = want_sneak;
        } else {
            b.crawling = true;
        }
    }
    let was_swimming = b.swimming;
    let stopped = was_swimming && c.swim_stop;
    if c.swim_stop {
        b.swimming = false;
        restore_upright(b, world)?;
    } else if c.swim_start {
        b.swimming = true;
        if b.swim_pose() || fits(b, world, STANDING_HEIGHT)? {
            swim_flags(b);
        }
    }
    let step = if was_swimming {
        SWIM_AMOUNT_STEP
    } else {
        -SWIM_AMOUNT_STEP
    };
    let amount = b.swim_amount + step;
    b.swim_amount = if amount < 0.0 { 0.0 } else { amount.min(1.0) };
    b.fit_height();
    Some(stopped)
}

pub(super) fn observe<W: BlockQuery + ?Sized>(b: &mut Body, world: &W) -> Option<Immersion> {
    let was_swim_pose = b.swim_pose();
    b.swim_grace = b.swim_grace.min(SWIM_WATER_GRACE_TICKS);
    let water = fluid::touching(world, &b.bounds, FluidKind::Water)?;
    let lava = fluid::touching(world, &b.bounds, FluidKind::Lava)?;
    b.in_water = water.touching;
    if was_swim_pose && !b.swim_pose() {
        restore_upright(b, world)?;
    }
    if water.touching && b.swimming {
        b.swim_grace = SWIM_WATER_GRACE_TICKS;
        swim_flags(b);
    }
    b.fit_height();
    Some(Immersion { water, lava })
}

pub(super) fn settle<W: BlockQuery + ?Sized>(
    b: &mut Body,
    in_water: bool,
    world: &W,
) -> Option<()> {
    let had_swim_pose = b.swim_pose();
    b.swim_grace = if in_water {
        SWIM_WATER_GRACE_TICKS
    } else {
        b.swim_grace.saturating_sub(1)
    };
    if had_swim_pose && !b.swim_pose() {
        restore_upright(b, world)?;
    }
    b.fit_height();
    Some(())
}

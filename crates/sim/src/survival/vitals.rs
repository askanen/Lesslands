use lesslands_world::chunk::MIN_Y;

use super::Difficulty;
use super::fall::fall_damage;
use super::hunger::{HURT_EXHAUSTION, Hunger, REGEN_EXHAUSTION};

pub const MAX_HEALTH: f32 = 20.0;
pub const MAX_ABSORPTION: f32 = 16.0;
pub const INVULNERABILITY_TICKS: u64 = 10;
pub const VOID_DEPTH: i32 = 16;
pub const VOID_DAMAGE: f32 = 4.0;
pub const VOID_INTERVAL: u32 = 10;
pub const SATURATED_REGEN_INTERVAL: u32 = 10;
pub const REGEN_INTERVAL: u32 = 80;
pub const STARVATION_INTERVAL: u32 = 80;
pub const STARVATION_DAMAGE: f32 = 1.0;
pub const PEACEFUL_FOOD_INTERVAL: u32 = 10;
pub const PEACEFUL_REGEN_INTERVAL: u32 = 20;
pub const HIGH_FALL_BLOCKS: u16 = 5;

pub fn void_level() -> f32 {
    (MIN_Y - VOID_DEPTH) as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageSource {
    Fall { blocks: u16 },
    Void,
    Starvation,
    Drowning,
    Attack { attacker: u64 },
}

impl DamageSource {
    pub fn fall(distance: f32) -> Self {
        let blocks = if distance.is_finite() {
            distance.clamp(0.0, f32::from(u16::MAX)) as u16
        } else {
            u16::MAX
        };
        Self::Fall { blocks }
    }

    pub const fn bypasses_invulnerability(self) -> bool {
        matches!(self, Self::Void)
    }

    pub const fn hurts_creative(self) -> bool {
        matches!(self, Self::Void)
    }

    pub const fn exhaustion(self) -> f32 {
        match self {
            Self::Attack { .. } => HURT_EXHAUSTION,
            _ => 0.0,
        }
    }

    pub const fn knockback(self) -> Option<u64> {
        match self {
            Self::Attack { attacker } => Some(attacker),
            _ => None,
        }
    }

    pub fn death_message(self, name: &str) -> String {
        match self {
            Self::Fall { blocks } if blocks > HIGH_FALL_BLOCKS => {
                format!("{name} fell from a high place")
            }
            Self::Fall { .. } => format!("{name} hit the ground too hard"),
            Self::Void => format!("{name} fell out of the world"),
            Self::Starvation => format!("{name} starved to death"),
            Self::Drowning => format!("{name} drowned"),
            Self::Attack { .. } => format!("{name} was slain"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Damage {
    pub source: DamageSource,
    pub dealt: f32,
    pub killed: bool,
    pub knockback: Option<u64>,
}

impl Damage {
    const fn none(source: DamageSource) -> Self {
        Self {
            source,
            dealt: 0.0,
            killed: false,
            knockback: None,
        }
    }

    pub fn hurt(&self) -> bool {
        self.dealt > 0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Life {
    Alive,
    Dead { since: u64, cause: DamageSource },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifeError {
    AlreadyAlive,
    Dead,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub health: f32,
    pub absorption: f32,
    pub food: u8,
    pub saturation: f32,
    pub exhaustion: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vitals {
    health: f32,
    absorption: f32,
    hunger: Hunger,
    life: Life,
    creative: bool,
    invulnerable_until: u64,
    last_damage: f32,
    food_timer: u32,
    void_timer: u32,
}

impl Vitals {
    pub fn new(creative: bool) -> Self {
        Self {
            health: MAX_HEALTH,
            absorption: 0.0,
            hunger: Hunger::default(),
            life: Life::Alive,
            creative,
            invulnerable_until: 0,
            last_damage: 0.0,
            food_timer: 0,
            void_timer: 0,
        }
    }

    pub fn restored(stats: Stats, creative: bool) -> Self {
        let health = if stats.health.is_finite() && stats.health > 0.0 {
            stats.health.min(MAX_HEALTH)
        } else {
            MAX_HEALTH
        };
        let absorption = if stats.absorption.is_finite() {
            stats.absorption.clamp(0.0, MAX_ABSORPTION)
        } else {
            0.0
        };
        Self {
            health,
            absorption,
            hunger: Hunger::restored(stats.food, stats.saturation, stats.exhaustion),
            ..Self::new(creative)
        }
    }

    pub fn health(&self) -> f32 {
        self.health
    }

    pub fn hunger(&self) -> &Hunger {
        &self.hunger
    }

    pub fn life(&self) -> Life {
        self.life
    }

    pub fn is_alive(&self) -> bool {
        self.life == Life::Alive
    }

    pub fn creative(&self) -> bool {
        self.creative
    }

    pub fn set_creative(&mut self, creative: bool) {
        self.creative = creative;
    }

    pub fn stats(&self) -> Stats {
        Stats {
            health: self.health,
            absorption: self.absorption,
            food: self.hunger.food(),
            saturation: self.hunger.saturation(),
            exhaustion: self.hunger.exhaustion(),
        }
    }

    pub fn set_absorption(&mut self, amount: f32) {
        if amount.is_finite() && self.is_alive() {
            self.absorption = amount.clamp(0.0, MAX_ABSORPTION);
        }
    }

    pub fn damage(&mut self, source: DamageSource, amount: f32, tick: u64) -> Damage {
        if !self.is_alive()
            || !amount.is_finite()
            || amount <= 0.0
            || (self.creative && !source.hurts_creative())
        {
            return Damage::none(source);
        }
        let amount = amount.min(f32::MAX / 2.0);
        let invulnerable = tick < self.invulnerable_until && !source.bypasses_invulnerability();
        let mut left = if invulnerable {
            let excess = amount - self.last_damage;
            if excess <= 0.0 {
                return Damage::none(source);
            }
            self.last_damage = amount;
            excess
        } else {
            self.last_damage = amount;
            self.invulnerable_until = tick.saturating_add(INVULNERABILITY_TICKS);
            amount
        };
        let absorbed = left.min(self.absorption);
        self.absorption -= absorbed;
        left -= absorbed;
        let before = self.health;
        self.health = (self.health - left).clamp(0.0, MAX_HEALTH);
        let dealt = absorbed + (before - self.health);
        if !self.creative {
            self.hunger.exhaust(source.exhaustion());
        }
        let killed = self.health <= 0.0;
        if killed {
            self.health = 0.0;
            self.absorption = 0.0;
            self.life = Life::Dead {
                since: tick,
                cause: source,
            };
            self.food_timer = 0;
            self.void_timer = 0;
        }
        Damage {
            source,
            dealt,
            killed,
            knockback: source.knockback(),
        }
    }

    pub fn fall(&mut self, distance: f32, tick: u64) -> Damage {
        self.damage(DamageSource::fall(distance), fall_damage(distance), tick)
    }

    pub fn heal(&mut self, amount: f32) -> f32 {
        if !self.is_alive() || !amount.is_finite() || amount <= 0.0 {
            return 0.0;
        }
        let before = self.health;
        self.health = (self.health + amount).clamp(0.0, MAX_HEALTH);
        self.health - before
    }

    pub fn exhaust(&mut self, points: f32, difficulty: Difficulty) {
        if self.is_alive() && !self.creative && difficulty != Difficulty::Peaceful {
            self.hunger.exhaust(points);
        }
    }

    pub fn eat(&mut self, food_points: u32, saturation: f32) -> Result<(), LifeError> {
        if !self.is_alive() {
            return Err(LifeError::Dead);
        }
        self.hunger.eat(food_points, saturation);
        Ok(())
    }

    pub fn may_act(&self) -> Result<(), LifeError> {
        if self.is_alive() {
            Ok(())
        } else {
            Err(LifeError::Dead)
        }
    }

    pub fn respawn(&mut self) -> Result<(), LifeError> {
        if self.is_alive() {
            return Err(LifeError::AlreadyAlive);
        }
        *self = Self::new(self.creative);
        Ok(())
    }

    pub fn tick(&mut self, tick: u64, difficulty: Difficulty, feet_y: f32) -> Vec<Damage> {
        let mut out = Vec::new();
        if !self.is_alive() {
            return out;
        }
        if feet_y < void_level() || feet_y.is_nan() {
            if self.void_timer == 0 {
                out.push(self.damage(DamageSource::Void, VOID_DAMAGE, tick));
            }
            self.void_timer = (self.void_timer + 1) % VOID_INTERVAL;
        } else {
            self.void_timer = 0;
        }
        if self.is_alive()
            && !self.creative
            && let Some(damage) = self.tick_food(tick, difficulty)
        {
            out.push(damage);
        }
        out
    }

    fn tick_food(&mut self, tick: u64, difficulty: Difficulty) -> Option<Damage> {
        if difficulty == Difficulty::Peaceful {
            self.food_timer = self.food_timer.saturating_add(1);
            if self.food_timer.is_multiple_of(PEACEFUL_FOOD_INTERVAL) {
                self.hunger.refill();
            }
            if self.food_timer >= PEACEFUL_REGEN_INTERVAL {
                self.food_timer = 0;
                self.heal(1.0);
            }
            return None;
        }
        let hurt = self.health < MAX_HEALTH;
        let interval = if self.hunger.saturated() && hurt {
            SATURATED_REGEN_INTERVAL
        } else if self.hunger.can_regenerate() && hurt {
            REGEN_INTERVAL
        } else if self.hunger.starving() {
            STARVATION_INTERVAL
        } else {
            self.food_timer = 0;
            return None;
        };
        self.food_timer = self.food_timer.saturating_add(1);
        if self.food_timer < interval {
            return None;
        }
        self.food_timer = 0;
        if self.hunger.starving() {
            if self.health > difficulty.starvation_floor() {
                return Some(self.damage(DamageSource::Starvation, STARVATION_DAMAGE, tick));
            }
            return None;
        }
        if self.heal(1.0) > 0.0 {
            self.hunger.exhaust(REGEN_EXHAUSTION);
        }
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn starve(v: &mut Vitals) {
        for _ in 0..30 {
            v.exhaust(4.0, Difficulty::Hard);
        }
    }

    #[test]
    fn invulnerability_keeps_only_the_excess() {
        let mut v = Vitals::new(false);
        let first = v.damage(DamageSource::fall(6.0), 3.0, 100);
        assert_eq!((first.dealt, v.health()), (3.0, 17.0));
        assert!(!v.damage(DamageSource::Starvation, 2.0, 105).hurt());
        let more = v.damage(DamageSource::fall(9.0), 5.0, 106);
        assert_eq!((more.dealt, v.health()), (2.0, 15.0));
        let later = v.damage(DamageSource::Starvation, 1.0, 116);
        assert_eq!((later.dealt, v.health()), (1.0, 14.0));
        let void = v.damage(DamageSource::Void, 4.0, 117);
        assert_eq!((void.dealt, v.health()), (4.0, 10.0));
    }

    #[test]
    fn absorption_takes_damage_first() {
        let mut v = Vitals::new(false);
        v.set_absorption(4.0);
        let d = v.damage(DamageSource::Starvation, 6.0, 0);
        assert_eq!(
            (d.dealt, v.health(), v.stats().absorption),
            (6.0, 18.0, 0.0)
        );
    }

    #[test]
    fn creative_players_only_fear_the_void() {
        let mut v = Vitals::new(true);
        assert!(!v.fall(30.0, 0).hurt());
        assert!(!v.damage(DamageSource::Starvation, 1.0, 0).hurt());
        assert!(v.damage(DamageSource::Void, 4.0, 0).hurt());
        v.exhaust(100.0, Difficulty::Hard);
        assert_eq!(v.hunger().food(), 20);
    }

    #[test]
    fn death_then_respawn() {
        let mut v = Vitals::new(false);
        assert_eq!(v.respawn(), Err(LifeError::AlreadyAlive));
        let d = v.fall(40.0, 7);
        assert!(d.killed);
        assert_eq!(d.dealt, 20.0);
        assert_eq!(
            v.life(),
            Life::Dead {
                since: 7,
                cause: DamageSource::Fall { blocks: 40 }
            }
        );
        assert_eq!(v.may_act(), Err(LifeError::Dead));
        assert_eq!(v.eat(4, 2.0), Err(LifeError::Dead));
        assert_eq!(v.heal(5.0), 0.0);
        assert!(!v.damage(DamageSource::Void, 4.0, 100).hurt());
        assert!(v.tick(100, Difficulty::Hard, -500.0).is_empty());
        v.exhaust(30.0, Difficulty::Hard);
        assert_eq!(v.respawn(), Ok(()));
        assert_eq!(v.stats(), Vitals::new(false).stats());
        assert_eq!(v.may_act(), Ok(()));
        assert_eq!(v.respawn(), Err(LifeError::AlreadyAlive));
    }

    #[test]
    fn death_messages_name_the_cause() {
        assert_eq!(
            DamageSource::fall(10.0).death_message("Steve"),
            "Steve fell from a high place"
        );
        assert_eq!(
            DamageSource::fall(4.0).death_message("Steve"),
            "Steve hit the ground too hard"
        );
        assert_eq!(
            DamageSource::Void.death_message("Alex"),
            "Alex fell out of the world"
        );
        assert_eq!(
            DamageSource::Starvation.death_message("Alex"),
            "Alex starved to death"
        );
        assert_eq!(DamageSource::Drowning.death_message("Alex"), "Alex drowned");
        assert!(!DamageSource::Drowning.hurts_creative());
        assert!(!DamageSource::Drowning.bypasses_invulnerability());
    }

    #[test]
    fn the_void_hits_every_half_second() {
        let mut v = Vitals::new(false);
        let mut hits = Vec::new();
        for t in 0..200u64 {
            for d in v.tick(t, Difficulty::Normal, -81.0) {
                if d.hurt() {
                    hits.push(t);
                }
                if d.killed {
                    assert_eq!(d.source, DamageSource::Void);
                }
            }
        }
        assert_eq!(hits.first(), Some(&0));
        assert!(
            hits.iter()
                .zip(hits.iter().skip(1))
                .all(|(a, b)| b - a == 10),
            "{hits:?}"
        );
        assert!(hits.len() >= 5);
        assert!(!v.is_alive());
        let mut v = Vitals::new(false);
        assert!(v.tick(0, Difficulty::Normal, void_level()).is_empty());
        assert_eq!(void_level(), -80.0);
    }

    #[test]
    fn starvation_stops_at_the_difficulty_floor() {
        for (difficulty, floor) in [
            (Difficulty::Easy, 10.0),
            (Difficulty::Normal, 1.0),
            (Difficulty::Hard, 0.0),
        ] {
            let mut v = Vitals::new(false);
            starve(&mut v);
            assert!(v.hunger().starving());
            for t in 0..80 * 25 {
                let _ = v.tick(t, difficulty, 0.0);
            }
            assert_eq!(v.health(), floor, "{difficulty:?}");
            assert_eq!(v.is_alive(), floor > 0.0);
        }
    }

    #[test]
    fn peaceful_refills_and_heals_without_hunger() {
        let mut v = Vitals::new(false);
        starve(&mut v);
        let _ = v.damage(DamageSource::Starvation, 10.0, 0);
        v.exhaust(4.0 * 25.0, Difficulty::Peaceful);
        assert_eq!(v.hunger().food(), 0);
        for t in 0..200 {
            let _ = v.tick(t, Difficulty::Peaceful, 0.0);
        }
        assert_eq!(v.hunger().food(), 20);
        assert_eq!(v.health(), 20.0);
    }
}

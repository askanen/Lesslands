pub const MAX_FOOD: u8 = 20;
pub const START_SATURATION: f32 = 5.0;
pub const EXHAUSTION_PER_POINT: f32 = 4.0;
pub const MAX_EXHAUSTION: f32 = 40.0;
pub const SPRINT_EXHAUSTION_PER_BLOCK: f32 = 0.1;
pub const JUMP_EXHAUSTION: f32 = 0.05;
pub const SPRINT_JUMP_EXHAUSTION: f32 = 0.2;
pub const BREAK_EXHAUSTION: f32 = 0.005;
pub const REGEN_EXHAUSTION: f32 = 6.0;
pub const HURT_EXHAUSTION: f32 = 0.1;
pub const REGEN_FOOD: u8 = 18;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hunger {
    food: u8,
    saturation: f32,
    exhaustion: f32,
}

impl Default for Hunger {
    fn default() -> Self {
        Self {
            food: MAX_FOOD,
            saturation: START_SATURATION,
            exhaustion: 0.0,
        }
    }
}

impl Hunger {
    pub fn restored(food: u8, saturation: f32, exhaustion: f32) -> Self {
        let food = food.min(MAX_FOOD);
        let saturation = if saturation.is_finite() {
            saturation.clamp(0.0, f32::from(food))
        } else {
            0.0
        };
        let exhaustion = if (0.0..EXHAUSTION_PER_POINT).contains(&exhaustion) {
            exhaustion
        } else {
            0.0
        };
        Self {
            food,
            saturation,
            exhaustion,
        }
    }

    pub fn food(&self) -> u8 {
        self.food
    }

    pub fn saturation(&self) -> f32 {
        self.saturation
    }

    pub fn exhaustion(&self) -> f32 {
        self.exhaustion
    }

    pub fn exhaust(&mut self, points: f32) {
        if !(points.is_finite() && points > 0.0) {
            return;
        }
        self.exhaustion = (self.exhaustion + points).min(MAX_EXHAUSTION);
        while self.exhaustion >= EXHAUSTION_PER_POINT {
            self.exhaustion -= EXHAUSTION_PER_POINT;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
            } else {
                self.food = self.food.saturating_sub(1);
            }
        }
    }

    pub fn eat(&mut self, food_points: u32, saturation: f32) {
        let gained = u8::try_from(food_points.min(u32::from(MAX_FOOD))).unwrap_or(MAX_FOOD);
        self.food = self.food.saturating_add(gained).min(MAX_FOOD);
        let added = if saturation.is_finite() && saturation > 0.0 {
            saturation
        } else {
            0.0
        };
        self.saturation = (self.saturation + added).clamp(0.0, f32::from(self.food));
    }

    pub fn refill(&mut self) {
        self.food = self.food.saturating_add(1).min(MAX_FOOD);
    }

    pub fn saturated(&self) -> bool {
        self.food == MAX_FOOD && self.saturation > 0.0
    }

    pub fn can_regenerate(&self) -> bool {
        self.food >= REGEN_FOOD
    }

    pub fn starving(&self) -> bool {
        self.food == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhaustion_drains_saturation_then_food() {
        let mut h = Hunger::default();
        h.exhaust(4.0 * 5.0);
        assert_eq!((h.food(), h.saturation()), (20, 0.0));
        h.exhaust(1000.0);
        assert_eq!(h.food(), 10);
        h.eat(10, 0.0);
        h.exhaust(3.9);
        assert_eq!(h.food(), 20);
        h.exhaust(0.1);
        assert_eq!(h.food(), 19);
        assert!(h.exhaustion() < 1e-5);
        for _ in 0..100 {
            h.exhaust(MAX_EXHAUSTION);
        }
        assert_eq!(h.food(), 0);
        assert!(h.starving());
        h.exhaust(f32::NAN);
        h.exhaust(-3.0);
        h.exhaust(f32::INFINITY);
        assert!(h.exhaustion() < EXHAUSTION_PER_POINT);
    }

    #[test]
    fn eating_caps_food_and_saturation() {
        let mut h = Hunger::default();
        for _ in 0..15 {
            h.exhaust(4.0);
        }
        assert_eq!((h.food(), h.saturation()), (10, 0.0));
        h.eat(4, 9.6);
        assert_eq!((h.food(), h.saturation()), (14, 9.6));
        h.eat(u32::MAX, 100.0);
        assert_eq!((h.food(), h.saturation()), (20, 20.0));
        h.eat(1, f32::NAN);
        assert_eq!(h.saturation(), 20.0);
        assert!(h.saturated());
    }
}

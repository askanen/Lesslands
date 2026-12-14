use lesslands_world::Chunk;
use lesslands_world::chunk::{MAX_Y, MIN_Y};

use super::{CLIMATE, Climate, Features};
use crate::decorate::Heightmap;

pub const SNOW_TEMPERATURE: f32 = 0.15;

impl Features {
    pub fn temperature(&self, climate: &Climate, x: i32, y: i32, z: i32) -> f32 {
        let (fx, fz) = (f64::from(x), f64::from(z));
        let mut t = climate.temperature;
        if climate.frozen {
            let d = self.frozen.sample(fx * 0.05, 0.0, fz * 0.05) * 7.0
                + self.info.sample(fx * 0.2, 0.0, fz * 0.2);
            if d < 0.3 && self.info.sample(fx * 0.09, 0.0, fz * 0.09) < 0.8 {
                t = 0.2;
            }
        }
        if y > 80 {
            let g = (self.temperature.sample(fx / 8.0, 0.0, fz / 8.0) * 8.0) as f32;
            t - (g + y as f32 - 80.0) * 0.05 / 40.0
        } else {
            t
        }
    }

    fn top(&self, chunk: &Chunk, x: u8, z: u8) -> i32 {
        let traits = &self.traits;
        let mut y = chunk.highest_block(x, z).unwrap_or(MIN_Y - 1);
        while y >= MIN_Y {
            if chunk
                .block(x, y, z)
                .is_some_and(|s| traits.counts(s, Heightmap::MotionBlocking))
            {
                return y + 1;
            }
            y -= 1;
        }
        MIN_Y
    }

    pub fn freeze(&self, chunk: &mut Chunk) {
        let pos = chunk.pos();
        let traits = &self.traits;
        let cannot = super::data::CANNOT_SUPPORT_SNOW.mask();
        let support =
            super::data::SUPPORT_OVERRIDE_SNOW.mask() | self.masks.motion | self.masks.leaves;
        for x in 0..16u8 {
            for z in 0..16u8 {
                let y = self.top(chunk, x, z);
                if !(MIN_Y + 1..=MAX_Y).contains(&y) {
                    continue;
                }
                let Some(climate) = chunk
                    .biome(x, y, z)
                    .and_then(|id| self.biome_index(id))
                    .and_then(|b| CLIMATE.get(b))
                else {
                    continue;
                };
                let (wx, wz) = (pos.x * 16 + i32::from(x), pos.z * 16 + i32::from(z));
                if self.temperature(climate, wx, y, wz) >= SNOW_TEMPERATURE {
                    continue;
                }
                if chunk.block(x, y - 1, z) == Some(self.special.water) {
                    let _ = chunk.set_block(x, y - 1, z, self.special.ice);
                }
                let here = chunk.block(x, y, z);
                let under = chunk.block(x, y - 1, z);
                if here == Some(self.special.air)
                    && under.is_some_and(|s| traits.has(s, support) && !traits.has(s, cannot))
                {
                    let _ = chunk.set_block(x, y, z, self.special.snow);
                }
            }
        }
    }
}

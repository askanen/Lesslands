use lesslands_types::ChunkPos;
use lesslands_world::chunk::MIN_Y;
use lesslands_world::{BlockStates, Chunk, FlatGenerator, StateId};

use crate::decorate::{
    Area, Classes, Heightmap, Logs, Rule, Snapshot, Traits, View, WriteLog, merge,
};
use crate::generator::{GenerateError, Generator};
use crate::pipeline::{self, Staged};

const MARKS: [&str; 4] = [
    "minecraft:glass",
    "minecraft:gold_block",
    "minecraft:oak_planks",
    "minecraft:stone",
];

pub struct Spill {
    flat: FlatGenerator,
    marks: Vec<StateId>,
    traits: Traits,
    broken: Option<ChunkPos>,
}

pub fn mix(pos: ChunkPos, salt: u64) -> u64 {
    let mut z = (u64::from(pos.x as u32) << 32 | u64::from(pos.z as u32))
        .wrapping_add(salt.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Spill {
    pub fn new(states: &BlockStates) -> Option<Self> {
        let flat = FlatGenerator::vanilla(states).ok()?;
        let marks: Vec<StateId> = MARKS
            .iter()
            .filter_map(|n| states.default_state(n))
            .collect();
        let tags: [(&str, &[&str]); 2] = [("air", &["minecraft:air"]), ("marks", &MARKS)];
        let traits = Traits::new(states, &tags)
            .with_classes(Classes {
                air: 1,
                motion: 2,
                fluid: 0,
                leaves: 0,
                protected: 0,
            })
            .with_rules(vec![1, 2]);
        (marks.len() == MARKS.len()).then_some(Self {
            flat,
            marks,
            traits,
            broken: None,
        })
    }

    pub fn breaking_at(mut self, pos: ChunkPos) -> Self {
        self.broken = Some(pos);
        self
    }

    pub fn traits(&self) -> &Traits {
        &self.traits
    }

    fn mark(&self, h: u64) -> Result<StateId, GenerateError> {
        self.marks
            .get((h % self.marks.len() as u64) as usize)
            .copied()
            .ok_or(GenerateError::Failed("no marks"))
    }

    pub fn spill(&self, view: &mut View<'_>) -> Result<(), GenerateError> {
        let pos = view.center();
        let count = mix(pos, 1) % 40;
        for i in 0..count {
            let h = mix(pos, 100 + i);
            let x = pos.x * 16 - 16 + ((h % 12) * 4) as i32;
            let z = pos.z * 16 - 16 + (((h >> 4) % 12) * 4) as i32;
            let state = self.mark(h >> 12)?;
            view.begin_step((h >> 16) as u8 % 3);
            let rule = match (h >> 20) % 4 {
                0 => Rule::Always,
                1 => Rule::Class(0),
                2 => Rule::Class(1),
                _ => match view.get(x, MIN_Y + 6, z) {
                    Some(current) => Rule::Exact(current),
                    None => Rule::Always,
                },
            };
            let y = if (h >> 24).is_multiple_of(3) {
                view.height(Heightmap::WorldSurface, x, z)
                    .unwrap_or(MIN_Y + 6)
                    .min(MIN_Y + 12)
            } else {
                MIN_Y + 4 + ((h >> 28) % 4) as i32
            };
            view.set(x, y, z, state, rule);
        }
        Ok(())
    }
}

impl Staged for Spill {
    fn terrain(&self, pos: ChunkPos) -> Result<Snapshot, GenerateError> {
        if self.broken == Some(pos) {
            return Err(GenerateError::Failed("broken terrain"));
        }
        let mut chunk = self.flat.generate(pos);
        let h = mix(pos, 7);
        let state = self.mark(h >> 40)?;
        chunk
            .set_block((h & 15) as u8, MIN_Y + 5, ((h >> 4) & 15) as u8, state)
            .map_err(|_| GenerateError::Failed("mark"))?;
        Ok(Snapshot::new(chunk))
    }

    fn decorate(&self, pos: ChunkPos, area: &Area) -> Result<WriteLog, GenerateError> {
        let mut view = View::new(area, &self.traits);
        if view.center() != pos {
            return Err(GenerateError::WrongPosition);
        }
        self.spill(&mut view)?;
        view.into_log()
            .ok_or(GenerateError::Failed("too many writes"))
    }

    fn finish(
        &self,
        _pos: ChunkPos,
        terrain: &Snapshot,
        logs: &Logs,
    ) -> Result<Chunk, GenerateError> {
        Ok(merge(terrain, logs, &self.traits))
    }
}

impl Generator for Spill {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        pipeline::alone(self, pos)
    }

    fn staged(&self) -> Option<&dyn Staged> {
        Some(self)
    }
}

use std::fmt;

use lesslands_types::{BlockPos, ChunkPos};

use crate::block_states::{BlockStates, PropertyValue, StateId};
use crate::chunk::{BiomeId, Chunk, MAX_Y, MIN_Y, PLAINS};

pub const MAX_LAYERS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    pub state: StateId,
    pub thickness: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlatError {
    TooManyLayers(usize),
    TooThick(u32),
    UnknownState(StateId),
    MissingVanillaBlock(&'static str),
}

impl fmt::Display for FlatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyLayers(n) => write!(f, "{n} layers exceed {MAX_LAYERS}"),
            Self::TooThick(n) => write!(f, "{n} blocks of layers exceed the world height"),
            Self::UnknownState(id) => write!(f, "unknown block state {}", id.get()),
            Self::MissingVanillaBlock(name) => write!(f, "block data lacks {name}"),
        }
    }
}

impl std::error::Error for FlatError {}

#[derive(Debug, Clone)]
pub struct FlatGenerator {
    template: Chunk,
    height: i32,
}

impl FlatGenerator {
    pub fn new(states: &BlockStates, layers: &[Layer], biome: BiomeId) -> Result<Self, FlatError> {
        if layers.len() > MAX_LAYERS {
            return Err(FlatError::TooManyLayers(layers.len()));
        }
        let total: u32 = layers.iter().map(|l| u32::from(l.thickness)).sum();
        let world_height = (MAX_Y - MIN_Y + 1) as u32;
        if total > world_height {
            return Err(FlatError::TooThick(total));
        }
        let mut template = Chunk::new(ChunkPos::default(), states.air(), biome);
        let mut y = MIN_Y;
        for layer in layers {
            if states.state(layer.state).is_none() {
                return Err(FlatError::UnknownState(layer.state));
            }
            for _ in 0..layer.thickness {
                let section = crate::chunk::section_of(y)
                    .and_then(|s| template.section_mut(s))
                    .ok_or(FlatError::TooThick(total))?;
                section.blocks.fill_layer((y & 15) as u8, layer.state);
                y += 1;
            }
        }
        Ok(Self {
            template,
            height: y,
        })
    }

    pub fn vanilla(states: &BlockStates) -> Result<Self, FlatError> {
        let bedrock = states
            .find(
                "minecraft:bedrock",
                &[("infiniburn_bit", PropertyValue::Byte(0))],
            )
            .ok_or(FlatError::MissingVanillaBlock("minecraft:bedrock"))?;
        let dirt = states
            .find("minecraft:dirt", &[])
            .ok_or(FlatError::MissingVanillaBlock("minecraft:dirt"))?;
        let grass = states
            .find("minecraft:grass_block", &[])
            .ok_or(FlatError::MissingVanillaBlock("minecraft:grass_block"))?;
        Self::new(
            states,
            &[
                Layer {
                    state: bedrock,
                    thickness: 1,
                },
                Layer {
                    state: dirt,
                    thickness: 2,
                },
                Layer {
                    state: grass,
                    thickness: 1,
                },
            ],
            PLAINS,
        )
    }

    pub fn generate(&self, pos: ChunkPos) -> Chunk {
        let mut chunk = self.template.clone();
        chunk.set_pos(pos);
        chunk
    }

    pub fn spawn(&self) -> BlockPos {
        BlockPos::new(0, self.height, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn vanilla_flat_layers() -> TestResult {
        let states = BlockStates::vanilla()?;
        let generator = FlatGenerator::vanilla(&states)?;
        let chunk = generator.generate(ChunkPos::new(-3, 7));
        assert_eq!(chunk.pos(), ChunkPos::new(-3, 7));
        let name = |y| {
            chunk
                .block(5, y, 9)
                .and_then(|id| states.state(id))
                .map(|s| s.name.to_string())
        };
        assert_eq!(name(-64).as_deref(), Some("minecraft:bedrock"));
        assert_eq!(name(-63).as_deref(), Some("minecraft:dirt"));
        assert_eq!(name(-62).as_deref(), Some("minecraft:dirt"));
        assert_eq!(name(-61).as_deref(), Some("minecraft:grass_block"));
        assert_eq!(name(-60).as_deref(), Some("minecraft:air"));
        assert_eq!(chunk.filled_sections(), 1);
        assert_eq!(generator.spawn(), BlockPos::new(0, -60, 0));
        assert_eq!(generator.generate(ChunkPos::new(-3, 7)), chunk);
        Ok(())
    }

    #[test]
    fn layer_bounds() -> TestResult {
        let states = BlockStates::vanilla()?;
        let dirt = states.find("minecraft:dirt", &[]).ok_or("dirt")?;
        let layer = Layer {
            state: dirt,
            thickness: 1,
        };
        assert!(matches!(
            FlatGenerator::new(&states, &vec![layer; MAX_LAYERS + 1], PLAINS),
            Err(FlatError::TooManyLayers(_))
        ));
        let thick = Layer {
            state: dirt,
            thickness: 385,
        };
        assert!(matches!(
            FlatGenerator::new(&states, &[thick], PLAINS),
            Err(FlatError::TooThick(385))
        ));
        let full = FlatGenerator::new(
            &states,
            &[Layer {
                state: dirt,
                thickness: 384,
            }],
            PLAINS,
        )?;
        assert_eq!(full.generate(ChunkPos::default()).filled_sections(), 24);
        assert!(matches!(
            FlatGenerator::new(
                &states,
                &[Layer {
                    state: StateId(u32::MAX),
                    thickness: 1
                }],
                PLAINS
            ),
            Err(FlatError::UnknownState(_))
        ));
        Ok(())
    }
}

use std::fmt;

use lesslands_types::ChunkPos;
use lesslands_world::{Chunk, FlatGenerator};

use crate::pipeline::Staged;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerateError {
    Failed(&'static str),
    Panicked,
    WrongPosition,
}

impl fmt::Display for GenerateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Failed(why) => write!(f, "generation failed: {why}"),
            Self::Panicked => f.write_str("the generator panicked"),
            Self::WrongPosition => f.write_str("the generator returned another chunk"),
        }
    }
}

impl std::error::Error for GenerateError {}

pub trait Generator: Send + Sync {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError>;

    fn staged(&self) -> Option<&dyn Staged> {
        None
    }
}

impl Generator for FlatGenerator {
    fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
        Ok(FlatGenerator::generate(self, pos))
    }
}

pub fn checked(generator: &dyn Generator, pos: ChunkPos) -> Result<Chunk, GenerateError> {
    let chunk = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| generator.generate(pos)))
        .unwrap_or(Err(GenerateError::Panicked))?;
    if chunk.pos() == pos {
        Ok(chunk)
    } else {
        Err(GenerateError::WrongPosition)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_world::BlockStates;

    struct Liar;

    impl Generator for Liar {
        fn generate(&self, pos: ChunkPos) -> Result<Chunk, GenerateError> {
            if pos.x < 0 {
                return Err(GenerateError::Failed("negative"));
            }
            let states = BlockStates::vanilla().map_err(|_| GenerateError::Failed("data"))?;
            let flat =
                FlatGenerator::vanilla(&states).map_err(|_| GenerateError::Failed("flat"))?;
            Ok(FlatGenerator::generate(
                &flat,
                ChunkPos::new(pos.x + 1, pos.z),
            ))
        }
    }

    #[test]
    fn results_are_checked() -> Result<(), Box<dyn std::error::Error>> {
        let states = BlockStates::vanilla()?;
        let flat = FlatGenerator::vanilla(&states)?;
        let pos = ChunkPos::new(-7, 12);
        assert_eq!(checked(&flat, pos)?, flat.generate(pos));
        assert_eq!(
            checked(&Liar, ChunkPos::new(1, 1)),
            Err(GenerateError::WrongPosition)
        );
        assert_eq!(
            checked(&Liar, ChunkPos::new(-1, 1)),
            Err(GenerateError::Failed("negative"))
        );
        Ok(())
    }
}

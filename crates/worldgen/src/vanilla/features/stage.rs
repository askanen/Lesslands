use lesslands_types::ChunkPos;
use lesslands_world::Chunk;

use crate::decorate::{Area, Logs, Snapshot, View, WriteLog, merge};
use crate::generator::GenerateError;
use crate::pipeline::Staged;
use crate::vanilla::VanillaGenerator;

impl Staged for VanillaGenerator {
    fn terrain(&self, pos: ChunkPos) -> Result<Snapshot, GenerateError> {
        self.terrain_chunk(pos).map(Snapshot::new)
    }

    fn decorate(&self, pos: ChunkPos, area: &Area) -> Result<WriteLog, GenerateError> {
        let features = self.features();
        let mut view = View::new(area, features.traits());
        if view.center() != pos {
            return Err(GenerateError::WrongPosition);
        }
        features.decorate(self.seed(), &mut view);
        view.into_log()
            .ok_or(GenerateError::Failed("too many feature writes"))
    }

    fn finish(
        &self,
        pos: ChunkPos,
        terrain: &Snapshot,
        logs: &Logs,
    ) -> Result<Chunk, GenerateError> {
        if terrain.pos() != pos {
            return Err(GenerateError::WrongPosition);
        }
        let features = self.features();
        let mut chunk = merge(terrain, logs, features.traits());
        features.freeze(&mut chunk);
        Ok(chunk)
    }
}

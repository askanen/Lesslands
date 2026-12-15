mod cache;

use std::sync::Arc;

use lesslands_types::ChunkPos;
use lesslands_world::Chunk;

use crate::decorate::{Area, Logs, Snapshot, WINDOW, WriteLog, window};
use crate::generator::{GenerateError, Generator};

pub use cache::StageCache;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    Terrain,
    Decorate,
    Finish,
}

impl Stage {
    pub fn rank(self) -> u8 {
        match self {
            Self::Finish => 0,
            Self::Decorate => 1,
            Self::Terrain => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Job {
    pub stage: Stage,
    pub pos: ChunkPos,
}

impl Job {
    pub fn new(stage: Stage, pos: ChunkPos) -> Self {
        Self { stage, pos }
    }

    pub fn deps(self, staged: bool) -> Vec<Job> {
        if !staged {
            return Vec::new();
        }
        match self.stage {
            Stage::Terrain => Vec::new(),
            Stage::Decorate => window(self.pos)
                .into_iter()
                .map(|p| Job::new(Stage::Terrain, p))
                .collect(),
            Stage::Finish => std::iter::once(Job::new(Stage::Terrain, self.pos))
                .chain(
                    window(self.pos)
                        .into_iter()
                        .map(|p| Job::new(Stage::Decorate, p)),
                )
                .collect(),
        }
    }

    pub fn dependents(self) -> Vec<Job> {
        match self.stage {
            Stage::Terrain => window(self.pos)
                .into_iter()
                .map(|p| Job::new(Stage::Decorate, p))
                .chain(std::iter::once(Job::new(Stage::Finish, self.pos)))
                .collect(),
            Stage::Decorate => window(self.pos)
                .into_iter()
                .map(|p| Job::new(Stage::Finish, p))
                .collect(),
            Stage::Finish => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    None,
    Area(Box<Area>),
    Logs(Arc<Snapshot>, Box<Logs>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub job: Job,
    pub input: Input,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Terrain(Arc<Snapshot>),
    Log(Arc<WriteLog>),
    Chunk(Chunk),
}

impl Output {
    pub fn bytes(&self) -> usize {
        match self {
            Self::Terrain(s) => s.bytes(),
            Self::Log(l) => l.bytes(),
            Self::Chunk(c) => crate::cache::chunk_bytes(c),
        }
    }
}

pub trait Staged: Send + Sync {
    fn terrain(&self, pos: ChunkPos) -> Result<Snapshot, GenerateError>;
    fn decorate(&self, pos: ChunkPos, area: &Area) -> Result<WriteLog, GenerateError>;
    fn finish(
        &self,
        pos: ChunkPos,
        terrain: &Snapshot,
        logs: &Logs,
    ) -> Result<Chunk, GenerateError>;
}

fn array<T, const N: usize>(items: Vec<T>) -> Result<[T; N], GenerateError> {
    items
        .try_into()
        .map_err(|_| GenerateError::Failed("wrong window size"))
}

pub fn alone(staged: &dyn Staged, pos: ChunkPos) -> Result<Chunk, GenerateError> {
    let mut terrain: Vec<(ChunkPos, Arc<Snapshot>)> = Vec::with_capacity(25);
    for dz in -2..=2 {
        for dx in -2..=2 {
            let p = ChunkPos::new(pos.x + dx, pos.z + dz);
            terrain.push((p, Arc::new(staged.terrain(p)?)));
        }
    }
    let find = |p: ChunkPos| {
        terrain
            .iter()
            .find(|(q, _)| *q == p)
            .map(|(_, s)| Arc::clone(s))
            .ok_or(GenerateError::Failed("missing terrain"))
    };
    let mut logs = Vec::with_capacity(WINDOW);
    for n in window(pos) {
        let area: Area = array(window(n).into_iter().map(find).collect::<Result<_, _>>()?)?;
        logs.push(Arc::new(staged.decorate(n, &area)?));
    }
    let logs: Logs = array(logs)?;
    let terrain = find(pos)?;
    staged.finish(pos, &terrain, &logs)
}

fn checked_output(output: Output, job: Job) -> Result<Output, GenerateError> {
    let pos = match &output {
        Output::Terrain(s) => s.pos(),
        Output::Log(l) => l.source(),
        Output::Chunk(c) => c.pos(),
    };
    let expected = matches!(
        (&output, job.stage),
        (Output::Terrain(_), Stage::Terrain)
            | (Output::Log(_), Stage::Decorate)
            | (Output::Chunk(_), Stage::Finish)
    );
    if pos == job.pos && expected {
        Ok(output)
    } else {
        Err(GenerateError::WrongPosition)
    }
}

fn run_unchecked(generator: &dyn Generator, work: &Work) -> Result<Output, GenerateError> {
    let pos = work.job.pos;
    match (generator.staged(), work.job.stage, &work.input) {
        (None, Stage::Finish, Input::None) => generator.generate(pos).map(Output::Chunk),
        (Some(staged), Stage::Terrain, Input::None) => {
            staged.terrain(pos).map(|s| Output::Terrain(Arc::new(s)))
        }
        (Some(staged), Stage::Decorate, Input::Area(area)) => {
            staged.decorate(pos, area).map(|l| Output::Log(Arc::new(l)))
        }
        (Some(staged), Stage::Finish, Input::Logs(terrain, logs)) => {
            staged.finish(pos, terrain, logs).map(Output::Chunk)
        }
        _ => Err(GenerateError::Failed("work does not match the generator")),
    }
}

pub fn run(generator: &dyn Generator, work: &Work) -> Result<Output, GenerateError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_unchecked(generator, work)
    }))
    .unwrap_or(Err(GenerateError::Panicked))
    .and_then(|output| checked_output(output, work.job))
}

#[cfg(test)]
mod tests;

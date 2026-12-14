use std::collections::{BTreeMap, HashMap};

use super::{Job, Output};

#[derive(Debug)]
struct Entry {
    stamp: u64,
    bytes: usize,
    output: Output,
}

#[derive(Debug, Default)]
pub struct StageCache {
    budget: usize,
    used: usize,
    clock: u64,
    entries: HashMap<Job, Entry>,
    order: BTreeMap<u64, Job>,
}

impl StageCache {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            ..Self::default()
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn take(&mut self, job: Job) -> Option<Output> {
        let entry = self.entries.remove(&job)?;
        self.order.remove(&entry.stamp);
        self.used = self.used.saturating_sub(entry.bytes);
        Some(entry.output)
    }

    pub fn put(&mut self, job: Job, output: Output) {
        self.take(job);
        let bytes = output.bytes();
        if bytes > self.budget {
            return;
        }
        while self.used.saturating_add(bytes) > self.budget {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.used = self.used.saturating_sub(evicted.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.order.insert(self.clock, job);
        self.entries.insert(
            job,
            Entry {
                stamp: self.clock,
                bytes,
                output,
            },
        );
        self.used = self.used.saturating_add(bytes);
    }
}

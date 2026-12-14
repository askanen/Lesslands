use std::collections::HashSet;
use std::time::{Duration, Instant};

use lesslands_proto::packets::RequestChunkRadius;
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::player_auth_input::{InputFlag, InputFlags};

use crate::client::Client;
use crate::legit;
use crate::util::Tally;

pub const BLOCKS_PER_SECOND: f32 = 60.0;
pub const INPUT_EVERY: Duration = Duration::from_millis(50);
pub const RADIUS: u8 = 12;
pub const ALTITUDE: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flight {
    pub start: Vec3,
    pub heading: (f32, f32),
}

impl Flight {
    pub fn new(start: Vec3, index: usize, clients: usize) -> Self {
        let turn = std::f32::consts::TAU * index as f32 / clients.max(1) as f32;
        Self {
            start: Vec3 {
                x: start.x,
                y: start.y + ALTITUDE,
                z: start.z,
            },
            heading: (turn.cos(), turn.sin()),
        }
    }

    pub fn at(&self, tick: u64) -> Vec3 {
        let along = BLOCKS_PER_SECOND * INPUT_EVERY.as_secs_f32() * tick as f32;
        Vec3 {
            x: self.start.x + self.heading.0 * along,
            y: self.start.y,
            z: self.start.z + self.heading.1 * along,
        }
    }
}

pub fn chunk_of(p: Vec3) -> (i32, i32) {
    ((p.x.floor() as i32) >> 4, (p.z.floor() as i32) >> 4)
}

pub fn nearest_missing(received: &HashSet<(i32, i32)>, center: (i32, i32), radius: i32) -> i32 {
    let mut best = radius + 1;
    for dx in -radius..=radius {
        for dz in -radius..=radius {
            let d2 = dx * dx + dz * dz;
            if d2 > radius * radius || received.contains(&(center.0 + dx, center.1 + dz)) {
                continue;
            }
            let d = f64::from(d2).sqrt().floor() as i32;
            best = best.min(d);
        }
    }
    best
}

pub fn session(
    client: &mut Client,
    index: usize,
    clients: usize,
    deadline: Instant,
    tally: &Tally,
) {
    let base = client.position.unwrap_or(Vec3 {
        x: 0.5,
        y: 0.0,
        z: 0.5,
    });
    let flight = Flight::new(base, index, clients);
    let mut received: HashSet<(i32, i32)> = client.new_chunks.drain(..).collect();
    let _ = client.send(&[RequestChunkRadius {
        chunk_radius: i32::from(RADIUS),
        max_chunk_radius: RADIUS,
    }
    .into()]);
    let started = Instant::now();
    let before = client.chunks;
    let mut tick = 0u64;
    let mut next = Instant::now();
    let mut gaps = Vec::new();
    while Instant::now() < deadline && client.alive() {
        if Instant::now() >= next {
            tick += 1;
            let mut flags = InputFlags::default();
            flags.insert(InputFlag::StartFlying);
            if tick == 1 {
                flags.insert(InputFlag::HandledTeleport);
            }
            let mut input = legit::input(flight.at(tick), tick, flags);
            let now = flight.at(tick);
            let last = flight.at(tick - 1);
            input.delta = Vec3 {
                x: now.x - last.x,
                y: 0.0,
                z: now.z - last.z,
            };
            if client.send(&[input.into()]).is_err() {
                break;
            }
            next += INPUT_EVERY;
            if tick.is_multiple_of(20) {
                received.extend(client.new_chunks.drain(..));
                gaps.push(nearest_missing(
                    &received,
                    chunk_of(flight.at(tick)),
                    i32::from(RADIUS),
                ));
            }
        }
        client.step(Duration::from_millis(5));
        received.extend(client.new_chunks.drain(..));
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.001);
    let chunks = client.chunks.saturating_sub(before);
    let end = flight.at(tick);
    let flown = ((end.x - flight.start.x).powi(2) + (end.z - flight.start.z).powi(2)).sqrt();
    gaps.sort_unstable();
    let median = gaps.get(gaps.len() / 2).copied().unwrap_or(0);
    let worst = gaps.first().copied().unwrap_or(0);
    tally.add("elytra: chunks received in flight", chunks);
    tally.bump(format!(
        "elytra client {index}: flew {flown:.0} blocks in {elapsed:.0} s, {chunks} chunks ({:.1}/s), nearest missing chunk at median {median}, worst {worst} (radius {RADIUS})",
        chunks as f64 / elapsed
    ));
    let ending = client.ending.as_ref().map_or_else(
        || "still connected at the end".to_string(),
        ToString::to_string,
    );
    tally.bump(format!("session ended: {ending}"));
    if client.corrections > 0 {
        tally.add("movement corrections received", client.corrections);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flights_spread_out_at_elytra_speed() {
        let start = Vec3 {
            x: 0.5,
            y: -60.0,
            z: 0.5,
        };
        let a = Flight::new(start, 0, 4);
        let b = Flight::new(start, 1, 4);
        let one_second = a.at(20);
        assert!((one_second.x - start.x - BLOCKS_PER_SECOND).abs() < 0.01);
        assert!((one_second.y - start.y - ALTITUDE).abs() < 0.01);
        let other = b.at(20);
        assert!((other.z - start.z - BLOCKS_PER_SECOND).abs() < 0.01);
    }

    #[test]
    fn the_nearest_missing_chunk_is_measured_in_chunks() {
        let mut received = HashSet::new();
        assert_eq!(nearest_missing(&received, (5, 5), 3), 0);
        for dx in -2..=2 {
            for dz in -2..=2 {
                received.insert((5 + dx, 5 + dz));
            }
        }
        assert_eq!(nearest_missing(&received, (5, 5), 3), 3);
        for dx in -3..=3 {
            for dz in -3..=3 {
                received.insert((5 + dx, 5 + dz));
            }
        }
        assert_eq!(nearest_missing(&received, (5, 5), 3), 4);
    }
}

use std::sync::Arc;
use std::time::{Duration, Instant};

use lesslands_proto::Writer;
use lesslands_proto::batch;
use lesslands_proto::compression::{self, ALGORITHM_FLATE, ALGORITHM_NONE};
use lesslands_proto::packets::common::Vec3;
use lesslands_proto::packets::player_auth_input::{InputFlag, InputFlags};

use crate::args::{Game, Options};
use crate::authority::{AnyError, Authority, Player};
use crate::client::{self, Client};
use crate::util::{Pacer, Rng, Tally};
use crate::{crafting, elytra, items, legit, placing};

pub const PLAY_LIMIT: usize = 1024 * 1024;
pub const LOGIN_LIMIT: usize = 2 * 1024 * 1024;
pub const MAX_PACKETS_PER_BATCH: usize = 812;
pub const UNKNOWN_ID: u32 = 0x3FE;
pub const BOMB_AFTER: Duration = Duration::from_secs(10);
const BOMB_SIZE: usize = 64 * 1024 * 1024;

pub struct Payloads {
    near_bomb: Vec<u8>,
    bomb: Vec<u8>,
    slow_play: Vec<u8>,
    slow_login: Vec<u8>,
    just_under: Vec<u8>,
    just_over: Vec<u8>,
    max_batch: Vec<u8>,
    over_batch: Vec<u8>,
}

fn unknown_packet(len: usize) -> Vec<u8> {
    let mut w = Writer::new();
    w.var_u32(UNKNOWN_ID);
    let mut out = w.into_inner();
    out.resize(len.max(out.len()), 0);
    out
}

fn period_two_packet(len: usize) -> Vec<u8> {
    let mut out = unknown_packet(0);
    let body = len.saturating_sub(out.len());
    out.extend([0x5Au8, 0xA5].iter().copied().cycle().take(body));
    out
}

fn batch_of(packets: &[Vec<u8>]) -> Result<Vec<u8>, AnyError> {
    Ok(batch::join(packets.iter().map(Vec::as_slice))?)
}

fn deflated(body: &[u8]) -> Vec<u8> {
    let mut out = compression::compress(body, 1, compression::DEFAULT_LEVEL);
    if let Some(first) = out.first_mut() {
        *first = ALGORITHM_FLATE;
    }
    out
}

fn raw(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 1);
    out.push(ALGORITHM_NONE);
    out.extend_from_slice(body);
    out
}

impl Payloads {
    pub fn new() -> Result<Self, AnyError> {
        let near = batch_of(&[unknown_packet(PLAY_LIMIT - 16)])?;
        let bomb = batch_of(&[unknown_packet(BOMB_SIZE)])?;
        let under = batch_of(&[unknown_packet(PLAY_LIMIT - 16)])?;
        let over = batch_of(&[unknown_packet(PLAY_LIMIT + 16)])?;
        let tiny = unknown_packet(2);
        Ok(Self {
            near_bomb: deflated(&near),
            bomb: deflated(&bomb),
            slow_play: deflated(&batch_of(&[period_two_packet(PLAY_LIMIT - 16)])?),
            slow_login: deflated(&batch_of(&[period_two_packet(LOGIN_LIMIT - 16)])?),
            just_under: raw(&under),
            just_over: raw(&over),
            max_batch: deflated(&batch_of(&vec![tiny.clone(); MAX_PACKETS_PER_BATCH])?),
            over_batch: deflated(&batch_of(&vec![tiny; MAX_PACKETS_PER_BATCH + 1])?),
        })
    }
}

fn malformed(rng: &mut Rng, client: &Client) -> (&'static str, Vec<u8>) {
    match rng.below(5) {
        0 => {
            let mut m = vec![ALGORITHM_FLATE];
            let len = 1 + rng.below(512);
            m.extend_from_slice(&rng.bytes(len));
            ("bad deflate stream", m)
        }
        1 => (
            "bad length prefix",
            vec![ALGORITHM_NONE, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 0x01],
        ),
        2 => ("unknown compression algorithm", vec![0x01, 0x00, 0x01]),
        3 => {
            let mut w = Writer::new();
            w.var_u32(144);
            w.bytes(&rng.bytes(3));
            let body = batch_of(&[w.into_inner()]).unwrap_or_default();
            ("truncated PlayerAuthInput", client.wrap(body))
        }
        _ => {
            let mut w = Writer::new();
            w.var_u32(0x3FF | (0xFF << 10));
            let body = batch_of(&[w.into_inner()]).unwrap_or_default();
            ("invalid packet header", client.wrap(body))
        }
    }
}

fn unknown(rng: &mut Rng, client: &Client) -> (&'static str, Vec<u8>) {
    let packets: Vec<Vec<u8>> = (0..1 + rng.below(100))
        .map(|_| {
            let mut w = Writer::new();
            w.var_u32(0x300 + rng.below(0xFF) as u32);
            let len = rng.below(64);
            w.bytes(&rng.bytes(len));
            w.into_inner()
        })
        .collect();
    let body = batch_of(&packets).unwrap_or_default();
    ("unknown packet ids", client.wrap(body))
}

fn oversized(rng: &mut Rng, p: &Payloads) -> (&'static str, Vec<u8>) {
    match rng.below(4) {
        0 => ("packet just under the size limit", p.just_under.clone()),
        1 => ("packet just over the size limit", p.just_over.clone()),
        2 => ("batch at the packet count limit", p.max_batch.clone()),
        _ => ("batch over the packet count limit", p.over_batch.clone()),
    }
}

fn hostile_input(rng: &mut Rng, client: &Client, n: u64, base: Vec3) -> (&'static str, Vec<u8>) {
    let mut flags = InputFlags::default();
    flags.insert(InputFlag::VerticalCollision);
    let (label, input) = match n % 200 {
        199 => {
            let mut i = legit::input(base, n, flags);
            i.position.y = f32::NAN;
            ("NaN position", i)
        }
        _ => match rng.below(4) {
            0 => {
                let mut i = legit::input(base, n, flags);
                i.position.x += 30.0 + rng.below(1000) as f32;
                ("teleport", i)
            }
            1 => (
                "tick far ahead",
                legit::input(base, n.saturating_mul(1000), flags),
            ),
            2 => {
                let mut i = legit::input(base, n, flags);
                i.position.z = 1.0e9;
                ("coordinate out of range", i)
            }
            _ => {
                let mut i = legit::input(base, n, flags);
                i.move_vector.x = 50.0;
                i.pitch = 1000.0;
                ("move vector and pitch out of range", i)
            }
        },
    };
    let body = client::encode(&[input.into()]).unwrap_or_default();
    (label, client.wrap(body))
}

fn session(
    kind: Game,
    client: &mut Client,
    payloads: &Payloads,
    rate: u32,
    deadline: Instant,
    tally: &Tally,
    rng: &mut Rng,
) {
    let mut pacer = Pacer::new(rate);
    let started = Instant::now();
    let base = client.position.unwrap_or(Vec3 {
        x: 0.5,
        y: 0.0,
        z: 0.5,
    });
    let mut n = 0u64;
    let mut bombed = false;
    while Instant::now() < deadline && client.alive() {
        if kind == Game::Clients {
            client.step(Duration::from_millis(20));
            continue;
        }
        pacer.wait();
        n += 1;
        let (label, message) = match kind {
            Game::Batches => malformed(rng, client),
            Game::Unknown => unknown(rng, client),
            Game::Oversized => oversized(rng, payloads),
            Game::Bomb if !bombed && started.elapsed() >= BOMB_AFTER => {
                bombed = true;
                ("decompression bomb (64 MiB)", payloads.bomb.clone())
            }
            Game::Bomb => (
                "near bomb (1 KiB inflating to 1 MiB)",
                payloads.near_bomb.clone(),
            ),
            Game::Inflate => (
                "period-2 pattern inflating to 1 MiB",
                payloads.slow_play.clone(),
            ),
            Game::LoginInflate => (
                "period-2 pattern inflating to 2 MiB before Login",
                payloads.slow_login.clone(),
            ),
            Game::Input
            | Game::Clients
            | Game::Elytra
            | Game::Items
            | Game::Place
            | Game::Craft
            | Game::Mix => hostile_input(rng, client, n, base),
        };
        match client.send_raw(&message) {
            Ok(()) => tally.bump(format!("sent: {label}")),
            Err(_) => break,
        }
        client.step(Duration::ZERO);
    }
    let settle = Instant::now() + Duration::from_secs(3);
    while client.alive() && Instant::now() < settle.min(deadline + Duration::from_secs(3)) {
        client.step(Duration::from_millis(20));
    }
    let end = client.ending.as_ref().map_or_else(
        || "still connected at the end".to_string(),
        ToString::to_string,
    );
    tally.bump(format!("session ended: {end}"));
    if client.corrections > 0 {
        tally.add("movement corrections received", client.corrections);
    }
}

fn attacker(
    index: usize,
    kind: Game,
    opts: &Options,
    payloads: &Payloads,
    tally: &Tally,
) -> Result<(), AnyError> {
    let authority = Authority::new()?;
    let player = Player::new(1000 + index as u64)?;
    let mut rng = Rng::seeded(100 + index as u64);
    let rate = (opts.rate / u32::try_from(opts.clients).unwrap_or(1)).max(1);
    let deadline = Instant::now() + opts.duration;
    let source = opts.source(index);
    while Instant::now() < deadline {
        let joined = Client::join(
            &authority,
            &player,
            source,
            opts.signaling(),
            opts.udp(),
            &mut rng,
        )
        .and_then(|mut c| {
            if kind == Game::LoginInflate {
                c.settings()
            } else {
                c.spawn(&authority, &player)
            }
            .map(|()| c)
        });
        match joined {
            Ok(mut client) if kind == Game::Elytra => {
                tally.bump("joined");
                elytra::session(&mut client, index, opts.clients, deadline, tally);
            }
            Ok(mut client) if kind == Game::Items => {
                tally.bump("joined");
                items::session(
                    &mut client,
                    index,
                    opts.clients,
                    rate,
                    deadline,
                    tally,
                    &mut rng,
                );
            }
            Ok(mut client) if kind == Game::Place => {
                tally.bump("joined");
                placing::session(
                    &mut client,
                    index,
                    opts.clients,
                    rate,
                    deadline,
                    tally,
                    &mut rng,
                );
            }
            Ok(mut client) if kind == Game::Craft => {
                tally.bump("joined");
                crafting::session(&mut client, rate, deadline, tally, &mut rng);
            }
            Ok(mut client) => {
                tally.bump("joined");
                session(kind, &mut client, payloads, rate, deadline, tally, &mut rng);
            }
            Err(e) => {
                tally.bump(format!("join failed: {e}"));
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }
    Ok(())
}

pub fn run(opts: &Options, mode: Game, tally: &Tally) -> Result<(), AnyError> {
    let payloads = Arc::new(Payloads::new()?);
    let kinds = [
        Game::Batches,
        Game::Unknown,
        Game::Oversized,
        Game::Bomb,
        Game::Inflate,
        Game::LoginInflate,
        Game::Input,
        Game::Items,
    ];
    let mut threads = Vec::new();
    for index in 0..opts.clients {
        let kind = match mode {
            Game::Mix => kinds
                .get(index % kinds.len())
                .copied()
                .unwrap_or(Game::Input),
            other => other,
        };
        let opts = opts.clone();
        let payloads = Arc::clone(&payloads);
        let tally = tally.clone();
        threads.push(
            std::thread::Builder::new()
                .name(format!("attacker-{index}"))
                .spawn(move || {
                    if let Err(e) = attacker(index, kind, &opts, &payloads, &tally) {
                        tally.bump(format!("attacker error: {e}"));
                    }
                })?,
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_sit_on_both_sides_of_the_limits() -> Result<(), AnyError> {
        let p = Payloads::new()?;
        assert!(p.near_bomb.len() < 8 * 1024);
        assert!(p.bomb.len() < 256 * 1024);
        let inflated = compression::decompress(&p.near_bomb, PLAY_LIMIT)?;
        assert!(inflated.len() <= PLAY_LIMIT);
        assert!(compression::decompress(&p.bomb, PLAY_LIMIT).is_err());
        assert!(p.slow_play.len() < 8 * 1024);
        assert!(p.slow_login.len() < 16 * 1024);
        assert!(compression::decompress(&p.slow_play, PLAY_LIMIT).is_ok());
        assert!(compression::decompress(&p.slow_login, LOGIN_LIMIT).is_ok());
        assert!(compression::decompress(&p.slow_login, PLAY_LIMIT).is_err());
        assert!(p.just_under.len() <= PLAY_LIMIT + 1);
        assert!(p.just_over.len() > PLAY_LIMIT + 1);
        Ok(())
    }
}

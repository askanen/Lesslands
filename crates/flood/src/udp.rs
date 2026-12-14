use std::net::{SocketAddr, UdpSocket};
use std::time::Instant;

use crate::args::{Options, Udp};
use crate::util::{Pacer, Rng, Tally};

const STUN_COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
const MAX_UDP: usize = 65_507;

pub fn stun(rng: &mut Rng) -> Vec<u8> {
    let username = format!("{}:{}", rng.hex(8), rng.hex(4));
    let mut attrs = Vec::new();
    attrs.extend_from_slice(&0x0006u16.to_be_bytes());
    attrs.extend_from_slice(&(username.len() as u16).to_be_bytes());
    attrs.extend_from_slice(username.as_bytes());
    while attrs.len() % 4 != 0 {
        attrs.push(0);
    }
    attrs.extend_from_slice(&0x0024u16.to_be_bytes());
    attrs.extend_from_slice(&4u16.to_be_bytes());
    attrs.extend_from_slice(&rng.bytes(4));
    if rng.below(2) == 0 {
        attrs.extend_from_slice(&0x8029u16.to_be_bytes());
        attrs.extend_from_slice(&8u16.to_be_bytes());
        attrs.extend_from_slice(&rng.bytes(8));
    }
    attrs.extend_from_slice(&0x0008u16.to_be_bytes());
    attrs.extend_from_slice(&20u16.to_be_bytes());
    attrs.extend_from_slice(&rng.bytes(20));
    let mut out = Vec::with_capacity(20 + attrs.len());
    out.extend_from_slice(&0x0001u16.to_be_bytes());
    out.extend_from_slice(&(attrs.len() as u16).to_be_bytes());
    out.extend_from_slice(&STUN_COOKIE);
    out.extend_from_slice(&rng.bytes(12));
    out.extend_from_slice(&attrs);
    out
}

pub fn dtls(rng: &mut Rng) -> Vec<u8> {
    let content = [20u8, 21, 22, 23, 25];
    let body_len = 13 + rng.below(1100);
    let mut out = Vec::with_capacity(13 + body_len);
    out.push(content.get(rng.below(content.len())).copied().unwrap_or(22));
    out.extend_from_slice(&[0xFE, 0xFD]);
    out.extend_from_slice(&(rng.below(3) as u16).to_be_bytes());
    out.extend_from_slice(&rng.bytes(6));
    let claimed = if rng.below(4) == 0 {
        rng.below(65_536)
    } else {
        body_len
    };
    out.extend_from_slice(&(claimed as u16).to_be_bytes());
    out.push(1);
    out.extend_from_slice(&rng.bytes(body_len.saturating_sub(1)));
    out
}

fn random(rng: &mut Rng) -> Vec<u8> {
    let len = 1 + rng.below(1200);
    rng.bytes(len)
}

fn oversized(rng: &mut Rng) -> Vec<u8> {
    let len = 1500 + rng.below(MAX_UDP - 1500);
    let mut out = rng.bytes(len);
    if let Some(first) = out.first_mut() {
        *first = if rng.below(2) == 0 { 0x00 } else { 22 };
    }
    out
}

pub fn run(opts: &Options, mode: Udp, tally: &Tally) {
    let mut rng = Rng::seeded(1);
    let target = opts.udp();
    let sockets: Vec<UdpSocket> = opts
        .all_sources()
        .into_iter()
        .filter_map(|ip| match UdpSocket::bind(SocketAddr::new(ip, 0)) {
            Ok(s) => {
                let _ = s.set_nonblocking(true);
                Some(s)
            }
            Err(e) => {
                tally.bump(format!("cannot bind {ip}: {e}"));
                None
            }
        })
        .collect();
    if sockets.is_empty() {
        return;
    }
    let kinds = [
        Udp::Random,
        Udp::Stun,
        Udp::Dtls,
        Udp::Oversized,
        Udp::Ports,
    ];
    let mut pacer = Pacer::new(opts.rate);
    let deadline = Instant::now() + opts.duration;
    let mut n = 0usize;
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        pacer.wait();
        let kind = match mode {
            Udp::Mix => kinds.get(n % kinds.len()).copied().unwrap_or(Udp::Random),
            other => other,
        };
        let source = opts.source(n);
        let payload = match kind {
            Udp::Stun => stun(&mut rng),
            Udp::Dtls => dtls(&mut rng),
            Udp::Oversized => oversized(&mut rng),
            Udp::Random | Udp::Ports | Udp::Mix => random(&mut rng),
        };
        let label = match kind {
            Udp::Random => "random datagrams sent",
            Udp::Stun => "fake STUN requests sent",
            Udp::Dtls => "fake DTLS records sent",
            Udp::Oversized => "oversized datagrams sent",
            Udp::Ports | Udp::Mix => "datagrams from fresh ports sent",
        };
        let sent = if kind == Udp::Ports {
            UdpSocket::bind(SocketAddr::new(source, 0)).and_then(|s| s.send_to(&payload, target))
        } else {
            match sockets.get(n % sockets.len()) {
                Some(s) => s.send_to(&payload, target),
                None => Ok(0),
            }
        };
        match sent {
            Ok(_) => tally.bump(label),
            Err(e) => tally.bump(format!("send error: {}", e.kind())),
        }
        for s in &sockets {
            while s.recv_from(&mut buf).is_ok() {
                tally.bump("datagrams answered by the server");
            }
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_requests_have_a_consistent_length() {
        let mut rng = Rng::seeded(3);
        for _ in 0..50 {
            let m = stun(&mut rng);
            let declared = u16::from_be_bytes([m[2], m[3]]) as usize;
            assert_eq!(declared + 20, m.len());
            assert_eq!(m.get(4..8), Some(&STUN_COOKIE[..]));
        }
    }

    #[test]
    fn dtls_records_look_like_dtls() {
        let mut rng = Rng::seeded(4);
        let r = dtls(&mut rng);
        assert_eq!(r.get(1..3), Some(&[0xFE, 0xFD][..]));
        assert!(oversized(&mut rng).len() <= MAX_UDP);
    }
}

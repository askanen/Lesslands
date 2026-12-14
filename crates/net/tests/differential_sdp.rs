#![forbid(unsafe_code)]

use std::net::{IpAddr, SocketAddr};

use lesslands_net::nethernet::sdp::{
    Answer, Candidate, CandidateKind, DEFAULT_MAX_CANDIDATES, DEFAULT_MAX_LINE_LEN,
    DEFAULT_MAX_LINES, DEFAULT_MAX_SDP_BYTES, DEFAULT_REMOTE_MAX_MESSAGE_SIZE, Fingerprint,
    IceCredentials, OUR_MAX_MESSAGE_SIZE, Offer, SCTP_PORT, SdpError, SdpLimits, Setup,
};
use str0m::change::{SdpAnswer, SdpOffer};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn text(&mut self, len: usize, alphabet: &[u8]) -> String {
        (0..len)
            .map(|_| char::from(alphabet[self.below(alphabet.len())]))
            .collect()
    }
}

const ICE: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
const B64: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/=";
const UHEX: &[u8] = b"0123456789ABCDEF";
const STR0M_MID_LEN: usize = 16;

fn ice_value(rng: &mut Rng, (min, max): (usize, usize)) -> String {
    let len = match rng.below(50) {
        0 => rng.below(min),
        1 => max + 1 + rng.below(4),
        _ => min + rng.below(max - min + 1),
    };
    let mut v = rng.text(len, ICE);
    if rng.chance(2) && !v.is_empty() {
        v.replace_range(0..1, rng.pick(&["-", "_", "#", "=", "."]));
    }
    v
}

fn digest(rng: &mut Rng, bytes: usize) -> String {
    (0..bytes)
        .map(|_| rng.text(2, UHEX))
        .collect::<Vec<_>>()
        .join(":")
}

fn fingerprint_line(rng: &mut Rng) -> String {
    match rng.below(60) {
        0 => format!("a=fingerprint:sha-256 {}", digest(rng, 32).to_lowercase()),
        1 => format!("a=fingerprint:sha-1 {}", digest(rng, 20)),
        2 => format!("a=fingerprint:sha-384 {}", digest(rng, 48)),
        3 => format!("a=fingerprint:SHA-256 {}", digest(rng, 32)),
        4 => format!("a=fingerprint:sha-256 {}", digest(rng, 31)),
        5 => format!("a=fingerprint:sha-256 {}", digest(rng, 32).replace(':', "")),
        _ => format!("a=fingerprint:sha-256 {}", digest(rng, 32)),
    }
}

fn ip(rng: &mut Rng) -> String {
    match rng.below(24) {
        0 => "127.0.0.1".into(),
        1 => "0.0.0.0".into(),
        2 => "224.0.0.251".into(),
        3 => "255.255.255.255".into(),
        4 => "::1".into(),
        5 => format!("{}.local", rng.text(8, b"0123456789abcdef")),
        6 => "1.2.3".into(),
        7..=10 => format!("2001:db8::{:x}", rng.below(0xFFFF)),
        11 => format!("fe80::{:x}%eth0", rng.below(0xFFFF)),
        _ => format!(
            "{}.{}.{}.{}",
            [10, 192, 203, 198, 100][rng.below(5)],
            rng.below(256),
            rng.below(256),
            1 + rng.below(254)
        ),
    }
}

fn candidate_line(rng: &mut Rng) -> String {
    let foundation = if rng.chance(98) {
        rng.below(5_000_000_000).to_string()
    } else {
        rng.pick(&["", "x".repeat(40).as_str(), "a-b", "abc/+"])
            .to_string()
    };
    let component = if rng.chance(97) {
        "1"
    } else {
        rng.pick(&["2", "0", "x"])
    };
    let transport = if rng.chance(90) {
        rng.pick(&["udp", "UDP"])
    } else {
        rng.pick(&["tcp", "ssltcp", "dccp"])
    };
    let priority = if rng.chance(98) {
        (rng.next() as u32).to_string()
    } else {
        rng.pick(&["4294967296", "-1", "x"]).to_string()
    };
    let port = if rng.chance(98) {
        (1 + rng.below(65_535)).to_string()
    } else {
        rng.pick(&["0", "65536", "9"]).to_string()
    };
    let kind = if rng.chance(90) {
        rng.pick(&["host", "srflx", "prflx"])
    } else {
        rng.pick(&["relay", "HOST", "foo"])
    };
    let mut line = format!(
        "a=candidate:{foundation} {component} {transport} {priority} {} {port} typ {kind}",
        ip(rng)
    );
    if kind != "host" || rng.chance(5) {
        if rng.chance(97) {
            line.push_str(&format!(" raddr {} rport {}", ip(rng), rng.below(65_536)));
        } else {
            line.push_str(rng.pick(&[" raddr", " rport 99999", " raddr 0.0.0.0 rport 0"]));
        }
    }
    if transport == "tcp" {
        line.push_str(" tcptype passive");
    }
    let extensions = if rng.chance(2) {
        9 + rng.below(3)
    } else {
        rng.below(4)
    };
    for i in 0..extensions {
        line.push_str(match i % 4 {
            0 => " generation 0",
            1 => " network-id 1",
            2 => " network-cost 10",
            _ => " ufrag abcd",
        });
    }
    line
}

fn offer(rng: &mut Rng) -> String {
    let mut session = vec!["v=0".to_string()];
    if rng.chance(97) {
        session.push(format!("o=- {} 2 IN IP4 127.0.0.1", rng.next() >> 1));
    }
    if rng.chance(97) {
        session.push("s=-".into());
    }
    if rng.chance(97) {
        session.push("t=0 0".into());
    }
    if rng.chance(80) {
        session.push("a=group:BUNDLE 0".into());
    }
    if rng.chance(60) {
        session.push("a=extmap-allow-mixed".into());
    }
    if rng.chance(60) {
        session.push("a=msid-semantic: WMS".into());
    }
    let identity = rng.chance(80);
    if identity {
        let len = if rng.chance(95) {
            40 + rng.below(1500)
        } else {
            0
        };
        let mut v = rng.text(len, B64);
        if rng.chance(3) {
            v.push('.');
        }
        session.push(format!("a=identity:{v}"));
    }
    let mut media = Vec::new();
    let mline = if rng.chance(94) {
        format!(
            "m=application {} UDP/DTLS/SCTP webrtc-datachannel",
            rng.below(65_536)
        )
    } else {
        rng.pick(&[
            "m=application 9 DTLS/SCTP 5000",
            "m=audio 9 UDP/TLS/RTP/SAVPF 111",
            "m=application 9 UDP/DTLS/SCTP webrtc-datachannel extra",
            "m=application 99999 UDP/DTLS/SCTP webrtc-datachannel",
        ])
        .to_string()
    };
    media.push(mline);
    media.push(format!("c=IN IP4 {}", ip(rng)));
    for _ in 0..rng.below(11) {
        media.push(candidate_line(rng));
    }
    media.push(format!("a=ice-ufrag:{}", ice_value(rng, (4, 64))));
    media.push(format!("a=ice-pwd:{}", ice_value(rng, (22, 128))));
    if rng.chance(70) {
        media.push(format!(
            "a=ice-options:{}",
            rng.pick(&["trickle", "ice2,trickle"])
        ));
    }
    media.push(fingerprint_line(rng));
    let setup = if rng.chance(92) {
        "actpass"
    } else {
        rng.pick(&["passive", "active", "holdconn", "ACTPASS"])
    };
    media.push(format!("a=setup:{setup}"));
    if rng.chance(98) {
        let mid = if rng.chance(90) {
            rng.pick(&["0", "data", "1"]).to_string()
        } else {
            rng.pick(&["a-b", &"m".repeat(33), "dc.0"]).to_string()
        };
        media.push(format!("a=mid:{mid}"));
    }
    if rng.chance(97) {
        let port = if rng.chance(90) {
            "5000".to_string()
        } else {
            rng.pick(&["0", "65536", "5001", "x"]).to_string()
        };
        media.push(format!("a=sctp-port:{port}"));
    }
    if rng.chance(80) {
        let size = if rng.chance(70) {
            rng.pick(&["262144", "65536", "1073741823"]).to_string()
        } else {
            rng.pick(&["0", "1", "1200", "4294967295", "4294967296", "12345678901"])
                .to_string()
        };
        media.push(format!("a=max-message-size:{size}"));
    }
    if rng.chance(10) {
        media.push(
            rng.pick(&["a=sendrecv", "a=rtcp-mux", "b=AS:30", "a=end-of-candidates"])
                .to_string(),
        );
    }
    for _ in 0..rng.below(2) {
        let i = rng.below(media.len());
        let moved = media.remove(i.max(1));
        let at = 4.min(session.len()) + rng.below(session.len().saturating_sub(3).max(1));
        if !moved.starts_with("m=") && !moved.starts_with("a=mid") {
            session.insert(at, moved);
        } else {
            media.push(moved);
        }
    }
    if rng.chance(3) {
        let dup = media[1 + rng.below(media.len() - 1)].clone();
        media.push(dup);
    }
    if rng.chance(2) {
        media.push("a=sctp-init:AAAA".into());
    }
    if rng.chance(2) {
        media.push("m=application 9 UDP/DTLS/SCTP webrtc-datachannel".into());
        media.push("a=mid:1".into());
    }
    let mut lines = session;
    lines.extend(media);
    let eol = if rng.chance(95) { "\r\n" } else { "\n" };
    let mut out = lines.join(eol);
    if rng.chance(95) {
        out.push_str(eol);
    }
    out
}

fn mutate(rng: &mut Rng, input: &mut Vec<u8>) {
    const NOISE: &[u8] = b"\r\n =:/+-0aA\x00\x7f\xff\t";
    for _ in 0..1 + rng.below(3) {
        if input.is_empty() {
            return;
        }
        let at = rng.below(input.len());
        match rng.below(3) {
            0 => {
                input.remove(at);
            }
            1 => input[at] = NOISE[rng.below(NOISE.len())],
            _ => input.insert(at, NOISE[rng.below(NOISE.len())]),
        }
    }
}

fn lines(input: &str) -> Vec<&str> {
    let body = input.strip_suffix('\n').unwrap_or(input);
    body.split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

fn attr_values<'a>(input: &'a str, name: &str) -> Vec<&'a str> {
    let prefix = format!("a={name}");
    lines(input)
        .into_iter()
        .filter_map(|l| l.strip_prefix(prefix.as_str()))
        .filter(|rest| rest.is_empty() || rest.starts_with(':'))
        .map(|rest| rest.strip_prefix(':').unwrap_or(rest))
        .collect()
}

fn media_index(input: &str) -> Option<usize> {
    lines(input).iter().position(|l| l.starts_with("m="))
}

fn is_ice(s: &str, (min, max): (usize, usize)) -> bool {
    (min..=max).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

fn digits(s: &str, max: usize) -> Option<u64> {
    (!s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

fn uhex_digest(s: &str) -> bool {
    s.len() == 95
        && s.split(':')
            .all(|p| p.len() == 2 && p.bytes().all(|b| UHEX.contains(&b)))
}

fn malformed_justified(input: &str, line: usize, what: &str) -> bool {
    let Some(text) = lines(input).get(line).copied() else {
        return false;
    };
    let in_media = media_index(input).is_some_and(|m| line > m);
    let value = text.split_once(':').map_or("", |(_, v)| v);
    match what {
        "line" => !text.contains('='),
        "line type" => text
            .split_once('=')
            .is_some_and(|(k, _)| k.len() != 1 || !k.bytes().all(|b| b.is_ascii_lowercase())),
        "ice-ufrag" => text.starts_with("a=ice-ufrag") && !is_ice(value, (4, 64)),
        "ice-pwd" => text.starts_with("a=ice-pwd") && !is_ice(value, (22, 128)),
        "fingerprint" => {
            text.starts_with("a=fingerprint")
                && value.split_once(' ').is_none_or(|(_, d)| !uhex_digest(d))
        }
        "setup" => {
            text.starts_with("a=setup") && !["actpass", "passive", "active"].contains(&value)
        }
        "mid" => {
            text.starts_with("a=mid")
                && (!in_media
                    || value.is_empty()
                    || value.len() > 32
                    || !value.bytes().all(|b| b.is_ascii_alphanumeric()))
        }
        "sctp-port" => {
            text.starts_with("a=sctp-port") && digits(value, 5).is_none_or(|p| p == 0 || p > 65_535)
        }
        "max-message-size" => {
            text.starts_with("a=max-message-size")
                && digits(value, 10).is_none_or(|n| n == 1 || n > u64::from(u32::MAX))
        }
        "identity" => {
            text.starts_with("a=identity")
                && (in_media
                    || value.is_empty()
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))
        }
        w if w.starts_with("candidate") => text.starts_with("a=candidate"),
        _ => false,
    }
}

fn rejection_justified(err: &SdpError, input: &str) -> bool {
    let all = lines(input);
    let count = |prefix: &str| all.iter().filter(|l| l.starts_with(prefix)).count();
    match err {
        SdpError::TooLarge { .. } => input.len() > DEFAULT_MAX_SDP_BYTES,
        SdpError::TooManyLines { .. } => all.len() > DEFAULT_MAX_LINES,
        SdpError::LineTooLong { line, .. } => all.get(*line).is_some_and(|l| {
            l.len() > DEFAULT_MAX_LINE_LEN && !l.starts_with("a=identity:")
                || l.len() > "a=identity:".len() + 16 * 1024
        }),
        SdpError::InvalidByte { .. } => input
            .bytes()
            .any(|b| !matches!(b, 0x20..=0x7E | b'\r' | b'\n')),
        SdpError::BadLineEnding { .. } => all.iter().any(|l| l.contains('\r')),
        SdpError::EmptyLine { .. } => all.iter().skip(1).any(|l| l.is_empty()),
        SdpError::Malformed { line, what } => malformed_justified(input, *line, what),
        SdpError::MissingVersion => all.first() != Some(&"v=0"),
        SdpError::Duplicate("v=") => count("v=") > 1,
        SdpError::Duplicate(name) => attr_values(input, name).len() > 1,
        SdpError::Missing("m=") => count("m=") == 0,
        SdpError::Missing(name) => attr_values(input, name).is_empty(),
        SdpError::MultipleMedia => count("m=") > 1,
        SdpError::UnsupportedMedia => all.iter().any(|l| {
            l.starts_with("m=") && {
                let p: Vec<&str> = l.split(' ').collect();
                p.len() != 4
                    || p[0] != "m=application"
                    || p[2] != "UDP/DTLS/SCTP"
                    || p[3] != "webrtc-datachannel"
                    || digits(p[1], 5).is_none_or(|n| n > 65_535)
            }
        }),
        SdpError::ActiveSetup => attr_values(input, "setup").contains(&"active"),
        SdpError::UnsupportedFingerprint => attr_values(input, "fingerprint")
            .iter()
            .any(|v| !v.starts_with("sha-256 ")),
        SdpError::SctpInit => !attr_values(input, "sctp-init").is_empty(),
        SdpError::InvalidLocal(_) | SdpError::Random => false,
    }
}

struct Theirs {
    ufrag: String,
    pwd: String,
    fingerprint: (String, Vec<u8>),
    setup: String,
    mid: String,
    sctp_port: Option<u16>,
    session_sctp_port: Option<u16>,
    max_message_size: Option<usize>,
    session_max_message_size: Option<usize>,
    identity: Option<String>,
    candidates: Vec<String>,
    media_lines: usize,
}

fn theirs_offer(text: &str) -> Option<Theirs> {
    let offer = SdpOffer::from_sdp_string(text).ok()?;
    let media = offer.media_lines.first()?;
    let debug_attrs: Vec<String> = media
        .attrs
        .iter()
        .map(|a| format!("{a:?}"))
        .chain(offer.session.attrs.iter().map(|a| format!("{a:?}")))
        .collect();
    let quoted = |variant: &str| {
        debug_attrs.iter().find_map(|d| {
            d.strip_prefix(variant)
                .and_then(|r| r.strip_prefix("(\""))
                .and_then(|r| r.strip_suffix("\")"))
                .map(str::to_string)
        })
    };
    let ufrag = quoted("IceUfrag")?;
    let pwd = quoted("IcePwd")?;
    let fp = media
        .fingerprint()
        .or_else(|| offer.session.fingerprint())?;
    let setup = media.setup().or_else(|| offer.session.setup())?;
    let attrs = format!("{:?}", media.attrs);
    let session_unused = |name: &str| {
        debug_attrs.iter().find_map(|d| {
            d.strip_prefix("Unused(\"")
                .and_then(|r| r.strip_prefix(name))
                .and_then(|r| r.strip_prefix(':'))
                .and_then(|r| r.strip_suffix("\")"))
                .map(str::to_string)
        })
    };
    let session_sctp_port = session_unused("sctp-port").and_then(|v| v.parse().ok());
    let session_max_message_size = session_unused("max-message-size").and_then(|v| v.parse().ok());
    let sctp_port = attrs
        .split("SctpPort(")
        .nth(1)
        .and_then(|r| r.split(')').next())
        .and_then(|n| n.parse().ok());
    let identity = offer.session.attrs.iter().find_map(|a| {
        let d = format!("{a:?}");
        d.strip_prefix("Unused(\"identity:")
            .and_then(|r| r.strip_suffix("\")"))
            .map(str::to_string)
    });
    Some(Theirs {
        ufrag,
        pwd,
        fingerprint: (fp.hash_func, fp.bytes),
        setup: format!("{setup:?}"),
        mid: media.mid().to_string(),
        sctp_port,
        session_sctp_port,
        max_message_size: media.max_message_size(),
        session_max_message_size,
        identity,
        candidates: offer
            .session
            .ice_candidates()
            .chain(media.ice_candidates())
            .map(|c| c.to_sdp_string())
            .collect(),
        media_lines: offer.media_lines.len(),
    })
}

fn our_candidate_text(c: &Candidate) -> String {
    let kind = match c.kind {
        CandidateKind::Host => "host",
        CandidateKind::ServerReflexive => "srflx",
        CandidateKind::PeerReflexive => "prflx",
    };
    format!(
        "{} {} {} {} {kind}",
        c.foundation,
        c.priority,
        c.address.ip(),
        c.address.port()
    )
}

fn their_candidate_text(sdp: &str) -> Option<(String, Option<SocketAddr>)> {
    let p: Vec<&str> = sdp.trim_start_matches("candidate:").split(' ').collect();
    let [
        foundation,
        component,
        proto,
        prio,
        addr,
        port,
        "typ",
        kind,
        rest @ ..,
    ] = p.as_slice()
    else {
        return None;
    };
    let ip: IpAddr = addr.parse().ok()?;
    let usable = *component == "1"
        && proto.eq_ignore_ascii_case("udp")
        && ["host", "srflx", "prflx"].contains(kind)
        && *port != "0"
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !ip.is_loopback()
        && ip != IpAddr::from([255, 255, 255, 255]);
    if !usable {
        return None;
    }
    let related = match rest {
        ["raddr", ra, "rport", rp, ..] => ra
            .parse::<IpAddr>()
            .ok()
            .zip(rp.parse::<u16>().ok())
            .map(|(i, p)| SocketAddr::new(i, p)),
        _ => None,
    };
    Some((format!("{foundation} {prio} {ip} {port} {kind}"), related))
}

#[derive(Default, Debug)]
struct Tally {
    both_accept: usize,
    both_reject: usize,
    ours_stricter: usize,
    ours_lenient_ignored_lines: usize,
    str0m_drops_candidate: usize,
    str0m_truncated_mid: usize,
    ours_takes_session_level_sctp: usize,
}

fn compare(o: &Offer, t: &Theirs, tally: &mut Tally, shown: &str) {
    assert_eq!(t.media_lines, 1, "{shown}");
    assert_eq!(o.ice_ufrag, t.ufrag, "{shown}");
    assert_eq!(o.ice_pwd, t.pwd, "{shown}");
    assert_eq!(t.fingerprint.0, "sha-256", "{shown}");
    assert_eq!(
        o.fingerprint.0.as_slice(),
        t.fingerprint.1.as_slice(),
        "{shown}"
    );
    let setup = match o.setup {
        Setup::ActPass => "ActPass",
        Setup::Passive => "Passive",
    };
    assert_eq!(setup, t.setup, "{shown}");
    if o.mid.len() > STR0M_MID_LEN {
        assert!(o.mid.starts_with(&t.mid), "{shown}");
        tally.str0m_truncated_mid += 1;
    } else {
        assert_eq!(o.mid, t.mid, "{shown}");
    }
    if t.sctp_port.is_none() {
        assert_eq!(Some(o.sctp_port), t.session_sctp_port, "{shown}");
        tally.ours_takes_session_level_sctp += 1;
    } else {
        assert_eq!(Some(o.sctp_port), t.sctp_port, "{shown}");
    }
    let theirs_mms = t.max_message_size.or(t.session_max_message_size);
    if t.max_message_size.is_none() && t.session_max_message_size.is_some() {
        tally.ours_takes_session_level_sctp += 1;
    }
    let expected_mms = match theirs_mms {
        None => DEFAULT_REMOTE_MAX_MESSAGE_SIZE,
        Some(0) => OUR_MAX_MESSAGE_SIZE,
        Some(n) => u32::try_from(n)
            .unwrap_or(u32::MAX)
            .min(OUR_MAX_MESSAGE_SIZE),
    };
    assert_eq!(o.max_message_size, expected_mms, "{shown}");
    assert_eq!(o.identity, t.identity, "{shown}");
    let theirs: Vec<(String, Option<SocketAddr>)> = t
        .candidates
        .iter()
        .filter_map(|c| their_candidate_text(c))
        .collect();
    let ours: Vec<(String, Option<SocketAddr>)> = o
        .candidates
        .iter()
        .map(|c| (our_candidate_text(c), c.related))
        .collect();
    for c in &ours {
        if !theirs.contains(c) {
            assert_eq!(c.1, None, "{c:?} dropped by str0m: {shown}");
            tally.str0m_drops_candidate += 1;
        }
    }
    if ours.len() < DEFAULT_MAX_CANDIDATES {
        for c in &theirs {
            assert!(ours.contains(c), "{c:?} missing from ours: {shown}");
        }
    }
}

fn normalize(text: &str) -> String {
    let all = lines(text);
    let mut out = vec![
        "v=0".to_string(),
        "o=- 1 2 IN IP4 127.0.0.1".into(),
        "s=-".into(),
        "t=0 0".into(),
    ];
    for line in all.iter().skip(1) {
        if line.starts_with("m=") {
            out.push((*line).to_string());
            out.push("c=IN IP4 0.0.0.0".into());
        } else if line.starts_with("a=") {
            out.push((*line).to_string());
        }
    }
    out.join("\r\n") + "\r\n"
}

fn check(input: &[u8], tally: &mut Tally) {
    let ours = Offer::parse(input, &SdpLimits::default());
    let text = std::str::from_utf8(input).ok();
    let theirs = text.and_then(theirs_offer);
    let shown = String::from_utf8_lossy(input);
    match (ours, theirs) {
        (Ok(o), Some(t)) => {
            compare(&o, &t, tally, &shown);
            tally.both_accept += 1;
        }
        (Ok(o), None) => {
            let normalized = text.map(normalize);
            let why = text.map(|s| SdpOffer::from_sdp_string(s).err().map(|e| e.to_string()));
            let Some(t) = normalized.as_deref().and_then(theirs_offer) else {
                panic!("ours accepts what str0m rejects ({why:?}): {o:?}\n{shown}");
            };
            compare(&o, &t, tally, &shown);
            tally.ours_lenient_ignored_lines += 1;
        }
        (Err(_), None) => tally.both_reject += 1,
        (Err(e), Some(_)) => {
            let text = text.unwrap_or_default();
            assert!(
                rejection_justified(&e, text),
                "ours rejects what str0m accepts with {e:?}:\n{shown}"
            );
            tally.ours_stricter += 1;
        }
    }
}

#[test]
fn generated_offers_agree_with_str0m() {
    let mut rng = Rng(0x5D9_0001);
    let mut tally = Tally::default();
    for _ in 0..8000 {
        check(offer(&mut rng).as_bytes(), &mut tally);
    }
    assert!(
        tally.both_accept > 1500 && tally.ours_stricter > 1000,
        "{tally:?}"
    );
}

#[test]
fn mutated_offers_agree_with_str0m() {
    let mut rng = Rng(0x5D9_0002);
    let mut tally = Tally::default();
    for _ in 0..12_000 {
        let mut input = offer(&mut rng).into_bytes();
        mutate(&mut rng, &mut input);
        check(&input, &mut tally);
    }
    assert!(tally.both_reject > 1000, "{tally:?}");
}

fn answer_candidates(rng: &mut Rng) -> Vec<Candidate> {
    (0..1 + rng.below(16))
        .map(|i| {
            let ip: IpAddr = if rng.chance(70) {
                IpAddr::from([203, 0, 113, 1 + rng.below(254) as u8])
            } else {
                format!("2001:db8::{:x}", 1 + rng.below(0xFFFE))
                    .parse()
                    .unwrap_or(IpAddr::from([203, 0, 113, 7]))
            };
            let kind = [
                CandidateKind::Host,
                CandidateKind::ServerReflexive,
                CandidateKind::PeerReflexive,
            ][rng.below(3)];
            Candidate {
                foundation: format!("{}", i + rng.below(1000)),
                priority: rng.next() as u32,
                address: SocketAddr::new(ip, 1 + rng.below(65_535) as u16),
                kind,
                related: (kind != CandidateKind::Host && rng.chance(70))
                    .then(|| SocketAddr::new(IpAddr::from([192, 168, 1, 2]), 50_000)),
            }
        })
        .collect()
}

#[test]
fn our_answers_parse_with_str0m() -> Result<(), Box<dyn std::error::Error>> {
    let mut rng = Rng(0x5D9_0003);
    for _ in 0..3000 {
        let (ufrag_len, pwd_len) = (4 + rng.below(61), 22 + rng.below(107));
        let ice = IceCredentials {
            ufrag: rng.text(ufrag_len, ICE),
            pwd: rng.text(pwd_len, ICE),
        };
        let mut fp = [0u8; 32];
        fp.iter_mut().for_each(|b| *b = rng.next() as u8);
        let identity_len = 1 + rng.below(4000);
        let identity = rng.text(identity_len, B64);
        let mid = rng.pick(&["0", "data", "1"]);
        let candidates = answer_candidates(&mut rng);
        let answer = Answer {
            session_id: rng.next(),
            ice: &ice,
            fingerprint: Fingerprint(fp),
            identity: &identity,
            mid,
            candidates: &candidates,
        };
        let sdp = answer.to_sdp()?;
        let parsed = SdpAnswer::from_sdp_string(&sdp).map_err(|e| format!("{e}: {sdp}"))?;
        assert_eq!(parsed.media_lines.len(), 1);
        let media = parsed.media_lines.first().ok_or("media")?;
        let creds = media.ice_creds().ok_or("creds")?;
        assert_eq!(
            (creds.ufrag.as_str(), creds.pass.as_str()),
            (ice.ufrag.as_str(), ice.pwd.as_str())
        );
        let theirs_fp = media.fingerprint().ok_or("fingerprint")?;
        assert_eq!(theirs_fp.hash_func, "sha-256");
        assert_eq!(theirs_fp.bytes, fp);
        assert_eq!(format!("{:?}", media.setup().ok_or("setup")?), "Active");
        assert_eq!(media.mid().to_string(), mid);
        assert_eq!(
            media.max_message_size(),
            Some(OUR_MAX_MESSAGE_SIZE as usize)
        );
        assert!(format!("{:?}", media.attrs).contains(&format!("SctpPort({SCTP_PORT})")));
        let theirs: Vec<String> = media.ice_candidates().map(|c| c.to_sdp_string()).collect();
        assert_eq!(theirs.len(), candidates.len());
        for (ours, theirs) in candidates.iter().zip(&theirs) {
            let (text, related) = their_candidate_text(theirs).ok_or("candidate")?;
            assert_eq!(text, our_candidate_text(ours));
            if ours.kind != CandidateKind::Host {
                assert_eq!(
                    related,
                    Some(ours.related.unwrap_or_else(|| {
                        SocketAddr::new(
                            if ours.address.is_ipv4() {
                                IpAddr::from([0, 0, 0, 0])
                            } else {
                                IpAddr::from([0u16; 8])
                            },
                            0,
                        )
                    }))
                );
            }
        }
        let identity_attr = parsed
            .session
            .attrs
            .iter()
            .any(|a| format!("{a:?}") == format!("Unused(\"identity:{identity}\")"));
        assert!(identity_attr);
        assert_eq!(
            Offer::parse(sdp.as_bytes(), &SdpLimits::default()),
            Err(SdpError::ActiveSetup)
        );
    }
    Ok(())
}

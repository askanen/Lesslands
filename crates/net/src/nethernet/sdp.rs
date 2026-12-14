use std::fmt::{self, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const OUR_MAX_MESSAGE_SIZE: u32 = 262_144;
pub const DEFAULT_REMOTE_MAX_MESSAGE_SIZE: u32 = 65_536;
pub const SCTP_PORT: u16 = 5000;
pub const FINGERPRINT_ALGORITHM: &str = "sha-256";

pub const DEFAULT_MAX_SDP_BYTES: usize = 32 * 1024;
pub const DEFAULT_MAX_LINES: usize = 64;
pub const DEFAULT_MAX_LINE_LEN: usize = 512;
pub const DEFAULT_MAX_IDENTITY_LEN: usize = 16 * 1024;
pub const DEFAULT_MAX_CANDIDATES: usize = 8;

pub const ICE_UFRAG_LEN: (usize, usize) = (4, 64);
pub const ICE_PWD_LEN: (usize, usize) = (22, 128);
pub const MAX_MID_LEN: usize = 32;
pub const MAX_FOUNDATION_LEN: usize = 32;
pub const MAX_CANDIDATE_EXTENSIONS: usize = 8;
pub const MAX_ANSWER_CANDIDATES: usize = 16;
pub const GENERATED_UFRAG_LEN: usize = 16;
pub const GENERATED_PWD_LEN: usize = 32;

const IDENTITY_PREFIX: &str = "a=identity:";
const ICE_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SdpLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_len: usize,
    pub max_identity_len: usize,
    pub max_candidates: usize,
    pub allow_loopback: bool,
}

impl Default for SdpLimits {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_SDP_BYTES,
            max_lines: DEFAULT_MAX_LINES,
            max_line_len: DEFAULT_MAX_LINE_LEN,
            max_identity_len: DEFAULT_MAX_IDENTITY_LEN,
            max_candidates: DEFAULT_MAX_CANDIDATES,
            allow_loopback: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SdpError {
    TooLarge { len: usize, max: usize },
    TooManyLines { max: usize },
    LineTooLong { line: usize, len: usize, max: usize },
    InvalidByte { line: usize },
    BadLineEnding { line: usize },
    EmptyLine { line: usize },
    Malformed { line: usize, what: &'static str },
    MissingVersion,
    Duplicate(&'static str),
    Missing(&'static str),
    MultipleMedia,
    UnsupportedMedia,
    ActiveSetup,
    UnsupportedFingerprint,
    SctpInit,
    InvalidLocal(&'static str),
    Random,
}

impl fmt::Display for SdpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { len, max } => write!(f, "SDP of {len} bytes exceeds {max}"),
            Self::TooManyLines { max } => write!(f, "SDP has more than {max} lines"),
            Self::LineTooLong { line, len, max } => {
                write!(f, "line {line} has {len} bytes, max {max}")
            }
            Self::InvalidByte { line } => write!(f, "invalid byte on line {line}"),
            Self::BadLineEnding { line } => write!(f, "bad line ending on line {line}"),
            Self::EmptyLine { line } => write!(f, "empty line {line}"),
            Self::Malformed { line, what } => write!(f, "malformed {what} on line {line}"),
            Self::MissingVersion => f.write_str("SDP does not start with v=0"),
            Self::Duplicate(what) => write!(f, "duplicate {what}"),
            Self::Missing(what) => write!(f, "missing {what}"),
            Self::MultipleMedia => f.write_str("more than one media section"),
            Self::UnsupportedMedia => f.write_str("media section is not a WebRTC data channel"),
            Self::ActiveSetup => f.write_str("offer requires us to be the DTLS server"),
            Self::UnsupportedFingerprint => f.write_str("fingerprint is not sha-256"),
            Self::SctpInit => f.write_str("a=sctp-init is refused"),
            Self::InvalidLocal(what) => write!(f, "invalid local {what}"),
            Self::Random => f.write_str("OS random generator failed"),
        }
    }
}

impl std::error::Error for SdpError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    pub fn digest_text(&self) -> String {
        let mut out = String::with_capacity(95);
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                out.push(':');
            }
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0xF));
        }
        out
    }

    fn parse_digest(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 95 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            let at = i.checked_mul(3)?;
            let hi = unhex_upper(*bytes.get(at)?)?;
            let lo = unhex_upper(*bytes.get(at.checked_add(1)?)?)?;
            if i < 31 && bytes.get(at.checked_add(2)?) != Some(&b':') {
                return None;
            }
            *slot = (hi << 4) | lo;
        }
        Some(Self(out))
    }
}

fn hex_upper(n: u8) -> char {
    char::from(if n < 10 { b'0' + n } else { b'A' + (n - 10) })
}

fn unhex_upper(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    ActPass,
    Passive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    Host,
    ServerReflexive,
    PeerReflexive,
}

impl CandidateKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::ServerReflexive => "srflx",
            Self::PeerReflexive => "prflx",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub foundation: String,
    pub priority: u32,
    pub address: SocketAddr,
    pub kind: CandidateKind,
    pub related: Option<SocketAddr>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Offer {
    pub ice_ufrag: String,
    pub ice_pwd: String,
    pub fingerprint: Fingerprint,
    pub setup: Setup,
    pub mid: String,
    pub sctp_port: u16,
    pub max_message_size: u32,
    pub candidates: Vec<Candidate>,
    pub identity: Option<String>,
    pub ignored_attributes: usize,
    pub ignored_candidates: usize,
}

impl fmt::Debug for Offer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Offer")
            .field("ice_ufrag", &self.ice_ufrag)
            .field("fingerprint", &self.fingerprint)
            .field("setup", &self.setup)
            .field("mid", &self.mid)
            .field("sctp_port", &self.sctp_port)
            .field("max_message_size", &self.max_message_size)
            .field("candidates", &self.candidates.len())
            .field("identity_len", &self.identity.as_ref().map(String::len))
            .field("ignored_attributes", &self.ignored_attributes)
            .field("ignored_candidates", &self.ignored_candidates)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct Fields {
    ufrag: Option<String>,
    pwd: Option<String>,
    fingerprint: Option<Fingerprint>,
    setup: Option<Setup>,
    mid: Option<String>,
    sctp_port: Option<u16>,
    max_message_size: Option<u32>,
    identity: Option<String>,
    candidates: Vec<Candidate>,
    ignored_attributes: usize,
    ignored_candidates: usize,
}

fn set_once<T>(slot: &mut Option<T>, value: T, name: &'static str) -> Result<(), SdpError> {
    if slot.is_some() {
        return Err(SdpError::Duplicate(name));
    }
    *slot = Some(value);
    Ok(())
}

impl Offer {
    pub fn parse(input: &[u8], limits: &SdpLimits) -> Result<Self, SdpError> {
        if input.len() > limits.max_bytes {
            return Err(SdpError::TooLarge {
                len: input.len(),
                max: limits.max_bytes,
            });
        }
        if let Some(pos) = input
            .iter()
            .position(|&b| !matches!(b, 0x20..=0x7E | b'\r' | b'\n'))
        {
            let line = input
                .get(..pos)
                .map_or(0, |head| head.iter().filter(|&&b| b == b'\n').count());
            return Err(SdpError::InvalidByte { line });
        }
        let text = std::str::from_utf8(input).map_err(|_| SdpError::InvalidByte { line: 0 })?;
        let body = text.strip_suffix('\n').unwrap_or(text);

        let mut fields = Fields::default();
        let mut in_media = false;
        for (index, raw) in body.split('\n').enumerate() {
            if index >= limits.max_lines {
                return Err(SdpError::TooManyLines {
                    max: limits.max_lines,
                });
            }
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.contains('\r') {
                return Err(SdpError::BadLineEnding { line: index });
            }
            let max = if line.starts_with(IDENTITY_PREFIX) {
                IDENTITY_PREFIX
                    .len()
                    .saturating_add(limits.max_identity_len)
            } else {
                limits.max_line_len
            };
            if line.len() > max {
                return Err(SdpError::LineTooLong {
                    line: index,
                    len: line.len(),
                    max,
                });
            }
            if index == 0 {
                if line != "v=0" {
                    return Err(SdpError::MissingVersion);
                }
                continue;
            }
            if line.is_empty() {
                return Err(SdpError::EmptyLine { line: index });
            }
            let Some((kind, value)) = line.split_once('=') else {
                return Err(SdpError::Malformed {
                    line: index,
                    what: "line",
                });
            };
            if kind.len() != 1 || !kind.bytes().all(|b| b.is_ascii_lowercase()) {
                return Err(SdpError::Malformed {
                    line: index,
                    what: "line type",
                });
            }
            match kind {
                "v" => return Err(SdpError::Duplicate("v=")),
                "m" => {
                    if in_media {
                        return Err(SdpError::MultipleMedia);
                    }
                    parse_media(value)?;
                    in_media = true;
                }
                "a" => fields.attribute(value, in_media, index, limits)?,
                _ => {}
            }
        }
        if !in_media {
            return Err(SdpError::Missing("m="));
        }
        let remote_max = match fields.max_message_size {
            None => DEFAULT_REMOTE_MAX_MESSAGE_SIZE,
            Some(0) => OUR_MAX_MESSAGE_SIZE,
            Some(n) => n,
        };
        Ok(Self {
            ice_ufrag: fields.ufrag.ok_or(SdpError::Missing("ice-ufrag"))?,
            ice_pwd: fields.pwd.ok_or(SdpError::Missing("ice-pwd"))?,
            fingerprint: fields.fingerprint.ok_or(SdpError::Missing("fingerprint"))?,
            setup: fields.setup.ok_or(SdpError::Missing("setup"))?,
            mid: fields.mid.ok_or(SdpError::Missing("mid"))?,
            sctp_port: fields.sctp_port.ok_or(SdpError::Missing("sctp-port"))?,
            max_message_size: remote_max.min(OUR_MAX_MESSAGE_SIZE),
            candidates: fields.candidates,
            identity: fields.identity,
            ignored_attributes: fields.ignored_attributes,
            ignored_candidates: fields.ignored_candidates,
        })
    }
}

impl Fields {
    fn attribute(
        &mut self,
        attr: &str,
        in_media: bool,
        line: usize,
        limits: &SdpLimits,
    ) -> Result<(), SdpError> {
        let (name, value) = attr.split_once(':').unwrap_or((attr, ""));
        let malformed = |what| SdpError::Malformed { line, what };
        match name {
            "ice-ufrag" => {
                let v = ice_string(value, ICE_UFRAG_LEN).ok_or(malformed("ice-ufrag"))?;
                set_once(&mut self.ufrag, v, "ice-ufrag")
            }
            "ice-pwd" => {
                let v = ice_string(value, ICE_PWD_LEN).ok_or(malformed("ice-pwd"))?;
                set_once(&mut self.pwd, v, "ice-pwd")
            }
            "fingerprint" => {
                let (algorithm, digest) = value.split_once(' ').ok_or(malformed("fingerprint"))?;
                if algorithm != FINGERPRINT_ALGORITHM {
                    return Err(SdpError::UnsupportedFingerprint);
                }
                let fp = Fingerprint::parse_digest(digest).ok_or(malformed("fingerprint"))?;
                set_once(&mut self.fingerprint, fp, "fingerprint")
            }
            "setup" => {
                let setup = match value {
                    "actpass" => Setup::ActPass,
                    "passive" => Setup::Passive,
                    "active" => return Err(SdpError::ActiveSetup),
                    _ => return Err(malformed("setup")),
                };
                set_once(&mut self.setup, setup, "setup")
            }
            "mid" => {
                let valid = in_media
                    && !value.is_empty()
                    && value.len() <= MAX_MID_LEN
                    && value.bytes().all(|b| b.is_ascii_alphanumeric());
                if !valid {
                    return Err(malformed("mid"));
                }
                set_once(&mut self.mid, value.to_string(), "mid")
            }
            "sctp-port" => {
                let port = parse_digits(value, 5)
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|&p| p != 0)
                    .ok_or(malformed("sctp-port"))?;
                set_once(&mut self.sctp_port, port, "sctp-port")
            }
            "max-message-size" => {
                let size = parse_digits(value, 10)
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|&n| n != 1)
                    .ok_or(malformed("max-message-size"))?;
                set_once(&mut self.max_message_size, size, "max-message-size")
            }
            "sctp-init" => Err(SdpError::SctpInit),
            "identity" => {
                let valid = !in_media
                    && !value.is_empty()
                    && value.len() <= limits.max_identity_len
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
                if !valid {
                    return Err(malformed("identity"));
                }
                set_once(&mut self.identity, value.to_string(), "identity")
            }
            "candidate" => {
                match parse_candidate(value, limits.allow_loopback)
                    .map_err(|what| SdpError::Malformed { line, what })?
                {
                    Some(c) if self.candidates.len() < limits.max_candidates => {
                        self.candidates.push(c);
                    }
                    _ => self.ignored_candidates = self.ignored_candidates.saturating_add(1),
                }
                Ok(())
            }
            "group" | "extmap-allow-mixed" | "msid-semantic" | "ice-options"
            | "end-of-candidates" => Ok(()),
            _ => {
                self.ignored_attributes = self.ignored_attributes.saturating_add(1);
                Ok(())
            }
        }
    }
}

fn parse_media(value: &str) -> Result<(), SdpError> {
    let mut parts = value.split(' ');
    let (Some("application"), Some(port), Some("UDP/DTLS/SCTP"), Some("webrtc-datachannel"), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(SdpError::UnsupportedMedia);
    };
    parse_digits(port, 5)
        .and_then(|n| u16::try_from(n).ok())
        .map(|_| ())
        .ok_or(SdpError::UnsupportedMedia)
}

fn is_ice_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'+' || b == b'/'
}

fn ice_string(value: &str, (min, max): (usize, usize)) -> Option<String> {
    let ok = (min..=max).contains(&value.len()) && value.bytes().all(is_ice_char);
    ok.then(|| value.to_string())
}

fn parse_digits(value: &str, max_digits: usize) -> Option<u64> {
    if value.is_empty() || value.len() > max_digits || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

fn parse_candidate(value: &str, allow_loopback: bool) -> Result<Option<Candidate>, &'static str> {
    let mut it = value.split(' ');
    let mut next = |what: &'static str| it.next().filter(|s| !s.is_empty()).ok_or(what);
    let foundation = next("candidate foundation")?;
    if foundation.len() > MAX_FOUNDATION_LEN || !foundation.bytes().all(is_ice_char) {
        return Err("candidate foundation");
    }
    let component = parse_digits(next("candidate component")?, 5).ok_or("candidate component")?;
    let transport = next("candidate transport")?;
    let priority = parse_digits(next("candidate priority")?, 10)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("candidate priority")?;
    let address = next("candidate address")?;
    let port = parse_digits(next("candidate port")?, 5)
        .and_then(|n| u16::try_from(n).ok())
        .ok_or("candidate port")?;
    if next("candidate typ")? != "typ" {
        return Err("candidate typ");
    }
    let kind = next("candidate type")?;
    let mut raddr = None;
    let mut rport = None;
    let mut extensions = 0usize;
    while let Some(name) = it.next() {
        let value = it
            .next()
            .filter(|v| !v.is_empty())
            .ok_or("candidate extension")?;
        if name.is_empty() {
            return Err("candidate extension");
        }
        match name {
            "raddr" => raddr = Some(value),
            "rport" => {
                rport = Some(
                    parse_digits(value, 5)
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or("candidate rport")?,
                );
            }
            _ => {
                extensions = extensions.saturating_add(1);
                if extensions > MAX_CANDIDATE_EXTENSIONS {
                    return Err("candidate extensions");
                }
            }
        }
    }

    let kind = match kind {
        "host" => CandidateKind::Host,
        "srflx" => CandidateKind::ServerReflexive,
        "prflx" => CandidateKind::PeerReflexive,
        _ => return Ok(None),
    };
    if component != 1 || !transport.eq_ignore_ascii_case("udp") || port == 0 {
        return Ok(None);
    }
    let Some(ip) = address
        .parse::<IpAddr>()
        .ok()
        .and_then(|ip| usable_address(ip, allow_loopback))
    else {
        return Ok(None);
    };
    let related = match (raddr.and_then(|a| a.parse::<IpAddr>().ok()), rport) {
        (Some(ip), Some(port)) => Some(SocketAddr::new(ip, port)),
        _ => None,
    };
    Ok(Some(Candidate {
        foundation: foundation.to_string(),
        priority,
        address: SocketAddr::new(ip, port),
        kind,
        related,
    }))
}

pub fn usable_address(ip: IpAddr, allow_loopback: bool) -> Option<IpAddr> {
    let ip = ip.to_canonical();
    if ip.is_unspecified() || ip.is_multicast() || (ip.is_loopback() && !allow_loopback) {
        return None;
    }
    let usable = match ip {
        IpAddr::V4(v4) => !v4.is_broadcast() && v4.octets().first() != Some(&0),
        IpAddr::V6(v6) => v6
            .segments()
            .get(..6)
            .is_none_or(|head| head.iter().any(|s| *s != 0)),
    };
    usable.then_some(ip)
}

#[derive(Clone, PartialEq, Eq)]
pub struct IceCredentials {
    pub ufrag: String,
    pub pwd: String,
}

impl fmt::Debug for IceCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceCredentials")
            .field("ufrag", &self.ufrag)
            .finish_non_exhaustive()
    }
}

impl IceCredentials {
    pub fn generate() -> Result<Self, SdpError> {
        Ok(Self {
            ufrag: random_ice_string(GENERATED_UFRAG_LEN)?,
            pwd: random_ice_string(GENERATED_PWD_LEN)?,
        })
    }
}

fn random_ice_string(len: usize) -> Result<String, SdpError> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|_| SdpError::Random)?;
    Ok(bytes
        .iter()
        .filter_map(|&b| {
            ICE_ALPHABET
                .get(usize::from(b & 0x3F))
                .map(|&c| char::from(c))
        })
        .collect())
}

#[derive(Debug, Clone, Copy)]
pub struct Answer<'a> {
    pub session_id: u64,
    pub ice: &'a IceCredentials,
    pub fingerprint: Fingerprint,
    pub identity: &'a str,
    pub mid: &'a str,
    pub candidates: &'a [Candidate],
}

impl Answer<'_> {
    pub fn to_sdp(&self) -> Result<String, SdpError> {
        if ice_string(&self.ice.ufrag, ICE_UFRAG_LEN).is_none() {
            return Err(SdpError::InvalidLocal("ice-ufrag"));
        }
        if ice_string(&self.ice.pwd, ICE_PWD_LEN).is_none() {
            return Err(SdpError::InvalidLocal("ice-pwd"));
        }
        if self.mid.is_empty()
            || self.mid.len() > MAX_MID_LEN
            || !self.mid.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(SdpError::InvalidLocal("mid"));
        }
        if self.identity.is_empty()
            || self.identity.len() > DEFAULT_MAX_IDENTITY_LEN
            || !self
                .identity
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            return Err(SdpError::InvalidLocal("identity"));
        }
        if self.candidates.is_empty() || self.candidates.len() > MAX_ANSWER_CANDIDATES {
            return Err(SdpError::InvalidLocal("candidates"));
        }
        for c in self.candidates {
            if c.foundation.is_empty()
                || c.foundation.len() > MAX_FOUNDATION_LEN
                || !c.foundation.bytes().all(is_ice_char)
            {
                return Err(SdpError::InvalidLocal("candidate foundation"));
            }
        }
        let default = self
            .candidates
            .iter()
            .find(|c| c.address.is_ipv4())
            .or(self.candidates.first())
            .map(|c| c.address)
            .ok_or(SdpError::InvalidLocal("candidates"))?;
        let family = if default.is_ipv4() { "IP4" } else { "IP6" };

        let mut out = String::with_capacity(1024 + self.identity.len());
        let session_id = self.session_id & 0x7FFF_FFFF_FFFF_FFFF;
        let fmt_err = |_| SdpError::InvalidLocal("format");
        write!(
            out,
            "v=0\r\no=- {session_id} 2 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             a=group:BUNDLE {mid}\r\na=extmap-allow-mixed\r\na=msid-semantic: WMS\r\n\
             a=identity:{identity}\r\n\
             m=application {port} UDP/DTLS/SCTP webrtc-datachannel\r\n\
             c=IN {family} {ip}\r\n",
            mid = self.mid,
            identity = self.identity,
            port = default.port(),
            ip = default.ip(),
        )
        .map_err(fmt_err)?;
        for c in self.candidates {
            write!(
                out,
                "a=candidate:{} 1 udp {} {} {} typ {}",
                c.foundation,
                c.priority,
                c.address.ip(),
                c.address.port(),
                c.kind.as_str()
            )
            .map_err(fmt_err)?;
            if c.kind != CandidateKind::Host {
                let related = c.related.unwrap_or_else(|| {
                    let ip = if c.address.is_ipv4() {
                        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
                    } else {
                        IpAddr::V6(Ipv6Addr::UNSPECIFIED)
                    };
                    SocketAddr::new(ip, 0)
                });
                write!(out, " raddr {} rport {}", related.ip(), related.port()).map_err(fmt_err)?;
            }
            out.push_str("\r\n");
        }
        write!(
            out,
            "a=ice-ufrag:{ufrag}\r\na=ice-pwd:{pwd}\r\na=ice-options:trickle\r\n\
             a=fingerprint:{FINGERPRINT_ALGORITHM} {fp}\r\na=setup:active\r\na=mid:{mid}\r\n\
             a=sctp-port:{SCTP_PORT}\r\na=max-message-size:{OUR_MAX_MESSAGE_SIZE}\r\n",
            ufrag = self.ice.ufrag,
            pwd = self.ice.pwd,
            fp = self.fingerprint.digest_text(),
            mid = self.mid,
        )
        .map_err(fmt_err)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const FP: &str = "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99";

    fn vanilla_offer() -> String {
        format!(
            "v=0\r\n\
o=- 4611686018427387904 2 IN IP4 127.0.0.1\r\n\
s=-\r\n\
t=0 0\r\n\
a=group:BUNDLE 0\r\n\
a=extmap-allow-mixed\r\n\
a=msid-semantic: WMS\r\n\
a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==\r\n\
m=application 50000 UDP/DTLS/SCTP webrtc-datachannel\r\n\
c=IN IP4 192.168.1.100\r\n\
a=candidate:1 1 udp 2122260223 192.168.1.100 50000 typ host generation 0 network-id 1 network-cost 10\r\n\
a=candidate:2 1 udp 2122262783 2001:db8::1 50001 typ host generation 0 network-id 2 network-cost 10\r\n\
a=candidate:3 1 udp 1686052607 203.0.113.50 54321 typ srflx raddr 192.168.1.100 rport 50000\r\n\
a=ice-ufrag:abcd\r\n\
a=ice-pwd:abcdefghijklmnopqrstuvwx\r\n\
a=ice-options:trickle\r\n\
a=fingerprint:sha-256 {FP}\r\n\
a=setup:actpass\r\n\
a=mid:0\r\n\
a=sctp-port:5000\r\n\
a=max-message-size:262144\r\n"
        )
    }

    fn parse(s: &str) -> Result<Offer, SdpError> {
        Offer::parse(s.as_bytes(), &SdpLimits::default())
    }

    fn with(replace: &str, by: &str) -> String {
        vanilla_offer().replace(replace, by)
    }

    #[test]
    fn parses_vanilla_offer() -> TestResult {
        let offer = parse(&vanilla_offer())?;
        assert_eq!(offer.ice_ufrag, "abcd");
        assert_eq!(offer.ice_pwd, "abcdefghijklmnopqrstuvwx");
        assert_eq!(offer.fingerprint.digest_text(), FP);
        assert_eq!(offer.setup, Setup::ActPass);
        assert_eq!(offer.mid, "0");
        assert_eq!(offer.sctp_port, 5000);
        assert_eq!(offer.max_message_size, OUR_MAX_MESSAGE_SIZE);
        assert_eq!(
            offer.identity.as_deref(),
            Some("eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==")
        );
        assert_eq!(offer.candidates.len(), 3);
        let srflx = offer.candidates.get(2).ok_or("candidate")?;
        assert_eq!(srflx.kind, CandidateKind::ServerReflexive);
        assert_eq!(srflx.address, "203.0.113.50:54321".parse()?);
        assert_eq!(srflx.related, Some("192.168.1.100:50000".parse()?));
        assert_eq!(offer.ignored_attributes, 0);
        assert!(!format!("{offer:?}").contains("abcdefghijklmnopqrstuvwx"));
        Ok(())
    }

    #[test]
    fn accepts_lf_only_and_missing_final_newline() -> TestResult {
        let lf = vanilla_offer().replace("\r\n", "\n");
        assert!(parse(&lf).is_ok());
        let trimmed = vanilla_offer();
        assert!(parse(trimmed.trim_end()).is_ok());
        Ok(())
    }

    #[test]
    fn max_message_size_rules() -> TestResult {
        let absent = with("a=max-message-size:262144\r\n", "");
        assert_eq!(
            parse(&absent)?.max_message_size,
            DEFAULT_REMOTE_MAX_MESSAGE_SIZE
        );
        let zero = with("max-message-size:262144", "max-message-size:0");
        assert_eq!(parse(&zero)?.max_message_size, OUR_MAX_MESSAGE_SIZE);
        let small = with("max-message-size:262144", "max-message-size:1200");
        assert_eq!(parse(&small)?.max_message_size, 1200);
        let huge = with("max-message-size:262144", "max-message-size:4294967295");
        assert_eq!(parse(&huge)?.max_message_size, OUR_MAX_MESSAGE_SIZE);
        let one = with("max-message-size:262144", "max-message-size:1");
        assert!(matches!(parse(&one), Err(SdpError::Malformed { .. })));
        let overflow = with("max-message-size:262144", "max-message-size:4294967296");
        assert!(matches!(parse(&overflow), Err(SdpError::Malformed { .. })));
        Ok(())
    }

    #[test]
    fn fingerprint_at_session_level() -> TestResult {
        let moved = with(&format!("a=fingerprint:sha-256 {FP}\r\n"), "")
            .replace("a=group", &format!("a=fingerprint:sha-256 {FP}\r\na=group"));
        assert_eq!(parse(&moved)?.fingerprint.digest_text(), FP);
        Ok(())
    }

    #[test]
    fn hostile_structure() {
        assert_eq!(parse(""), Err(SdpError::MissingVersion));
        assert_eq!(parse("v=1\r\n"), Err(SdpError::MissingVersion));
        assert_eq!(
            parse(&with("s=-\r\n", "s=-\r\nv=0\r\n")),
            Err(SdpError::Duplicate("v="))
        );
        assert_eq!(
            parse(&format!(
                "{}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n",
                vanilla_offer()
            )),
            Err(SdpError::MultipleMedia)
        );
        assert_eq!(
            parse(&with(
                "m=application 50000 UDP/DTLS/SCTP webrtc-datachannel",
                "m=audio 9 UDP/TLS/RTP/SAVPF 111"
            )),
            Err(SdpError::UnsupportedMedia)
        );
        assert_eq!(
            parse(&with(
                "UDP/DTLS/SCTP webrtc-datachannel",
                "UDP/DTLS/SCTP webrtc-datachannel x"
            )),
            Err(SdpError::UnsupportedMedia)
        );
        assert_eq!(
            parse(&with("s=-\r\n", "s=-\r\n\r\n")),
            Err(SdpError::EmptyLine { line: 3 })
        );
        assert_eq!(
            parse(&with("s=-\r\n", "s=-\r\r\n")),
            Err(SdpError::BadLineEnding { line: 2 })
        );
        assert_eq!(
            parse(&with("s=-", "s=\u{7f}")),
            Err(SdpError::InvalidByte { line: 2 })
        );
        assert_eq!(
            parse(&with("s=-", "s=\0")),
            Err(SdpError::InvalidByte { line: 2 })
        );
        assert_eq!(
            parse(&with("s=-", "s=\té")),
            Err(SdpError::InvalidByte { line: 2 })
        );
        assert!(matches!(
            parse(&with("s=-", "S=-")),
            Err(SdpError::Malformed { line: 2, .. })
        ));
        assert!(matches!(
            parse(&with("s=-", "garbage")),
            Err(SdpError::Malformed { line: 2, .. })
        ));
        let no_media = "v=0\r\na=ice-ufrag:abcd\r\n";
        assert_eq!(parse(no_media), Err(SdpError::Missing("m=")));
    }

    #[test]
    fn hostile_sizes() {
        let limits = SdpLimits::default();
        let mut big = vanilla_offer();
        big.push_str(&"a=x\r\n".repeat(limits.max_bytes));
        assert!(matches!(parse(&big), Err(SdpError::TooLarge { .. })));

        let mut many = vanilla_offer();
        many.push_str(&"a=x\r\n".repeat(limits.max_lines));
        assert_eq!(
            parse(&many),
            Err(SdpError::TooManyLines {
                max: limits.max_lines
            })
        );

        let long = with("s=-", &format!("s={}", "a".repeat(limits.max_line_len)));
        assert!(matches!(
            parse(&long),
            Err(SdpError::LineTooLong { line: 2, .. })
        ));

        let id = format!("a=identity:{}", "A".repeat(limits.max_identity_len + 1));
        let long_id = with("a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==", &id);
        assert!(matches!(parse(&long_id), Err(SdpError::LineTooLong { .. })));
        let ok_id = format!("a=identity:{}", "A".repeat(limits.max_identity_len));
        let fits = with("a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==", &ok_id);
        assert!(parse(&fits).is_ok());
    }

    #[test]
    fn required_and_duplicate_attributes() {
        for (line, name) in [
            ("a=ice-ufrag:abcd\r\n", "ice-ufrag"),
            ("a=ice-pwd:abcdefghijklmnopqrstuvwx\r\n", "ice-pwd"),
            ("a=setup:actpass\r\n", "setup"),
            ("a=mid:0\r\n", "mid"),
            ("a=sctp-port:5000\r\n", "sctp-port"),
        ] {
            assert_eq!(parse(&with(line, "")), Err(SdpError::Missing(name)));
            let doubled = format!("{line}{line}");
            assert_eq!(parse(&with(line, &doubled)), Err(SdpError::Duplicate(name)));
        }
        let fp_line = format!("a=fingerprint:sha-256 {FP}\r\n");
        assert_eq!(
            parse(&with(&fp_line, "")),
            Err(SdpError::Missing("fingerprint"))
        );
        let session_ufrag = with("a=group", "a=ice-ufrag:wxyz\r\na=group");
        assert_eq!(parse(&session_ufrag), Err(SdpError::Duplicate("ice-ufrag")));
        let two_ids = with("a=group", "a=identity:QQ==\r\na=group");
        assert_eq!(parse(&two_ids), Err(SdpError::Duplicate("identity")));
    }

    #[test]
    fn hostile_attribute_values() {
        let cases = [
            ("a=ice-ufrag:abcd", "a=ice-ufrag:abc"),
            ("a=ice-ufrag:abcd", "a=ice-ufrag:ab d"),
            ("a=ice-pwd:abcdefghijklmnopqrstuvwx", "a=ice-pwd:short"),
            (
                "a=ice-pwd:abcdefghijklmnopqrstuvwx",
                "a=ice-pwd:abcdefghijklmnopqrstuv\"x",
            ),
            ("a=mid:0", "a=mid:0 1"),
            ("a=mid:0", "a=mid:"),
            ("a=sctp-port:5000", "a=sctp-port:0"),
            ("a=sctp-port:5000", "a=sctp-port:65536"),
            ("a=sctp-port:5000", "a=sctp-port:-1"),
            ("a=setup:actpass", "a=setup:holdconn"),
            (
                "a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==",
                "a=identity:a b",
            ),
            (
                "a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==",
                "a=identity",
            ),
        ];
        for (from, to) in cases {
            assert!(
                matches!(parse(&with(from, to)), Err(SdpError::Malformed { .. })),
                "{to}"
            );
        }
        let lower = FP.to_ascii_lowercase();
        assert!(matches!(
            parse(&with(FP, &lower)),
            Err(SdpError::Malformed { .. })
        ));
        assert!(matches!(
            parse(&with(FP, &FP.replace(':', "-"))),
            Err(SdpError::Malformed { .. })
        ));
        assert!(matches!(
            parse(&with(FP, &FP[..FP.len() - 3])),
            Err(SdpError::Malformed { .. })
        ));
        assert_eq!(
            parse(&with("sha-256", "sha-1")),
            Err(SdpError::UnsupportedFingerprint)
        );
        assert_eq!(
            parse(&with("a=setup:actpass", "a=setup:active")),
            Err(SdpError::ActiveSetup)
        );
        assert_eq!(
            parse(&with("a=mid:0\r\n", "a=mid:0\r\na=sctp-init:AAAA\r\n")),
            Err(SdpError::SctpInit)
        );
        let media_identity = with("a=mid:0\r\n", "a=mid:0\r\na=identity:QQ==\r\n")
            .replace("a=identity:eyJpZHAiOnsiZG9tYWluIjoiYXV0aCJ9fQ==\r\n", "");
        assert!(matches!(
            parse(&media_identity),
            Err(SdpError::Malformed {
                what: "identity",
                ..
            })
        ));
        let session_mid = with("a=group", "a=mid:1\r\na=group");
        assert!(matches!(
            parse(&session_mid),
            Err(SdpError::Malformed { what: "mid", .. })
        ));
        assert_eq!(
            parse(&with("a=setup:actpass", "a=setup:passive")).map(|o| o.setup),
            Ok(Setup::Passive)
        );
    }

    #[test]
    fn candidates_filtering() -> TestResult {
        let extra = [
            "a=candidate:4 1 tcp 1518280447 192.168.1.100 9 typ host tcptype active",
            "a=candidate:5 2 udp 2122260222 192.168.1.100 50002 typ host",
            "a=candidate:6 1 udp 2122260223 abcd.local 50003 typ host",
            "a=candidate:7 1 udp 2122260223 127.0.0.1 50004 typ host",
            "a=candidate:8 1 udp 2122260223 0.0.0.0 50005 typ host",
            "a=candidate:9 1 udp 2122260223 224.0.0.1 50006 typ host",
            "a=candidate:10 1 udp 2122260223 255.255.255.255 50007 typ host",
            "a=candidate:11 1 udp 2122260223 ::1 50008 typ host",
            "a=candidate:12 1 udp 41885439 198.51.100.1 3478 typ relay raddr 0.0.0.0 rport 0",
            "a=candidate:13 1 udp 2122260223 192.168.1.101 0 typ host",
            "a=candidate:14 1 udp 2122260223 fe80::1%eth0 50009 typ host",
            "a=candidate:15 1 udp 2122260223 ::ffff:127.0.0.1 50010 typ host",
            "a=candidate:16 1 udp 2122260223 ::ffff:224.0.0.1 50011 typ host",
            "a=candidate:17 1 udp 2122260223 ::ffff:0.0.0.0 50012 typ host",
            "a=candidate:18 1 udp 2122260223 0.1.2.3 50013 typ host",
            "a=candidate:19 1 udp 2122260223 ::127.0.0.1 50014 typ host",
            "a=candidate:20 1 udp 2122260223 ff02::1 50015 typ host",
            "a=candidate:21 1 udp 2122260223 ::ffff:10.0.0.5 50016 typ host",
            "a=candidate:22 1 udp 2122260223 fe80::1 50017 typ host",
            "a=candidate:23 1 udp 2122260223 169.254.1.1 50018 typ host",
        ]
        .join("\r\n");
        let offer = parse(&with("a=ice-ufrag", &format!("{extra}\r\na=ice-ufrag")))?;
        assert_eq!(offer.ignored_candidates, 17);
        let kept: Vec<SocketAddr> = offer.candidates.iter().map(|c| c.address).collect();
        assert_eq!(
            kept,
            [
                "192.168.1.100:50000",
                "[2001:db8::1]:50001",
                "203.0.113.50:54321",
                "10.0.0.5:50016",
                "[fe80::1]:50017",
                "169.254.1.1:50018",
            ]
            .map(|a| a.parse::<SocketAddr>())
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?
        );

        let loopback = Offer::parse(
            with("192.168.1.100 50000 typ host", "127.0.0.1 50000 typ host").as_bytes(),
            &SdpLimits {
                allow_loopback: true,
                ..SdpLimits::default()
            },
        )?;
        assert_eq!(loopback.candidates.len(), 3);
        let mapped = Offer::parse(
            with(
                "192.168.1.100 50000 typ host",
                "::ffff:127.0.0.1 50000 typ host",
            )
            .as_bytes(),
            &SdpLimits {
                allow_loopback: true,
                ..SdpLimits::default()
            },
        )?;
        assert!(
            mapped
                .candidates
                .iter()
                .any(|c| c.address == SocketAddr::from(([127, 0, 0, 1], 50000)))
        );

        let many: String = (0..20)
            .map(|i| format!("a=candidate:{i} 1 udp 1 10.0.0.{i} 4000 typ host\r\n"))
            .collect();
        let capped = parse(&with("a=ice-ufrag", &format!("{many}a=ice-ufrag")))?;
        assert_eq!(capped.candidates.len(), DEFAULT_MAX_CANDIDATES);
        assert_eq!(capped.ignored_candidates, 23 - DEFAULT_MAX_CANDIDATES);
        Ok(())
    }

    #[test]
    fn hostile_candidates() {
        let bad = [
            "a=candidate:",
            "a=candidate:1",
            "a=candidate:1 1 udp 1 10.0.0.1 4000",
            "a=candidate:1 1 udp 1 10.0.0.1 4000 type host",
            "a=candidate:1 1 udp 4294967296 10.0.0.1 4000 typ host",
            "a=candidate:1 1 udp 1 10.0.0.1 65536 typ host",
            "a=candidate:1 1 udp 1 10.0.0.1 4000 typ host generation",
            "a=candidate:1  1 udp 1 10.0.0.1 4000 typ host",
            "a=candidate:1 1 udp 1 10.0.0.1 4000 typ host ",
            "a=candidate:1 1 udp 1 10.0.0.1 4000 typ srflx raddr 10.0.0.2 rport x",
            "a=candidate:fo\"o 1 udp 1 10.0.0.1 4000 typ host",
            "a=candidate:123456789012345678901234567890123 1 udp 1 10.0.0.1 4000 typ host",
            "a=candidate:1 1 udp 1 10.0.0.1 4000 typ host a 1 b 2 c 3 d 4 e 5 f 6 g 7 h 8 i 9",
        ];
        for line in bad {
            let sdp = with("a=ice-ufrag", &format!("{line}\r\na=ice-ufrag"));
            assert!(
                matches!(parse(&sdp), Err(SdpError::Malformed { .. })),
                "{line}"
            );
        }
        let eight = "a=candidate:1 1 udp 1 10.0.0.1 4000 typ host a 1 b 2 c 3 d 4 e 5 f 6 g 7 h 8 raddr 1.1.1.1 rport 1";
        let sdp = with("a=ice-ufrag", &format!("{eight}\r\na=ice-ufrag"));
        assert!(parse(&sdp).is_ok());
    }

    #[test]
    fn unknown_attributes_are_counted() -> TestResult {
        let sdp = with(
            "a=mid:0\r\n",
            "a=mid:0\r\na=foo:bar\r\na=baz\r\nb=AS:30\r\n",
        );
        assert_eq!(parse(&sdp)?.ignored_attributes, 2);
        Ok(())
    }

    fn answer_fixture() -> (IceCredentials, Vec<Candidate>) {
        let ice = IceCredentials {
            ufrag: "wxyzWXYZ".to_string(),
            pwd: "zyxwvutsrqponmlkjihgfedcb".to_string(),
        };
        let candidates = vec![
            Candidate {
                foundation: "1".to_string(),
                priority: 2_130_706_431,
                address: SocketAddr::from(([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1], 19132)),
                kind: CandidateKind::Host,
                related: None,
            },
            Candidate {
                foundation: "2".to_string(),
                priority: 1_694_498_815,
                address: SocketAddr::from(([203, 0, 113, 7], 19132)),
                kind: CandidateKind::ServerReflexive,
                related: None,
            },
        ];
        (ice, candidates)
    }

    #[test]
    fn builds_answer() -> TestResult {
        let (ice, candidates) = answer_fixture();
        let answer = Answer {
            session_id: u64::MAX,
            ice: &ice,
            fingerprint: Fingerprint([0x11; 32]),
            identity: "eyJhIjoiYiJ9",
            mid: "0",
            candidates: &candidates,
        }
        .to_sdp()?;
        let fp = ["11"; 32].join(":");
        let expected = format!(
            "v=0\r\n\
o=- 9223372036854775807 2 IN IP4 127.0.0.1\r\n\
s=-\r\n\
t=0 0\r\n\
a=group:BUNDLE 0\r\n\
a=extmap-allow-mixed\r\n\
a=msid-semantic: WMS\r\n\
a=identity:eyJhIjoiYiJ9\r\n\
m=application 19132 UDP/DTLS/SCTP webrtc-datachannel\r\n\
c=IN IP4 203.0.113.7\r\n\
a=candidate:1 1 udp 2130706431 2001:db8::1 19132 typ host\r\n\
a=candidate:2 1 udp 1694498815 203.0.113.7 19132 typ srflx raddr 0.0.0.0 rport 0\r\n\
a=ice-ufrag:wxyzWXYZ\r\n\
a=ice-pwd:zyxwvutsrqponmlkjihgfedcb\r\n\
a=ice-options:trickle\r\n\
a=fingerprint:sha-256 {fp}\r\n\
a=setup:active\r\n\
a=mid:0\r\n\
a=sctp-port:5000\r\n\
a=max-message-size:262144\r\n"
        );
        assert_eq!(answer, expected);
        Ok(())
    }

    #[test]
    fn answer_rejects_bad_local_values() {
        let (ice, candidates) = answer_fixture();
        let base = Answer {
            session_id: 1,
            ice: &ice,
            fingerprint: Fingerprint([0; 32]),
            identity: "QQ==",
            mid: "0",
            candidates: &candidates,
        };
        assert!(base.to_sdp().is_ok());
        assert_eq!(
            Answer {
                mid: "0\r\na=x",
                ..base
            }
            .to_sdp(),
            Err(SdpError::InvalidLocal("mid"))
        );
        assert_eq!(
            Answer {
                identity: "a\r\nb",
                ..base
            }
            .to_sdp(),
            Err(SdpError::InvalidLocal("identity"))
        );
        assert_eq!(
            Answer {
                candidates: &[],
                ..base
            }
            .to_sdp(),
            Err(SdpError::InvalidLocal("candidates"))
        );
        let bad_ice = IceCredentials {
            ufrag: "ab".to_string(),
            pwd: ice.pwd.clone(),
        };
        assert_eq!(
            Answer {
                ice: &bad_ice,
                ..base
            }
            .to_sdp(),
            Err(SdpError::InvalidLocal("ice-ufrag"))
        );
    }

    #[test]
    fn generated_credentials_are_valid() -> TestResult {
        let a = IceCredentials::generate()?;
        let b = IceCredentials::generate()?;
        assert!(ice_string(&a.ufrag, ICE_UFRAG_LEN).is_some());
        assert!(ice_string(&a.pwd, ICE_PWD_LEN).is_some());
        assert_eq!(a.ufrag.len(), GENERATED_UFRAG_LEN);
        assert_eq!(a.pwd.len(), GENERATED_PWD_LEN);
        assert_ne!(a, b);
        assert!(!format!("{a:?}").contains(&a.pwd));
        Ok(())
    }
}

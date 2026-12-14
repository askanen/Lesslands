use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::str::FromStr;

pub const MAX_TRUSTED_PROXIES: usize = 64;
pub const PROXY_V2_SIGNATURE: [u8; 12] = *b"\r\n\r\n\0\r\nQUIT\n";
pub const PROXY_V2_FIXED_LEN: usize = 16;
pub const MAX_PROXY_V2_PAYLOAD: usize = 1024;
pub const MAX_PROXY_V2_HEADER: usize = PROXY_V2_FIXED_LEN + MAX_PROXY_V2_PAYLOAD;
pub const MAX_FORWARDED_ADDRESS_LEN: usize = 64;

const VERSION_2: u8 = 0x20;
const COMMAND_LOCAL: u8 = 0x00;
const COMMAND_PROXY: u8 = 0x01;
const FAMILY_UNSPEC: u8 = 0x00;
const FAMILY_INET: u8 = 0x10;
const FAMILY_INET6: u8 = 0x20;
const FAMILY_UNIX: u8 = 0x30;
const MAX_TRANSPORT: u8 = 0x02;
const INET_BLOCK: usize = 12;
const INET6_BLOCK: usize = 36;
const UNIX_BLOCK: usize = 216;
const MAPPED_PREFIX: u8 = 96;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ForwardingHeader {
    #[default]
    ProxyV2,
    XForwardedFor,
}

impl ForwardingHeader {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProxyV2 => "proxy-v2",
            Self::XForwardedFor => "x-forwarded-for",
        }
    }
}

impl FromStr for ForwardingHeader {
    type Err = ProxyConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "proxy-v2" => Ok(Self::ProxyV2),
            "x-forwarded-for" => Ok(Self::XForwardedFor),
            _ => Err(ProxyConfigError::UnknownHeader),
        }
    }
}

impl fmt::Display for ForwardingHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyConfigError {
    InvalidAddress,
    InvalidPrefix,
    TooMany,
    UnknownHeader,
}

impl fmt::Display for ProxyConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAddress => f.write_str("invalid proxy address"),
            Self::InvalidPrefix => f.write_str("invalid proxy prefix length"),
            Self::TooMany => write!(f, "more than {MAX_TRUSTED_PROXIES} trusted proxies"),
            Self::UnknownHeader => f.write_str("proxy header must be proxy-v2 or x-forwarded-for"),
        }
    }
}

impl std::error::Error for ProxyConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub fn new(address: IpAddr, prefix: u8) -> Result<Self, ProxyConfigError> {
        let (address, prefix) = match address {
            IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => (
                    IpAddr::V4(v4),
                    prefix
                        .checked_sub(MAPPED_PREFIX)
                        .ok_or(ProxyConfigError::InvalidPrefix)?,
                ),
                None => (address, prefix),
            },
            IpAddr::V4(_) => (address, prefix),
        };
        let network = match address {
            IpAddr::V4(v4) if prefix <= 32 => {
                IpAddr::V4(Ipv4Addr::from_bits(mask_v4(v4.to_bits(), prefix)))
            }
            IpAddr::V6(v6) if prefix <= 128 => {
                IpAddr::V6(Ipv6Addr::from_bits(mask_v6(v6.to_bits(), prefix)))
            }
            _ => return Err(ProxyConfigError::InvalidPrefix),
        };
        Ok(Self { network, prefix })
    }

    pub fn host(address: IpAddr) -> Self {
        let address = address.to_canonical();
        Self {
            network: address,
            prefix: if address.is_ipv4() { 32 } else { 128 },
        }
    }

    pub fn network(&self) -> IpAddr {
        self.network
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                mask_v4(ip.to_bits(), self.prefix) == net.to_bits()
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                mask_v6(ip.to_bits(), self.prefix) == net.to_bits()
            }
            _ => false,
        }
    }
}

impl FromStr for Cidr {
    type Err = ProxyConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        let (address, prefix) = match s.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (s, None),
        };
        let address: IpAddr = address
            .parse()
            .map_err(|_| ProxyConfigError::InvalidAddress)?;
        let prefix = match prefix {
            None => return Ok(Self::host(address)),
            Some(p) if !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) => p
                .parse::<u8>()
                .map_err(|_| ProxyConfigError::InvalidPrefix)?,
            Some(_) => return Err(ProxyConfigError::InvalidPrefix),
        };
        Self::new(address, prefix)
    }
}

impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.prefix)
    }
}

fn mask_v4(bits: u32, prefix: u8) -> u32 {
    let shift = 32u32.saturating_sub(u32::from(prefix));
    bits & u32::MAX.checked_shl(shift).unwrap_or(0)
}

fn mask_v6(bits: u128, prefix: u8) -> u128 {
    let shift = 128u32.saturating_sub(u32::from(prefix));
    bits & u128::MAX.checked_shl(shift).unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies {
    ranges: Vec<Cidr>,
    header: ForwardingHeader,
}

impl TrustedProxies {
    pub fn new(ranges: Vec<Cidr>, header: ForwardingHeader) -> Result<Self, ProxyConfigError> {
        if ranges.len() > MAX_TRUSTED_PROXIES {
            return Err(ProxyConfigError::TooMany);
        }
        Ok(Self { ranges, header })
    }

    pub fn parse(list: &str, header: ForwardingHeader) -> Result<Self, ProxyConfigError> {
        let mut ranges = Vec::new();
        for item in list
            .split(|c: char| c == ',' || c.is_ascii_whitespace())
            .filter(|s| !s.is_empty())
        {
            if ranges.len() >= MAX_TRUSTED_PROXIES {
                return Err(ProxyConfigError::TooMany);
            }
            ranges.push(item.parse()?);
        }
        Self::new(ranges, header)
    }

    pub fn ranges(&self) -> &[Cidr] {
        &self.ranges
    }

    pub fn header(&self) -> ForwardingHeader {
        self.header
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        self.ranges.iter().any(|r| r.contains(ip))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxySource {
    Client(IpAddr),
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyProgress {
    NeedMore,
    Absent,
    Complete { source: ProxySource, len: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyError {
    Version,
    Command,
    Family,
    TooLarge,
    AddressBlock,
}

impl fmt::Display for ProxyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Version => "PROXY header: unsupported version",
            Self::Command => "PROXY header: unknown command",
            Self::Family => "PROXY header: unknown address family or transport",
            Self::TooLarge => "PROXY header: too large",
            Self::AddressBlock => "PROXY header: address block too short",
        })
    }
}

impl std::error::Error for ProxyError {}

pub fn parse_proxy_v2(input: &[u8]) -> Result<ProxyProgress, ProxyError> {
    let seen = input.len().min(PROXY_V2_SIGNATURE.len());
    if input.get(..seen) != PROXY_V2_SIGNATURE.get(..seen) {
        return Ok(ProxyProgress::Absent);
    }
    let Some(fixed) = input
        .get(..PROXY_V2_FIXED_LEN)
        .and_then(|f| <[u8; PROXY_V2_FIXED_LEN]>::try_from(f).ok())
    else {
        return Ok(ProxyProgress::NeedMore);
    };
    let [.., version_command, family_transport, len_high, len_low] = fixed;
    if version_command & 0xF0 != VERSION_2 {
        return Err(ProxyError::Version);
    }
    let command = version_command & 0x0F;
    if command != COMMAND_LOCAL && command != COMMAND_PROXY {
        return Err(ProxyError::Command);
    }
    let payload = usize::from(u16::from_be_bytes([len_high, len_low]));
    if payload > MAX_PROXY_V2_PAYLOAD {
        return Err(ProxyError::TooLarge);
    }
    let len = PROXY_V2_FIXED_LEN.saturating_add(payload);
    let Some(block) = input.get(PROXY_V2_FIXED_LEN..len) else {
        return Ok(ProxyProgress::NeedMore);
    };
    if command == COMMAND_LOCAL {
        return Ok(ProxyProgress::Complete {
            source: ProxySource::Unknown,
            len,
        });
    }
    if family_transport & 0x0F > MAX_TRANSPORT {
        return Err(ProxyError::Family);
    }
    let source = match family_transport & 0xF0 {
        FAMILY_UNSPEC => ProxySource::Unknown,
        FAMILY_INET => {
            let octets = block
                .get(..4)
                .filter(|_| block.len() >= INET_BLOCK)
                .and_then(|o| <[u8; 4]>::try_from(o).ok())
                .ok_or(ProxyError::AddressBlock)?;
            ProxySource::Client(IpAddr::V4(Ipv4Addr::from(octets)))
        }
        FAMILY_INET6 => {
            let octets = block
                .get(..16)
                .filter(|_| block.len() >= INET6_BLOCK)
                .and_then(|o| <[u8; 16]>::try_from(o).ok())
                .ok_or(ProxyError::AddressBlock)?;
            ProxySource::Client(IpAddr::V6(Ipv6Addr::from(octets)).to_canonical())
        }
        FAMILY_UNIX if block.len() >= UNIX_BLOCK => ProxySource::Unknown,
        FAMILY_UNIX => return Err(ProxyError::AddressBlock),
        _ => return Err(ProxyError::Family),
    };
    Ok(ProxyProgress::Complete { source, len })
}

pub fn last_forwarded_address(value: &[u8]) -> Option<IpAddr> {
    let last = value.rsplit(|&b| b == b',').next()?.trim_ascii();
    if last.is_empty() || last.len() > MAX_FORWARDED_ADDRESS_LEN {
        return None;
    }
    let text = std::str::from_utf8(last).ok()?;
    let ip = if let Ok(ip) = text.parse::<IpAddr>() {
        ip
    } else if let Ok(socket) = text.parse::<SocketAddr>() {
        socket.ip()
    } else {
        text.strip_prefix('[')?
            .strip_suffix(']')?
            .parse::<Ipv6Addr>()
            .map(IpAddr::V6)
            .ok()?
    };
    Some(ip.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn header(command: u8, family: u8, block: &[u8]) -> Vec<u8> {
        let mut out = PROXY_V2_SIGNATURE.to_vec();
        out.push(VERSION_2 | command);
        out.push(family);
        out.extend_from_slice(&u16::try_from(block.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(block);
        out
    }

    #[test]
    fn cidr_parsing_and_matching() -> TestResult {
        let net: Cidr = "10.1.2.3/8".parse()?;
        assert_eq!(net.to_string(), "10.0.0.0/8");
        assert!(net.contains("10.200.0.1".parse()?));
        assert!(net.contains("::ffff:10.0.0.9".parse()?));
        assert!(!net.contains("11.0.0.1".parse()?));
        assert!(!net.contains("::a00:1".parse()?));
        let host: Cidr = "::1".parse()?;
        assert!(host.contains("::1".parse()?));
        assert!(!host.contains("::2".parse()?));
        let mapped: Cidr = "::ffff:192.0.2.0/120".parse()?;
        assert_eq!(mapped.to_string(), "192.0.2.0/24");
        let all: Cidr = "0.0.0.0/0".parse()?;
        assert!(all.contains("203.0.113.1".parse()?));
        let v6: Cidr = "2001:db8::/32".parse()?;
        assert!(v6.contains("2001:db8:ffff::1".parse()?));
        for bad in [
            "10.0.0.0/33",
            "::/129",
            "10.0.0.0/",
            "10.0.0.0/+1",
            "nope",
            "::ffff:1.2.3.4/95",
        ] {
            assert!(bad.parse::<Cidr>().is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn trusted_proxy_lists() -> TestResult {
        let list = TrustedProxies::parse(
            "127.0.0.1, 10.0.0.0/8  ::1",
            ForwardingHeader::XForwardedFor,
        )?;
        assert_eq!(list.ranges().len(), 3);
        assert!(list.contains("10.9.9.9".parse()?));
        assert!(list.contains("::ffff:127.0.0.1".parse()?));
        assert!(!list.contains("192.0.2.1".parse()?));
        assert_eq!(list.header(), ForwardingHeader::XForwardedFor);
        assert!(TrustedProxies::parse("", ForwardingHeader::ProxyV2)?.is_empty());
        let many = vec!["10.0.0.1"; MAX_TRUSTED_PROXIES + 1].join(",");
        assert_eq!(
            TrustedProxies::parse(&many, ForwardingHeader::ProxyV2),
            Err(ProxyConfigError::TooMany)
        );
        assert_eq!("proxy-v2".parse(), Ok(ForwardingHeader::ProxyV2));
        assert_eq!(
            "x-forwarded-for".parse(),
            Ok(ForwardingHeader::XForwardedFor)
        );
        assert!("forwarded".parse::<ForwardingHeader>().is_err());
        Ok(())
    }

    #[test]
    fn proxy_v2_inet_and_inet6() -> TestResult {
        let mut v4 = vec![203, 0, 113, 7, 198, 51, 100, 1, 0x12, 0x34, 0x4A, 0xBC];
        let raw = header(COMMAND_PROXY, FAMILY_INET | 1, &v4);
        let mut with_body = raw.clone();
        with_body.extend_from_slice(b"GET /v1/join HTTP/1.1\r\n");
        assert_eq!(
            parse_proxy_v2(&with_body),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Client(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7))),
                len: raw.len(),
            })
        );
        for cut in 0..raw.len() {
            let prefix = raw.get(..cut).unwrap_or_default();
            assert_eq!(parse_proxy_v2(prefix), Ok(ProxyProgress::NeedMore));
        }
        v4.truncate(8);
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_INET | 1, &v4)),
            Err(ProxyError::AddressBlock)
        );
        let mut v6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 5)
            .octets()
            .to_vec();
        v6.extend_from_slice(&[0; 20]);
        v6.extend_from_slice(&[0x03, 0x00, 0x04, 0x01, 0x02, 0x03, 0x04]);
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_INET6 | 1, &v6)),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Client("2001:db8::5".parse()?),
                len: PROXY_V2_FIXED_LEN + v6.len(),
            })
        );
        let mut mapped = Ipv4Addr::new(192, 0, 2, 9)
            .to_ipv6_mapped()
            .octets()
            .to_vec();
        mapped.extend_from_slice(&[0; 20]);
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_INET6 | 1, &mapped)),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Client(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9))),
                len: PROXY_V2_FIXED_LEN + mapped.len(),
            })
        );
        Ok(())
    }

    #[test]
    fn proxy_v2_local_unspec_unix_and_errors() {
        let local = header(COMMAND_LOCAL, 0, &[]);
        assert_eq!(
            parse_proxy_v2(&local),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Unknown,
                len: PROXY_V2_FIXED_LEN
            })
        );
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_UNSPEC, &[1, 2, 3])),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Unknown,
                len: PROXY_V2_FIXED_LEN + 3
            })
        );
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_UNIX | 1, &[0; UNIX_BLOCK])),
            Ok(ProxyProgress::Complete {
                source: ProxySource::Unknown,
                len: PROXY_V2_FIXED_LEN + UNIX_BLOCK
            })
        );
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_UNIX | 1, &[0; 10])),
            Err(ProxyError::AddressBlock)
        );
        assert_eq!(
            parse_proxy_v2(&header(2, FAMILY_INET | 1, &[0; INET_BLOCK])),
            Err(ProxyError::Command)
        );
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, 0x40 | 1, &[0; INET_BLOCK])),
            Err(ProxyError::Family)
        );
        assert_eq!(
            parse_proxy_v2(&header(COMMAND_PROXY, FAMILY_INET | 3, &[0; INET_BLOCK])),
            Err(ProxyError::Family)
        );
        let mut v1 = local.clone();
        if let Some(version) = v1.get_mut(12) {
            *version = 0x11;
        }
        assert_eq!(parse_proxy_v2(&v1), Err(ProxyError::Version));
        let mut large = PROXY_V2_SIGNATURE.to_vec();
        large.extend_from_slice(&[0x21, 0x11, 0x04, 0x01]);
        assert_eq!(parse_proxy_v2(&large), Err(ProxyError::TooLarge));
        assert_eq!(
            parse_proxy_v2(b"GET / HTTP/1.1\r\n"),
            Ok(ProxyProgress::Absent)
        );
        assert_eq!(
            parse_proxy_v2(b"\r\n\r\n\0\r\nQUIX"),
            Ok(ProxyProgress::Absent)
        );
        assert_eq!(parse_proxy_v2(b"PROXY TCP4 "), Ok(ProxyProgress::Absent));
        assert_eq!(parse_proxy_v2(b""), Ok(ProxyProgress::NeedMore));
    }

    #[test]
    fn forwarded_for_takes_the_last_hop() -> TestResult {
        let parse = |s: &str| last_forwarded_address(s.as_bytes());
        assert_eq!(parse("203.0.113.9"), Some("203.0.113.9".parse()?));
        assert_eq!(
            parse("10.0.0.1, 198.51.100.4"),
            Some("198.51.100.4".parse()?)
        );
        assert_eq!(parse("1.1.1.1,2001:db8::7 "), Some("2001:db8::7".parse()?));
        assert_eq!(parse("[2001:db8::7]:4711"), Some("2001:db8::7".parse()?));
        assert_eq!(parse("[2001:db8::7]"), Some("2001:db8::7".parse()?));
        assert_eq!(parse("192.0.2.1:80"), Some("192.0.2.1".parse()?));
        assert_eq!(parse("::ffff:192.0.2.1"), Some("192.0.2.1".parse()?));
        assert_eq!(parse("198.51.100.4, unknown"), None);
        assert_eq!(parse("198.51.100.4,"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("fe80::1%eth0"), None);
        assert_eq!(parse(&format!("1.1.1.1, {}", "9".repeat(80))), None);
        Ok(())
    }
}

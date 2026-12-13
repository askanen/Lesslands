use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

pub const HEADER_LEN: usize = 20;
pub const MAGIC_COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
pub const MAX_BODY_LEN: usize = 1280;
pub const MAX_ATTRIBUTES: usize = 16;
pub const MAX_USERNAME_LEN: usize = 513;
pub const MAX_DATAGRAM: usize = 1500;
pub const TRANSACTION_LEN: usize = 12;

const BINDING: u16 = 0x0001;
const ATTR_USERNAME: u16 = 0x0006;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const FAMILY_V4: u8 = 0x01;
const FAMILY_V6: u8 = 0x02;

pub type TransactionId = [u8; TRANSACTION_LEN];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Stun,
    Dtls,
    Other,
}

pub fn kind(datagram: &[u8]) -> Kind {
    match datagram.first() {
        Some(0..=3) => Kind::Stun,
        Some(20..=63) => Kind::Dtls,
        _ => Kind::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Request,
    Success,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StunInfo<'a> {
    pub class: Class,
    pub transaction: TransactionId,
    pub username: Option<&'a [u8]>,
    pub mapped: Option<SocketAddr>,
}

impl<'a> StunInfo<'a> {
    pub fn local_ufrag(&self) -> Option<&'a [u8]> {
        let username = self.username?;
        let colon = username.iter().position(|&b| b == b':')?;
        username.get(..colon).filter(|u| !u.is_empty())
    }
}

pub fn inspect(datagram: &[u8]) -> Option<StunInfo<'_>> {
    if datagram.len() < HEADER_LEN || datagram.len() > HEADER_LEN + MAX_BODY_LEN {
        return None;
    }
    let (header, body) = datagram.split_at(HEADER_LEN);
    let message_type = u16::from_be_bytes([*header.first()?, *header.get(1)?]);
    if message_type & 0xC000 != 0 {
        return None;
    }
    let method =
        (message_type & 0x000F) | ((message_type >> 1) & 0x0070) | ((message_type >> 2) & 0x0F80);
    if method != BINDING {
        return None;
    }
    let class = match ((message_type >> 7) & 0x2) | ((message_type >> 4) & 0x1) {
        0 => Class::Request,
        2 => Class::Success,
        3 => Class::Error,
        _ => return None,
    };
    let length = usize::from(u16::from_be_bytes([*header.get(2)?, *header.get(3)?]));
    if length != body.len() || length % 4 != 0 || header.get(4..8)? != MAGIC_COOKIE {
        return None;
    }
    let transaction: TransactionId = header.get(8..HEADER_LEN)?.try_into().ok()?;

    let mut username = None;
    let mut mapped = None;
    let mut rest = body;
    let mut count = 0usize;
    while !rest.is_empty() {
        count = count.saturating_add(1);
        if count > MAX_ATTRIBUTES {
            return None;
        }
        let kind = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]);
        let len = usize::from(u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]));
        let value = rest.get(4..4usize.checked_add(len)?)?;
        let padded = len.checked_add(3)? & !3;
        rest = rest.get(4usize.checked_add(padded)?..)?;
        match kind {
            ATTR_USERNAME => {
                if username.is_some() || value.is_empty() || value.len() > MAX_USERNAME_LEN {
                    return None;
                }
                username = Some(value);
            }
            ATTR_XOR_MAPPED_ADDRESS => {
                if mapped.is_some() {
                    return None;
                }
                mapped = Some(xor_address(value, &transaction)?);
            }
            _ => {}
        }
    }
    if class == Class::Request && username.is_none() {
        return None;
    }
    Some(StunInfo {
        class,
        transaction,
        username,
        mapped,
    })
}

fn xor_address(value: &[u8], transaction: &TransactionId) -> Option<SocketAddr> {
    let family = *value.get(1)?;
    let port = u16::from_be_bytes([*value.get(2)?, *value.get(3)?]) ^ 0x2112;
    let mut key = [0u8; 16];
    for (dst, src) in key.iter_mut().zip(MAGIC_COOKIE.iter().chain(transaction)) {
        *dst = *src;
    }
    let ip = match (family, value.len()) {
        (FAMILY_V4, 8) => {
            let mut octets = [0u8; 4];
            for ((dst, src), k) in octets.iter_mut().zip(value.get(4..8)?).zip(key) {
                *dst = src ^ k;
            }
            IpAddr::V4(Ipv4Addr::from(octets))
        }
        (FAMILY_V6, 20) => {
            let mut octets = [0u8; 16];
            for ((dst, src), k) in octets.iter_mut().zip(value.get(4..20)?).zip(key) {
                *dst = src ^ k;
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(message_type: u16, attributes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (kind, value) in attributes {
            body.extend_from_slice(&kind.to_be_bytes());
            body.extend_from_slice(&u16::try_from(value.len()).unwrap_or(0).to_be_bytes());
            body.extend_from_slice(value);
            while body.len() % 4 != 0 {
                body.push(0);
            }
        }
        let mut out = message_type.to_be_bytes().to_vec();
        out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&MAGIC_COOKIE);
        out.extend_from_slice(&[7; TRANSACTION_LEN]);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn classifies_by_first_byte() {
        assert_eq!(kind(&[0]), Kind::Stun);
        assert_eq!(kind(&[22, 0xFE]), Kind::Dtls);
        assert_eq!(kind(&[0x80, 0x60]), Kind::Other);
        assert_eq!(kind(&[]), Kind::Other);
        assert_eq!(kind(&[64]), Kind::Other);
    }

    #[test]
    fn reads_binding_request_username() {
        let m = message(
            0x0001,
            &[(ATTR_USERNAME, b"ours:theirs"), (0x0024, &[0, 0, 0, 1])],
        );
        let info = inspect(&m);
        assert_eq!(info.and_then(|i| i.local_ufrag()), Some(&b"ours"[..]));
        assert_eq!(info.map(|i| i.class), Some(Class::Request));
    }

    #[test]
    fn reads_xor_mapped_addresses() {
        let v4 = [
            0,
            FAMILY_V4,
            0x21 ^ 0x12,
            0x12 ^ 0x34,
            0x21 ^ 192,
            0x12,
            0xA4 ^ 2,
            0x42 ^ 1,
        ];
        let m = message(0x0101, &[(ATTR_XOR_MAPPED_ADDRESS, &v4)]);
        let info = inspect(&m);
        assert_eq!(info.map(|i| i.class), Some(Class::Success));
        assert_eq!(
            info.and_then(|i| i.mapped),
            Some(SocketAddr::from(([192, 0, 2, 1], 0x1234)))
        );
        let mut v6 = vec![0, FAMILY_V6, 0, 0];
        let key: Vec<u8> = MAGIC_COOKIE
            .iter()
            .chain(&[7; TRANSACTION_LEN])
            .copied()
            .collect();
        v6.extend(key.iter().map(|k| k ^ 0x20));
        let m = message(0x0101, &[(ATTR_XOR_MAPPED_ADDRESS, &v6)]);
        let info = inspect(&m);
        assert_eq!(
            info.and_then(|i| i.mapped),
            Some(SocketAddr::new(
                IpAddr::V6(Ipv6Addr::from([0x20; 16])),
                0x2112
            ))
        );
    }

    #[test]
    fn rejects_hostile_messages() {
        let ok = message(0x0001, &[(ATTR_USERNAME, b"a:b")]);
        assert!(inspect(&ok).is_some());
        assert!(inspect(&message(0x0011, &[(ATTR_USERNAME, b"a:b")])).is_none());
        assert!(inspect(&message(0x0002, &[(ATTR_USERNAME, b"a:b")])).is_none());
        assert!(inspect(&message(0x0001, &[])).is_none());
        assert!(
            inspect(&message(
                0x0001,
                &[(ATTR_USERNAME, b"a:b"), (ATTR_USERNAME, b"a:b")]
            ))
            .is_none()
        );
        let mut bad_cookie = ok.clone();
        if let Some(b) = bad_cookie.get_mut(4) {
            *b = 0;
        }
        assert!(inspect(&bad_cookie).is_none());
        let mut bad_len = ok.clone();
        bad_len.push(0);
        assert!(inspect(&bad_len).is_none());
        let long = vec![b'a'; MAX_USERNAME_LEN + 1];
        assert!(inspect(&message(0x0001, &[(ATTR_USERNAME, &long)])).is_none());
        let many: Vec<(u16, &[u8])> = (0..=MAX_ATTRIBUTES).map(|_| (0x8000, &b""[..])).collect();
        let mut attrs = vec![(ATTR_USERNAME, &b"a:b"[..])];
        attrs.extend(many);
        assert!(inspect(&message(0x0001, &attrs)).is_none());
        let mut truncated = message(0x0001, &[(ATTR_USERNAME, b"a:b")]);
        if let Some(b) = truncated.get_mut(23) {
            *b = 200;
        }
        assert!(inspect(&truncated).is_none());
        assert!(inspect(&[0; 19]).is_none());
        assert!(inspect(&vec![0; HEADER_LEN + MAX_BODY_LEN + 4]).is_none());
        let no_colon = message(0x0001, &[(ATTR_USERNAME, b"abc")]);
        assert_eq!(inspect(&no_colon).and_then(|i| i.local_ufrag()), None);
        let empty_local = message(0x0001, &[(ATTR_USERNAME, b":abc")]);
        assert_eq!(inspect(&empty_local).and_then(|i| i.local_ufrag()), None);
    }
}

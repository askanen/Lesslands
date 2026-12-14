use std::borrow::Cow;

use lesslands_proto::batch::{self, BatchLimits};
use lesslands_proto::compression::{self, DEFAULT_LEVEL};
use lesslands_proto::packets::ServerPacket;
use lesslands_proto::{DecodeError, EncodeError, Writer};

pub const MAX_PACKETS_PER_BATCH: usize = 812;
pub const PRE_LOGIN_LIMIT: usize = 256 * 1024;
pub const LOGIN_LIMIT: usize = 2 * 1024 * 1024;
pub const PLAY_LIMIT: usize = 1024 * 1024;
pub const MAX_OUTGOING_BATCH: usize = 512 * 1024;
pub const MIN_INFLATE_BURST: usize = LOGIN_LIMIT + PRE_LOGIN_LIMIT;
pub const DEFLATE_MAX_RATIO: usize = 1032;
pub const DEFLATE_SLACK: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Off,
    On { threshold: u16 },
}

pub fn decode_batch(
    message: &[u8],
    compression: Compression,
    max_len: usize,
) -> Result<Cow<'_, [u8]>, DecodeError> {
    match compression {
        Compression::Off if message.len() > max_len => Err(DecodeError::LengthTooLarge {
            len: message.len() as u64,
            max: max_len,
        }),
        Compression::Off => Ok(Cow::Borrowed(message)),
        Compression::On { .. } => compression::decompress(message, max_len),
    }
}

pub fn inflate_reserve(message: &[u8], compression: Compression, max_len: usize) -> usize {
    match (compression, message.split_first()) {
        (Compression::Off, _) => message.len().min(max_len),
        (Compression::On { .. }, Some((&compression::ALGORITHM_FLATE, body))) => body
            .len()
            .saturating_mul(DEFLATE_MAX_RATIO)
            .saturating_add(DEFLATE_SLACK)
            .min(max_len),
        (Compression::On { .. }, Some((_, body))) => body.len().min(max_len),
        (Compression::On { .. }, None) => 0,
    }
}

pub fn split(payload: &[u8], max_len: usize) -> Result<Vec<&[u8]>, DecodeError> {
    batch::split(
        payload,
        BatchLimits {
            max_packets: MAX_PACKETS_PER_BATCH,
            max_packet_len: max_len,
        },
    )
}

pub fn encode_packet(packet: &ServerPacket) -> Result<Vec<u8>, EncodeError> {
    let mut w = Writer::new();
    packet.encode(&mut w)?;
    Ok(w.into_inner())
}

pub fn encode_batches(
    packets: &[Vec<u8>],
    compression: Compression,
) -> Result<Vec<Vec<u8>>, EncodeError> {
    let mut messages = Vec::new();
    let mut start = 0;
    while start < packets.len() {
        let mut end = start;
        let mut size = 0usize;
        while let Some(p) = packets.get(end) {
            let next = size.saturating_add(p.len()).saturating_add(5);
            if end > start && (next > MAX_OUTGOING_BATCH || end - start >= MAX_PACKETS_PER_BATCH) {
                break;
            }
            size = next;
            end += 1;
        }
        let group = packets.get(start..end).unwrap_or_default();
        let body = batch::join(group.iter().map(Vec::as_slice))?;
        messages.push(match compression {
            Compression::Off => body,
            Compression::On { threshold } => compression::compress(&body, threshold, DEFAULT_LEVEL),
        });
        start = end;
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_proto::packets::login::PlayStatusKind;
    use lesslands_proto::packets::{PlayStatus, ServerPacket};

    #[test]
    fn batches_round_trip_with_and_without_compression() -> Result<(), Box<dyn std::error::Error>> {
        let packet = encode_packet(&ServerPacket::from(PlayStatus {
            status: PlayStatusKind::PlayerSpawn,
        }))?;
        let packets = vec![packet.clone(); 3];
        for mode in [
            Compression::Off,
            Compression::On { threshold: 1 },
            Compression::On { threshold: 0 },
        ] {
            let messages = encode_batches(&packets, mode)?;
            assert_eq!(messages.len(), 1);
            let message = messages.first().ok_or("no message")?;
            let payload = decode_batch(message, mode, PLAY_LIMIT)?;
            let split = split(&payload, PLAY_LIMIT)?;
            assert_eq!(split, vec![packet.as_slice(); 3]);
        }
        Ok(())
    }

    #[test]
    fn large_outputs_are_split() -> Result<(), Box<dyn std::error::Error>> {
        let packets = vec![vec![7u8; 200 * 1024]; 5];
        let messages = encode_batches(&packets, Compression::Off)?;
        assert_eq!(messages.len(), 3);
        let many = vec![vec![1u8]; MAX_PACKETS_PER_BATCH + 1];
        assert_eq!(encode_batches(&many, Compression::Off)?.len(), 2);
        assert!(encode_batches(&[], Compression::Off)?.is_empty());
        Ok(())
    }

    #[test]
    fn the_reserve_covers_the_worst_inflate_and_stays_under_the_stage_limit()
    -> Result<(), Box<dyn std::error::Error>> {
        let on = Compression::On { threshold: 1 };
        let pattern: Vec<u8> = (0..LOGIN_LIMIT - 64)
            .map(|i| if i % 2 == 0 { 0x5A } else { 0xA5 })
            .collect();
        let zeros = vec![0u8; LOGIN_LIMIT - 64];
        for body in [pattern, zeros] {
            let message = compression::compress(&body, 1, 10);
            let reserve = inflate_reserve(&message, on, LOGIN_LIMIT);
            assert!(reserve >= body.len());
            assert!(reserve <= LOGIN_LIMIT);
            assert_eq!(decode_batch(&message, on, reserve)?.len(), body.len());
        }
        let small = compression::compress(&[7u8; 300], 1, 6);
        let reserve = inflate_reserve(&small, on, PLAY_LIMIT);
        assert!((300..PLAY_LIMIT).contains(&reserve));
        assert_eq!(inflate_reserve(&[0xFF, 1, 2, 3], on, PLAY_LIMIT), 3);
        assert_eq!(inflate_reserve(&[], on, PLAY_LIMIT), 0);
        assert_eq!(inflate_reserve(&[0; 40], Compression::Off, 32), 32);
        Ok(())
    }

    #[test]
    fn caps_hold_before_compression_starts() {
        assert!(matches!(
            decode_batch(&[0; 33], Compression::Off, 32),
            Err(DecodeError::LengthTooLarge { len: 33, max: 32 })
        ));
    }
}

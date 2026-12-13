use std::borrow::Cow;

use miniz_oxide::inflate::{self, TINFLStatus};

use crate::io::DecodeError;

pub const ALGORITHM_FLATE: u8 = 0x00;
pub const ALGORITHM_NONE: u8 = 0xFF;
pub const DEFAULT_LEVEL: u8 = 6;

pub fn compress(body: &[u8], threshold: u16, level: u8) -> Vec<u8> {
    if threshold == 0 || body.len() < usize::from(threshold) {
        let mut out = Vec::with_capacity(body.len().saturating_add(1));
        out.push(ALGORITHM_NONE);
        out.extend_from_slice(body);
        return out;
    }
    let deflated = miniz_oxide::deflate::compress_to_vec(body, level.min(10));
    let mut out = Vec::with_capacity(deflated.len().saturating_add(1));
    out.push(ALGORITHM_FLATE);
    out.extend_from_slice(&deflated);
    out
}

pub fn decompress(message: &[u8], max_len: usize) -> Result<Cow<'_, [u8]>, DecodeError> {
    let (&algorithm, body) = message.split_first().ok_or(DecodeError::UnexpectedEnd {
        needed: 1,
        remaining: 0,
    })?;
    match algorithm {
        ALGORITHM_NONE if body.len() > max_len => Err(DecodeError::LengthTooLarge {
            len: body.len() as u64,
            max: max_len,
        }),
        ALGORITHM_NONE => Ok(Cow::Borrowed(body)),
        ALGORITHM_FLATE if body.is_empty() => Err(DecodeError::InvalidValue("deflate stream")),
        ALGORITHM_FLATE => inflate::decompress_to_vec_with_limit(body, max_len)
            .map(Cow::Owned)
            .map_err(|e| match e.status {
                TINFLStatus::HasMoreOutput => DecodeError::LengthTooLarge {
                    len: (max_len as u64).saturating_add(1),
                    max: max_len,
                },
                _ => DecodeError::InvalidValue("deflate stream"),
            }),
        _ => Err(DecodeError::InvalidValue("compression algorithm")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 7) as u8).collect()
    }

    #[test]
    fn small_bodies_stay_plain() {
        let body = sample(10);
        let message = compress(&body, 256, DEFAULT_LEVEL);
        assert_eq!(message.first(), Some(&ALGORITHM_NONE));
        assert_eq!(decompress(&message, 64), Ok(Cow::Borrowed(body.as_slice())));
    }

    #[test]
    fn threshold_zero_never_compresses() {
        let body = sample(4096);
        let message = compress(&body, 0, DEFAULT_LEVEL);
        assert_eq!(message.first(), Some(&ALGORITHM_NONE));
        assert_eq!(message.len(), body.len() + 1);
    }

    #[test]
    fn large_bodies_round_trip_through_deflate() {
        let body = sample(100_000);
        let message = compress(&body, 256, DEFAULT_LEVEL);
        assert_eq!(message.first(), Some(&ALGORITHM_FLATE));
        assert!(message.len() < body.len() / 10);
        assert_eq!(
            decompress(&message, body.len()).map(Cow::into_owned),
            Ok(body)
        );
    }

    #[test]
    fn bombs_stop_at_the_cap() {
        let body = vec![0u8; 8 * 1024 * 1024];
        let message = compress(&body, 1, DEFAULT_LEVEL);
        assert!(message.len() < 64 * 1024);
        assert_eq!(
            decompress(&message, 1024 * 1024),
            Err(DecodeError::LengthTooLarge {
                len: 1024 * 1024 + 1,
                max: 1024 * 1024
            })
        );
        assert!(decompress(&message, body.len()).is_ok());
    }

    #[test]
    fn plain_bodies_obey_the_cap() {
        let mut message = vec![ALGORITHM_NONE];
        message.extend_from_slice(&[1; 33]);
        assert_eq!(
            decompress(&message, 32),
            Err(DecodeError::LengthTooLarge { len: 33, max: 32 })
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(
            decompress(&[], 16),
            Err(DecodeError::UnexpectedEnd {
                needed: 1,
                remaining: 0
            })
        );
        assert_eq!(
            decompress(&[ALGORITHM_FLATE], 16),
            Err(DecodeError::InvalidValue("deflate stream"))
        );
        assert_eq!(
            decompress(&[ALGORITHM_FLATE, 0xFF, 0xFF, 0xFF], 16),
            Err(DecodeError::InvalidValue("deflate stream"))
        );
        for algorithm in [0x01, 0x02, 0x7F] {
            assert_eq!(
                decompress(&[algorithm, 1, 2, 3], 16),
                Err(DecodeError::InvalidValue("compression algorithm"))
            );
        }
        let truncated = compress(&sample(1000), 1, DEFAULT_LEVEL);
        let cut = truncated.get(..truncated.len() / 2).unwrap_or_default();
        assert_eq!(
            decompress(cut, 4096),
            Err(DecodeError::InvalidValue("deflate stream"))
        );
    }

    #[test]
    fn zero_cap_accepts_only_empty_bodies() {
        let empty = compress(&[], 1, DEFAULT_LEVEL);
        assert_eq!(empty.first(), Some(&ALGORITHM_NONE));
        let deflated_empty = {
            let mut m = vec![ALGORITHM_FLATE];
            m.extend(miniz_oxide::deflate::compress_to_vec(&[], DEFAULT_LEVEL));
            m
        };
        assert_eq!(decompress(&deflated_empty, 0), Ok(Cow::Owned(Vec::new())));
        let one = compress(&[1, 2, 3], 1, DEFAULT_LEVEL);
        assert!(decompress(&one, 0).is_err());
    }
}

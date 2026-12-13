use base64ct::{Base64, Base64Unpadded, Base64UrlUnpadded, Encoding};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    TooLong,
    Invalid,
}

pub(crate) fn padded_len(decoded: usize) -> usize {
    decoded.div_ceil(3).saturating_mul(4)
}

fn decode<E: Encoding>(s: &str, max_decoded: usize) -> Result<Vec<u8>, Error> {
    if s.len() > padded_len(max_decoded) {
        return Err(Error::TooLong);
    }
    let bytes = E::decode_vec(s).map_err(|_| Error::Invalid)?;
    if bytes.len() > max_decoded {
        return Err(Error::TooLong);
    }
    Ok(bytes)
}

pub(crate) fn url(s: &str, max_decoded: usize) -> Result<Vec<u8>, Error> {
    decode::<Base64UrlUnpadded>(s, max_decoded)
}

pub(crate) fn standard(s: &str, max_decoded: usize) -> Result<Vec<u8>, Error> {
    decode::<Base64>(s, max_decoded)
}

pub(crate) fn standard_any_padding(s: &str, max_decoded: usize) -> Result<Vec<u8>, Error> {
    if s.ends_with('=') {
        decode::<Base64>(s, max_decoded)
    } else {
        decode::<Base64Unpadded>(s, max_decoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_within_bounds() {
        assert_eq!(url("aGk", 2), Ok(b"hi".to_vec()));
        assert_eq!(url("aGk", 1), Err(Error::TooLong));
        assert_eq!(url("aGk=", 2), Err(Error::Invalid));
        assert_eq!(url("a+k", 2), Err(Error::Invalid));
        assert_eq!(standard("aGk=", 2), Ok(b"hi".to_vec()));
        assert_eq!(standard("aGk", 2), Err(Error::Invalid));
        assert_eq!(standard("", 2), Ok(Vec::new()));
        assert_eq!(standard_any_padding("aGk", 2), Ok(b"hi".to_vec()));
        assert_eq!(standard_any_padding("aGk=", 2), Ok(b"hi".to_vec()));
        assert_eq!(standard(&"A".repeat(1 << 20), 16), Err(Error::TooLong));
    }
}

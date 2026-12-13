use super::common::wire_enum;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestNetworkSettings {
    pub client_protocol: i32,
}

impl Packet for RequestNetworkSettings {
    const ID: u32 = 193;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            client_protocol: r.i32_be()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i32_be(self.client_protocol);
        Ok(())
    }
}

wire_enum!(CompressionAlgorithm: u16 {
    Flate = 0,
    Disabled = 0xFFFF,
});

wire_enum!(SctpRecoveryProfile: u8 {
    Default = 0,
    Fast = 1,
    Balanced = 2,
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetworkSettings {
    pub compression_threshold: u16,
    pub compression_algorithm: CompressionAlgorithm,
    pub client_throttle: bool,
    pub client_throttle_threshold: u8,
    pub client_throttle_scalar: f32,
    pub sctp_recovery_profile: SctpRecoveryProfile,
}

impl Packet for NetworkSettings {
    const ID: u32 = 143;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            compression_threshold: r.u16_le()?,
            compression_algorithm: CompressionAlgorithm::from_raw(r.u16_le()?)?,
            client_throttle: r.bool()?,
            client_throttle_threshold: r.u8()?,
            client_throttle_scalar: r.f32_le()?,
            sctp_recovery_profile: SctpRecoveryProfile::from_raw(r.u8()?)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.u16_le(self.compression_threshold);
        w.u16_le(self.compression_algorithm.to_raw());
        w.bool(self.client_throttle);
        w.u8(self.client_throttle_threshold);
        w.f32_le(self.client_throttle_scalar);
        w.u8(self.sctp_recovery_profile.to_raw());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn request_network_settings_is_big_endian() {
        let bytes = round_trip(&RequestNetworkSettings {
            client_protocol: 2259,
        });
        assert_eq!(bytes, [0, 0, 0x08, 0xD3]);
    }

    #[test]
    fn network_settings_round_trip() {
        let bytes = round_trip(&NetworkSettings {
            compression_threshold: 256,
            compression_algorithm: CompressionAlgorithm::Flate,
            client_throttle: false,
            client_throttle_threshold: 0,
            client_throttle_scalar: 0.0,
            sctp_recovery_profile: SctpRecoveryProfile::Fast,
        });
        assert_eq!(bytes.len(), 11);
    }

    #[test]
    fn network_settings_rejects_snappy_and_unknown_profile() {
        let snappy = [0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            decode_body::<NetworkSettings>(&snappy),
            Err(DecodeError::InvalidValue("CompressionAlgorithm"))
        );
        let profile = [0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 3];
        assert_eq!(
            decode_body::<NetworkSettings>(&profile),
            Err(DecodeError::InvalidValue("SctpRecoveryProfile"))
        );
    }
}

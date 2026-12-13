use super::common::{read_string, wire_enum};
use super::limits::MAX_VIOLATION_CONTEXT_LEN;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkStackLatency {
    pub timestamp: i64,
    pub needs_response: bool,
}

impl Packet for NetworkStackLatency {
    const ID: u32 = 115;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            timestamp: r.i64_le()?,
            needs_response: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i64_le(self.timestamp);
        w.bool(self.needs_response);
        Ok(())
    }
}

wire_enum!(ViolationType: i32 {
    Unknown = -1,
    Malformed = 0,
});

wire_enum!(ViolationSeverity: i32 {
    Unknown = -1,
    Warning = 0,
    FinalWarning = 1,
    TerminatingConnection = 2,
});

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketViolationWarning {
    pub violation_type: ViolationType,
    pub severity: ViolationSeverity,
    pub packet_id: i32,
    pub context: String,
}

impl Packet for PacketViolationWarning {
    const ID: u32 = 156;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            violation_type: ViolationType::from_raw(r.var_i32()?)?,
            severity: ViolationSeverity::from_raw(r.var_i32()?)?,
            packet_id: r.var_i32()?,
            context: read_string(r, MAX_VIOLATION_CONTEXT_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.violation_type.to_raw());
        w.var_i32(self.severity.to_raw());
        w.var_i32(self.packet_id);
        w.string(&self.context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn latency_round_trip() {
        let bytes = round_trip(&NetworkStackLatency {
            timestamp: -5,
            needs_response: true,
        });
        assert_eq!(bytes.len(), 9);
    }

    #[test]
    fn violation_warning_round_trip_and_bounds() {
        round_trip(&PacketViolationWarning {
            violation_type: ViolationType::Malformed,
            severity: ViolationSeverity::FinalWarning,
            packet_id: 144,
            context: "bad".into(),
        });
        assert_eq!(
            decode_body::<PacketViolationWarning>(&[2, 0, 0, 0]),
            Err(DecodeError::InvalidValue("ViolationType"))
        );
        assert_eq!(
            decode_body::<PacketViolationWarning>(&[0, 6, 0, 0]),
            Err(DecodeError::InvalidValue("ViolationSeverity"))
        );
        let mut w = Writer::new();
        w.bytes(&[0, 0, 0]);
        w.var_u32(MAX_VIOLATION_CONTEXT_LEN as u32 + 1);
        assert!(matches!(
            decode_body::<PacketViolationWarning>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }
}

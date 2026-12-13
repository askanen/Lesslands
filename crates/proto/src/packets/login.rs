use super::common::{read_bytes, read_string, wire_enum};
use super::limits::{MAX_DISCONNECT_MESSAGE_LEN, MAX_HANDSHAKE_JWT_LEN, MAX_LOGIN_REQUEST_LEN};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub client_protocol: i32,
    pub connection_request: Vec<u8>,
}

impl Packet for Login {
    const ID: u32 = 1;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            client_protocol: r.i32_be()?,
            connection_request: read_bytes(r, MAX_LOGIN_REQUEST_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i32_be(self.client_protocol);
        w.byte_array(&self.connection_request)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerToClientHandshake {
    pub jwt: Vec<u8>,
}

impl Packet for ServerToClientHandshake {
    const ID: u32 = 3;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            jwt: read_bytes(r, MAX_HANDSHAKE_JWT_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.byte_array(&self.jwt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientToServerHandshake;

impl Packet for ClientToServerHandshake {
    const ID: u32 = 4;

    fn decode(_: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self)
    }

    fn encode(&self, _: &mut Writer) -> Result<(), EncodeError> {
        Ok(())
    }
}

wire_enum!(PlayStatusKind: i32 {
    LoginSuccess = 0,
    LoginFailedClient = 1,
    LoginFailedServer = 2,
    PlayerSpawn = 3,
    LoginFailedInvalidTenant = 4,
    LoginFailedEduToVanilla = 5,
    LoginFailedVanillaToEdu = 6,
    LoginFailedServerFull = 7,
    LoginFailedEditorToVanilla = 8,
    LoginFailedVanillaToEditor = 9,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayStatus {
    pub status: PlayStatusKind,
}

impl Packet for PlayStatus {
    const ID: u32 = 2;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            status: PlayStatusKind::from_raw(r.i32_be()?)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i32_be(self.status.to_raw());
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisconnectReason(i32);

impl DisconnectReason {
    pub const UNKNOWN: Self = Self(0);
    pub const SERVER_FULL: Self = Self(25);
    pub const TIMEOUT: Self = Self(32);
    pub const OUTDATED_SERVER: Self = Self(34);
    pub const OUTDATED_CLIENT: Self = Self(35);
    pub const NO_REASON: Self = Self(40);
    pub const INVALID_PLAYER: Self = Self(42);
    pub const NOT_AUTHENTICATED: Self = Self(46);
    pub const KICKED: Self = Self(55);
    pub const SHUTDOWN: Self = Self(68);
    pub const SUB_CLIENT_LOGIN_DISABLED: Self = Self(116);
    pub const INVALID_NAME: Self = Self(143);
    pub const EXPIRED_TOKEN: Self = Self(144);
    pub const BROKEN_DATA: Self = Self(159);

    const MAX: i32 = 159;

    pub fn from_raw(raw: i32) -> Result<Self, DecodeError> {
        if (0..=Self::MAX).contains(&raw) {
            Ok(Self(raw))
        } else {
            Err(DecodeError::InvalidValue("DisconnectReason"))
        }
    }

    pub const fn to_raw(self) -> i32 {
        self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisconnectMessage {
    pub message: String,
    pub filtered_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disconnect {
    pub reason: DisconnectReason,
    pub message: Option<DisconnectMessage>,
}

impl Packet for Disconnect {
    const ID: u32 = 5;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let reason = DisconnectReason::from_raw(r.var_i32()?)?;
        let message = match r.var_u32()? {
            0 => Some(DisconnectMessage {
                message: read_string(r, MAX_DISCONNECT_MESSAGE_LEN)?,
                filtered_message: read_string(r, MAX_DISCONNECT_MESSAGE_LEN)?,
            }),
            1 => None,
            _ => return Err(DecodeError::InvalidValue("disconnect message skipped")),
        };
        Ok(Self { reason, message })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.reason.to_raw());
        match &self.message {
            Some(m) => {
                w.var_u32(0);
                w.string(&m.message)?;
                w.string(&m.filtered_message)
            }
            None => {
                w.var_u32(1);
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn login_round_trip_and_bound() {
        round_trip(&Login {
            client_protocol: 2259,
            connection_request: b"{}".to_vec(),
        });
        let mut w = Writer::new();
        w.i32_be(2259);
        w.var_u32(MAX_LOGIN_REQUEST_LEN as u32 + 1);
        assert!(matches!(
            decode_body::<Login>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn handshakes_round_trip() {
        round_trip(&ServerToClientHandshake {
            jwt: b"a.b.c".to_vec(),
        });
        assert_eq!(round_trip(&ClientToServerHandshake), Vec::<u8>::new());
        assert_eq!(
            decode_body::<ClientToServerHandshake>(&[0]),
            Err(DecodeError::TrailingBytes(1))
        );
    }

    #[test]
    fn play_status_round_trip_and_range() {
        let bytes = round_trip(&PlayStatus {
            status: PlayStatusKind::PlayerSpawn,
        });
        assert_eq!(bytes, [0, 0, 0, 3]);
        assert_eq!(
            decode_body::<PlayStatus>(&[0, 0, 0, 10]),
            Err(DecodeError::InvalidValue("PlayStatusKind"))
        );
    }

    #[test]
    fn disconnect_round_trip_and_range() {
        round_trip(&Disconnect {
            reason: DisconnectReason::KICKED,
            message: Some(DisconnectMessage {
                message: "bye".into(),
                filtered_message: String::new(),
            }),
        });
        round_trip(&Disconnect {
            reason: DisconnectReason::BROKEN_DATA,
            message: None,
        });
        assert_eq!(
            decode_body::<Disconnect>(&[0xC0, 0x02, 1]),
            Err(DecodeError::InvalidValue("DisconnectReason"))
        );
        assert_eq!(
            decode_body::<Disconnect>(&[0, 2]),
            Err(DecodeError::InvalidValue("disconnect message skipped"))
        );
    }
}

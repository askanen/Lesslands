use super::common::{
    BlockPos, Vec3, read_list, read_optional, read_string, wire_enum, write_list, write_optional,
};
use super::player_auth_input::PlayerAction;
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

pub const MAX_TEXT_LEN: usize = 65_536;
pub const MAX_TEXT_SOURCE_LEN: usize = 256;
pub const MAX_TEXT_PARAMETERS: usize = 4;
pub const MAX_TEXT_XUID_LEN: usize = 64;
pub const MAX_TEXT_CHAT_ID_LEN: usize = 256;

pub const RESPAWN_ACTION: i32 = 7;

pub mod actor_event {
    pub const HURT: u8 = 2;
    pub const DEATH: u8 = 3;
    pub const FEED: u8 = 57;
}

wire_enum!(RespawnState: u8 {
    SearchingForSpawn = 0,
    ReadyToSpawn = 1,
    ClientReadyToSpawn = 2,
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Respawn {
    pub position: Vec3,
    pub state: RespawnState,
    pub entity_runtime_id: u64,
}

impl Packet for Respawn {
    const ID: u32 = 45;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            position: Vec3::decode(r)?,
            state: RespawnState::from_raw(r.u8()?)?,
            entity_runtime_id: r.var_u64()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.position.encode(w);
        w.u8(self.state.to_raw());
        w.var_u64(self.entity_runtime_id);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActorEvent {
    pub entity_runtime_id: u64,
    pub event: u8,
    pub data: i32,
    pub fire_at_position: Option<Vec3>,
}

impl Packet for ActorEvent {
    const ID: u32 = 27;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            event: r.u8()?,
            data: r.var_i32()?,
            fire_at_position: read_optional(r, Vec3::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        w.u8(self.event);
        w.var_i32(self.data);
        write_optional(w, self.fire_at_position.as_ref(), |w, p| {
            p.encode(w);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerActionPacket {
    pub entity_runtime_id: u64,
    pub action: PlayerAction,
    pub block_position: BlockPos,
    pub result_position: BlockPos,
    pub face: i32,
}

impl Packet for PlayerActionPacket {
    const ID: u32 = 36;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_runtime_id: r.var_u64()?,
            action: PlayerAction::from_raw(r.var_i32()?)?,
            block_position: BlockPos::decode(r)?,
            result_position: BlockPos::decode(r)?,
            face: r.var_i32()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u64(self.entity_runtime_id);
        w.var_i32(self.action.to_raw());
        self.block_position.encode(w);
        self.result_position.encode(w);
        w.var_i32(self.face);
        Ok(())
    }
}

wire_enum!(TextKind: u8 {
    Raw = 0,
    Chat = 1,
    Translation = 2,
    Popup = 3,
    JukeboxPopup = 4,
    Tip = 5,
    System = 6,
    Whisper = 7,
    Announcement = 8,
    ObjectWhisper = 9,
    Object = 10,
    ObjectAnnouncement = 11,
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextLayout {
    MessageOnly,
    Authored,
    WithParameters,
}

impl TextKind {
    fn layout(self) -> TextLayout {
        match self {
            Self::Chat | Self::Whisper | Self::Announcement => TextLayout::Authored,
            Self::Translation | Self::Popup | Self::JukeboxPopup => TextLayout::WithParameters,
            Self::Raw
            | Self::Tip
            | Self::System
            | Self::ObjectWhisper
            | Self::Object
            | Self::ObjectAnnouncement => TextLayout::MessageOnly,
        }
    }

    fn category(self) -> u8 {
        match self.layout() {
            TextLayout::MessageOnly => 0,
            TextLayout::Authored => 1,
            TextLayout::WithParameters => 2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub kind: TextKind,
    pub needs_translation: bool,
    pub source_name: String,
    pub message: String,
    pub parameters: Vec<String>,
    pub queue: bool,
    pub xuid: String,
    pub platform_chat_id: String,
    pub filtered_message: Option<String>,
}

impl Text {
    pub fn raw(message: impl Into<String>) -> Self {
        Self {
            kind: TextKind::Raw,
            needs_translation: false,
            source_name: String::new(),
            message: message.into(),
            parameters: Vec::new(),
            queue: false,
            xuid: String::new(),
            platform_chat_id: String::new(),
            filtered_message: None,
        }
    }
}

impl Packet for Text {
    const ID: u32 = 9;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let needs_translation = r.bool()?;
        let category = r.u8()?;
        let kind = TextKind::from_raw(r.u8()?)?;
        if category != kind.category() {
            return Err(DecodeError::InvalidValue("text category"));
        }
        let mut text = Self {
            needs_translation,
            ..Self::raw(String::new())
        };
        text.kind = kind;
        match kind.layout() {
            TextLayout::Authored => {
                text.source_name = read_string(r, MAX_TEXT_SOURCE_LEN)?;
                text.message = read_string(r, MAX_TEXT_LEN)?;
            }
            TextLayout::MessageOnly => text.message = read_string(r, MAX_TEXT_LEN)?,
            TextLayout::WithParameters => {
                text.message = read_string(r, MAX_TEXT_LEN)?;
                text.parameters =
                    read_list(r, MAX_TEXT_PARAMETERS, 1, |r| read_string(r, MAX_TEXT_LEN))?;
                text.queue = r.bool()?;
            }
        }
        if text.message.is_empty() {
            return Err(DecodeError::InvalidValue("text message"));
        }
        text.xuid = read_string(r, MAX_TEXT_XUID_LEN)?;
        text.platform_chat_id = read_string(r, MAX_TEXT_CHAT_ID_LEN)?;
        text.filtered_message = read_optional(r, |r| read_string(r, MAX_TEXT_LEN))?;
        Ok(text)
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bool(self.needs_translation);
        w.u8(self.kind.category());
        w.u8(self.kind.to_raw());
        match self.kind.layout() {
            TextLayout::Authored => {
                w.string(&self.source_name)?;
                w.string(&self.message)?;
            }
            TextLayout::MessageOnly => w.string(&self.message)?,
            TextLayout::WithParameters => {
                w.string(&self.message)?;
                write_list(w, &self.parameters, |w, p| w.string(p))?;
                w.bool(self.queue);
            }
        }
        w.string(&self.xuid)?;
        w.string(&self.platform_chat_id)?;
        write_optional(w, self.filtered_message.as_deref(), |w, m| w.string(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    #[test]
    fn survival_packets_round_trip() {
        for state in [
            RespawnState::SearchingForSpawn,
            RespawnState::ReadyToSpawn,
            RespawnState::ClientReadyToSpawn,
        ] {
            round_trip(&Respawn {
                position: Vec3 {
                    x: 0.5,
                    y: -58.38,
                    z: 0.5,
                },
                state,
                entity_runtime_id: 1,
            });
        }
        round_trip(&ActorEvent {
            entity_runtime_id: 7,
            event: actor_event::HURT,
            data: 0,
            fire_at_position: None,
        });
        round_trip(&ActorEvent {
            entity_runtime_id: u64::MAX,
            event: actor_event::DEATH,
            data: i32::MIN,
            fire_at_position: Some(Vec3 {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            }),
        });
        round_trip(&PlayerActionPacket {
            entity_runtime_id: 1,
            action: PlayerAction::from_raw(RESPAWN_ACTION).unwrap_or(PlayerAction::START_BREAK),
            block_position: BlockPos {
                x: -1,
                y: -64,
                z: 3,
            },
            result_position: BlockPos::default(),
            face: -1,
        });
        round_trip(&Text::raw("Steve fell from a high place"));
        round_trip(&Text {
            kind: TextKind::Translation,
            parameters: vec!["Steve".into()],
            queue: true,
            filtered_message: Some("x".into()),
            ..Text::raw("death.attack.fall")
        });
        round_trip(&Text {
            kind: TextKind::Chat,
            source_name: "Alex".into(),
            xuid: "2535400000000042".into(),
            ..Text::raw("hello")
        });
    }

    #[test]
    fn respawn_rejects_unknown_states() {
        let mut bytes = vec![0u8; 12];
        bytes.extend([3, 1]);
        assert_eq!(
            decode_body::<Respawn>(&bytes),
            Err(DecodeError::InvalidValue("RespawnState"))
        );
    }

    #[test]
    fn text_rejects_a_wrong_category_and_an_empty_message() {
        assert_eq!(
            decode_body::<Text>(&[0, 1, 0, 1, b'a', 0, 0, 0]),
            Err(DecodeError::InvalidValue("text category"))
        );
        assert_eq!(
            decode_body::<Text>(&[0, 0, 0, 0, 0, 0, 0]),
            Err(DecodeError::InvalidValue("text message"))
        );
        assert!(decode_body::<Text>(&[0, 0, 0, 1, b'a', 0, 0, 0]).is_ok());
        assert!(matches!(
            decode_body::<Text>(&[0, 2, 2, 1, b'a', 5, 0, 0, 0, 0, 0, 0, 0, 0]),
            Err(DecodeError::LengthTooLarge { len: 5, max: 4 })
        ));
    }
}

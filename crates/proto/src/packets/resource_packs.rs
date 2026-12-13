use super::common::{
    Uuid, read_list, read_list_u32_le, read_string, write_list, write_list_u32_le,
};
use super::limits::{
    MAX_EXPERIMENTS, MAX_PACK_ID_LEN, MAX_PACK_RESPONSE_NAME_LEN, MAX_RESOURCE_PACKS,
    MAX_SHORT_STRING_LEN, MAX_URL_LEN,
};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexturePackInfo {
    pub uuid: Uuid,
    pub version: String,
    pub size: u64,
    pub content_key: String,
    pub sub_pack_name: String,
    pub content_identity: String,
    pub has_scripts: bool,
    pub addon_pack: bool,
    pub rtx_enabled: bool,
    pub download_url: String,
}

impl TexturePackInfo {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            uuid: Uuid::decode(r)?,
            version: read_string(r, MAX_SHORT_STRING_LEN)?,
            size: r.u64_le()?,
            content_key: read_string(r, MAX_SHORT_STRING_LEN)?,
            sub_pack_name: read_string(r, MAX_SHORT_STRING_LEN)?,
            content_identity: read_string(r, MAX_SHORT_STRING_LEN)?,
            has_scripts: r.bool()?,
            addon_pack: r.bool()?,
            rtx_enabled: r.bool()?,
            download_url: read_string(r, MAX_URL_LEN)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.uuid.encode(w);
        w.string(&self.version)?;
        w.u64_le(self.size);
        w.string(&self.content_key)?;
        w.string(&self.sub_pack_name)?;
        w.string(&self.content_identity)?;
        w.bool(self.has_scripts);
        w.bool(self.addon_pack);
        w.bool(self.rtx_enabled);
        w.string(&self.download_url)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePacksInfo {
    pub texture_pack_required: bool,
    pub has_addons: bool,
    pub has_scripts: bool,
    pub force_disable_vibrant_visuals: bool,
    pub world_template_uuid: Uuid,
    pub world_template_version: String,
    pub texture_packs: Vec<TexturePackInfo>,
}

impl Packet for ResourcePacksInfo {
    const ID: u32 = 6;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            texture_pack_required: r.bool()?,
            has_addons: r.bool()?,
            has_scripts: r.bool()?,
            force_disable_vibrant_visuals: r.bool()?,
            world_template_uuid: Uuid::decode(r)?,
            world_template_version: read_string(r, MAX_SHORT_STRING_LEN)?,
            texture_packs: read_list(r, MAX_RESOURCE_PACKS, 32, TexturePackInfo::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bool(self.texture_pack_required);
        w.bool(self.has_addons);
        w.bool(self.has_scripts);
        w.bool(self.force_disable_vibrant_visuals);
        self.world_template_uuid.encode(w);
        w.string(&self.world_template_version)?;
        write_list(w, &self.texture_packs, |w, p| p.encode(w))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackResourcePack {
    pub uuid: String,
    pub version: String,
    pub sub_pack_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Experiment {
    pub name: String,
    pub enabled: bool,
}

impl Experiment {
    pub(crate) fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            name: read_string(r, MAX_SHORT_STRING_LEN)?,
            enabled: r.bool()?,
        })
    }

    pub(crate) fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.name)?;
        w.bool(self.enabled);
        Ok(())
    }
}

pub(crate) fn read_experiments(r: &mut Reader<'_>) -> Result<Vec<Experiment>, DecodeError> {
    read_list_u32_le(r, MAX_EXPERIMENTS, 2, Experiment::decode)
}

pub(crate) fn write_experiments(w: &mut Writer, list: &[Experiment]) -> Result<(), EncodeError> {
    write_list_u32_le(w, list, |w, e| e.encode(w))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackStack {
    pub texture_pack_required: bool,
    pub texture_packs: Vec<StackResourcePack>,
    pub base_game_version: String,
    pub experiments: Vec<Experiment>,
    pub experiments_previously_toggled: bool,
    pub editor_pack_types: u8,
}

impl Packet for ResourcePackStack {
    const ID: u32 = 7;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            texture_pack_required: r.bool()?,
            texture_packs: read_list(r, MAX_RESOURCE_PACKS, 3, |r| {
                Ok(StackResourcePack {
                    uuid: read_string(r, MAX_SHORT_STRING_LEN)?,
                    version: read_string(r, MAX_SHORT_STRING_LEN)?,
                    sub_pack_name: read_string(r, MAX_SHORT_STRING_LEN)?,
                })
            })?,
            base_game_version: read_string(r, MAX_SHORT_STRING_LEN)?,
            experiments: read_experiments(r)?,
            experiments_previously_toggled: r.bool()?,
            editor_pack_types: match r.u8()? {
                v @ 0..=3 => v,
                _ => return Err(DecodeError::InvalidValue("editor pack types")),
            },
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bool(self.texture_pack_required);
        write_list(w, &self.texture_packs, |w, p| {
            w.string(&p.uuid)?;
            w.string(&p.version)?;
            w.string(&p.sub_pack_name)
        })?;
        w.string(&self.base_game_version)?;
        write_experiments(w, &self.experiments)?;
        w.bool(self.experiments_previously_toggled);
        w.u8(self.editor_pack_types);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackResponse {
    Refused,
    SendPacks(Vec<String>),
    AllPacksDownloaded,
    Completed,
}

impl PackResponse {
    const fn raw(&self) -> u32 {
        match self {
            Self::Refused => 0,
            Self::SendPacks(_) => 1,
            Self::AllPacksDownloaded => 2,
            Self::Completed => 3,
        }
    }

    const fn name(&self) -> &'static str {
        match self {
            Self::Refused => "cancel",
            Self::SendPacks(_) => "downloading",
            Self::AllPacksDownloaded => "downloadingfinished",
            Self::Completed => "resourcepackstackfinished",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourcePackClientResponse {
    pub response: PackResponse,
}

impl Packet for ResourcePackClientResponse {
    const ID: u32 = 8;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let raw = r.var_u32()?;
        let name = r.string(MAX_PACK_RESPONSE_NAME_LEN)?;
        let response = match raw {
            0 => PackResponse::Refused,
            1 => PackResponse::SendPacks(read_list(r, MAX_RESOURCE_PACKS, 1, |r| {
                read_string(r, MAX_PACK_ID_LEN)
            })?),
            2 => PackResponse::AllPacksDownloaded,
            3 => PackResponse::Completed,
            _ => return Err(DecodeError::InvalidValue("pack response")),
        };
        if name != response.name() {
            return Err(DecodeError::InvalidValue("pack response name"));
        }
        Ok(Self { response })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_u32(self.response.raw());
        w.string(self.response.name())?;
        if let PackResponse::SendPacks(ids) = &self.response {
            write_list(w, ids, |w, id| w.string(id))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourcePacksReadyForValidation;

impl Packet for ResourcePacksReadyForValidation {
    const ID: u32 = 340;

    fn decode(_: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self)
    }

    fn encode(&self, _: &mut Writer) -> Result<(), EncodeError> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientCacheStatus {
    pub enabled: bool,
}

impl Packet for ClientCacheStatus {
    const ID: u32 = 129;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self { enabled: r.bool()? })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.bool(self.enabled);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::round_trip;

    fn pack() -> TexturePackInfo {
        TexturePackInfo {
            uuid: Uuid(42),
            version: "1.0.0".into(),
            size: 1024,
            content_key: String::new(),
            sub_pack_name: String::new(),
            content_identity: String::new(),
            has_scripts: false,
            addon_pack: false,
            rtx_enabled: false,
            download_url: String::new(),
        }
    }

    #[test]
    fn resource_packs_info_round_trip() {
        let empty = ResourcePacksInfo {
            texture_pack_required: false,
            has_addons: false,
            has_scripts: false,
            force_disable_vibrant_visuals: false,
            world_template_uuid: Uuid::default(),
            world_template_version: String::new(),
            texture_packs: vec![],
        };
        assert_eq!(round_trip(&empty).len(), 4 + 16 + 1 + 1);
        round_trip(&ResourcePacksInfo {
            texture_packs: vec![pack(), pack()],
            ..empty
        });
    }

    #[test]
    fn resource_pack_stack_round_trip() {
        round_trip(&ResourcePackStack {
            texture_pack_required: false,
            texture_packs: vec![StackResourcePack {
                uuid: "id".into(),
                version: "1.0.0".into(),
                sub_pack_name: String::new(),
            }],
            base_game_version: "1.26.70".into(),
            experiments: vec![Experiment {
                name: "x".into(),
                enabled: true,
            }],
            experiments_previously_toggled: false,
            editor_pack_types: 0,
        });
    }

    #[test]
    fn experiments_are_bounded() {
        let mut w = Writer::new();
        w.bool(false);
        w.var_u32(0);
        assert_eq!(w.string("1.26.70"), Ok(()));
        w.u32_le(MAX_EXPERIMENTS as u32 + 1);
        assert!(matches!(
            decode_body::<ResourcePackStack>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn pack_response_round_trip() {
        for response in [
            PackResponse::Refused,
            PackResponse::SendPacks(vec!["a_1.0.0".into()]),
            PackResponse::AllPacksDownloaded,
            PackResponse::Completed,
        ] {
            round_trip(&ResourcePackClientResponse { response });
        }
    }

    #[test]
    fn pack_response_rejects_bad_values() {
        let mut w = Writer::new();
        w.var_u32(4);
        assert_eq!(w.string("cancel"), Ok(()));
        assert_eq!(
            decode_body::<ResourcePackClientResponse>(w.as_slice()),
            Err(DecodeError::InvalidValue("pack response"))
        );
        let mut w = Writer::new();
        w.var_u32(3);
        assert_eq!(w.string("cancel"), Ok(()));
        assert_eq!(
            decode_body::<ResourcePackClientResponse>(w.as_slice()),
            Err(DecodeError::InvalidValue("pack response name"))
        );
        let mut w = Writer::new();
        w.var_u32(1);
        assert_eq!(w.string("downloading"), Ok(()));
        w.var_u32(MAX_RESOURCE_PACKS as u32 + 1);
        assert!(matches!(
            decode_body::<ResourcePackClientResponse>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn small_client_packets_round_trip() {
        assert_eq!(
            round_trip(&ResourcePacksReadyForValidation),
            Vec::<u8>::new()
        );
        round_trip(&ClientCacheStatus { enabled: true });
        assert_eq!(
            decode_body::<ClientCacheStatus>(&[2]),
            Err(DecodeError::InvalidBool(2))
        );
    }
}

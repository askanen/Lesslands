use super::common::{
    BlockPos, Uuid, Vec3, read_list, read_optional, read_string, wire_enum, write_list,
    write_optional,
};
use super::limits::{
    MAX_BLOCK_ENTRIES, MAX_GAME_RULES, MAX_NBT_LEN, MAX_SHORT_STRING_LEN, MAX_URL_LEN,
};
use super::nbt::read_network_nbt;
use super::resource_packs::{Experiment, read_experiments, write_experiments};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

wire_enum!(GameMode: i32 {
    Survival = 0,
    Creative = 1,
    Adventure = 2,
    SurvivalSpectator = 3,
    CreativeSpectator = 4,
    Default = 5,
    Spectator = 6,
});

wire_enum!(Difficulty: i32 {
    Peaceful = 0,
    Easy = 1,
    Normal = 2,
    Hard = 3,
});

wire_enum!(Dimension: i32 {
    Overworld = 0,
    Nether = 1,
    End = 2,
});

wire_enum!(Generator: i32 {
    Legacy = 0,
    Overworld = 1,
    Flat = 2,
    Nether = 3,
    End = 4,
    Void = 5,
});

wire_enum!(SpawnBiomeType: i16 {
    Default = 0,
    UserDefined = 1,
});

wire_enum!(EditorWorldType: i32 {
    NotEditor = 0,
    Project = 1,
    TestLevel = 2,
    RealmsUpload = 3,
});

wire_enum!(EducationEditionOffer: u32 {
    None = 0,
    RestOfWorld = 1,
    China = 2,
});

wire_enum!(BroadcastMode: i32 {
    NoMultiPlay = 0,
    InviteOnly = 1,
    FriendsOnly = 2,
    FriendsOfFriends = 3,
    Public = 4,
});

wire_enum!(PlayerPermissions: u8 {
    Visitor = 0,
    Member = 1,
    Operator = 2,
    Custom = 3,
});

wire_enum!(ChatRestrictionLevel: u8 {
    None = 0,
    Dropped = 1,
    Disabled = 2,
});

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GameRuleValue {
    Unset,
    Bool(bool),
    Int(u32),
    Float(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct GameRule {
    pub name: String,
    pub editable: bool,
    pub value: GameRuleValue,
}

impl GameRule {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let name = read_string(r, MAX_SHORT_STRING_LEN)?;
        let editable = r.bool()?;
        let value = match r.var_u32()? {
            0 => GameRuleValue::Unset,
            1 => GameRuleValue::Bool(r.bool()?),
            2 => GameRuleValue::Int(r.u32_le()?),
            3 => GameRuleValue::Float(r.f32_le()?),
            _ => return Err(DecodeError::InvalidValue("game rule type")),
        };
        Ok(Self {
            name,
            editable,
            value,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.string(&self.name)?;
        w.bool(self.editable);
        match self.value {
            GameRuleValue::Unset => w.var_u32(0),
            GameRuleValue::Bool(v) => {
                w.var_u32(1);
                w.bool(v);
            }
            GameRuleValue::Int(v) => {
                w.var_u32(2);
                w.u32_le(v);
            }
            GameRuleValue::Float(v) => {
                w.var_u32(3);
                w.f32_le(v);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EducationSharedResourceUri {
    pub button_name: String,
    pub link_uri: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerMovementSettings {
    pub rewind_history_size: i32,
    pub server_authoritative_block_breaking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    pub name: String,
    pub properties: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatheringJoinInfo {
    pub experience_id: Uuid,
    pub experience_name: String,
    pub experience_world_id: Option<Uuid>,
    pub experience_world_name: Option<String>,
    pub creator_id: String,
    pub target_id: Option<Uuid>,
    pub scenario_id: Option<String>,
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreEntryPointInfo {
    pub store_id: String,
    pub store_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServerJoinInformation {
    pub gathering: Option<GatheringJoinInfo>,
    pub store_entry_point: Option<StoreEntryPointInfo>,
    pub presence: Option<Option<String>>,
    pub managed_chat_enabled: Option<bool>,
}

fn short(r: &mut Reader<'_>) -> Result<String, DecodeError> {
    read_string(r, MAX_SHORT_STRING_LEN)
}

fn write_str(w: &mut Writer, s: &str) -> Result<(), EncodeError> {
    w.string(s)
}

fn write_uuid(w: &mut Writer, id: &Uuid) -> Result<(), EncodeError> {
    id.encode(w);
    Ok(())
}

impl ServerJoinInformation {
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            gathering: read_optional(r, |r| {
                Ok(GatheringJoinInfo {
                    experience_id: Uuid::decode(r)?,
                    experience_name: short(r)?,
                    experience_world_id: read_optional(r, Uuid::decode)?,
                    experience_world_name: read_optional(r, short)?,
                    creator_id: short(r)?,
                    target_id: read_optional(r, Uuid::decode)?,
                    scenario_id: read_optional(r, short)?,
                    server_id: read_optional(r, short)?,
                })
            })?,
            store_entry_point: read_optional(r, |r| {
                Ok(StoreEntryPointInfo {
                    store_id: short(r)?,
                    store_name: short(r)?,
                })
            })?,
            presence: read_optional(r, |r| read_optional(r, short))?,
            managed_chat_enabled: read_optional(r, |r| r.bool())?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_optional(w, self.gathering.as_ref(), |w, g| {
            g.experience_id.encode(w);
            w.string(&g.experience_name)?;
            write_optional(w, g.experience_world_id.as_ref(), write_uuid)?;
            write_optional(w, g.experience_world_name.as_deref(), write_str)?;
            w.string(&g.creator_id)?;
            write_optional(w, g.target_id.as_ref(), write_uuid)?;
            write_optional(w, g.scenario_id.as_deref(), write_str)?;
            write_optional(w, g.server_id.as_deref(), write_str)
        })?;
        write_optional(w, self.store_entry_point.as_ref(), |w, s| {
            w.string(&s.store_id)?;
            w.string(&s.store_name)
        })?;
        write_optional(w, self.presence.as_ref(), |w, p| {
            write_optional(w, p.as_deref(), write_str)
        })?;
        write_optional(w, self.managed_chat_enabled.as_ref(), |w, v| {
            w.bool(*v);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StartGame {
    pub entity_unique_id: i64,
    pub entity_runtime_id: u64,
    pub player_game_mode: GameMode,
    pub player_position: Vec3,
    pub pitch: f32,
    pub yaw: f32,
    pub world_seed: i64,
    pub spawn_biome_type: SpawnBiomeType,
    pub user_defined_biome_name: String,
    pub dimension: Dimension,
    pub generator: Generator,
    pub world_game_mode: GameMode,
    pub hardcore: bool,
    pub difficulty: Difficulty,
    pub world_spawn: BlockPos,
    pub achievements_disabled: bool,
    pub editor_world_type: EditorWorldType,
    pub created_in_editor: bool,
    pub exported_from_editor: bool,
    pub editor_level_migration_version: i8,
    pub day_cycle_lock_time: i32,
    pub education_edition_offer: EducationEditionOffer,
    pub education_features_enabled: bool,
    pub education_product_id: String,
    pub rain_level: f32,
    pub lightning_level: f32,
    pub confirmed_platform_locked_content: bool,
    pub multiplayer_game: bool,
    pub lan_broadcast_enabled: bool,
    pub xbl_broadcast_mode: BroadcastMode,
    pub platform_broadcast_mode: BroadcastMode,
    pub commands_enabled: bool,
    pub texture_pack_required: bool,
    pub game_rules: Vec<GameRule>,
    pub experiments: Vec<Experiment>,
    pub experiments_previously_toggled: bool,
    pub bonus_chest_enabled: bool,
    pub start_with_map_enabled: bool,
    pub player_permissions: PlayerPermissions,
    pub server_chunk_tick_radius: i32,
    pub has_locked_behaviour_pack: bool,
    pub has_locked_texture_pack: bool,
    pub from_locked_world_template: bool,
    pub msa_gamer_tags_only: bool,
    pub from_world_template: bool,
    pub world_template_settings_locked: bool,
    pub only_spawn_v1_villagers: bool,
    pub persona_disabled: bool,
    pub custom_skins_disabled: bool,
    pub emote_chat_muted: bool,
    pub base_game_version: String,
    pub limited_world_width: i32,
    pub limited_world_depth: i32,
    pub new_nether: bool,
    pub education_shared_resource_uri: EducationSharedResourceUri,
    pub force_experimental_gameplay: Option<bool>,
    pub chat_restriction_level: ChatRestrictionLevel,
    pub disable_player_interactions: bool,
    pub server_editor_connection_policy: i32,
    pub allow_anonymous_block_drops_in_editor_worlds: bool,
    pub level_id: String,
    pub world_name: String,
    pub template_content_identity: String,
    pub trial: bool,
    pub movement_settings: PlayerMovementSettings,
    pub time: i64,
    pub enchantment_seed: i32,
    pub blocks: Vec<BlockEntry>,
    pub multiplayer_correlation_id: String,
    pub server_authoritative_inventory: bool,
    pub game_version: String,
    pub property_data: Vec<u8>,
    pub server_block_state_checksum: u64,
    pub world_template_id: Uuid,
    pub client_side_generation: bool,
    pub block_network_ids_are_hashes: bool,
    pub server_authoritative_sound: bool,
    pub server_join_information: Option<ServerJoinInformation>,
    pub server_id: String,
    pub scenario_id: String,
    pub world_id: String,
    pub owner_id: String,
}

impl Packet for StartGame {
    const ID: u32 = 11;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            entity_unique_id: r.var_i64()?,
            entity_runtime_id: r.var_u64()?,
            player_game_mode: GameMode::from_raw(r.var_i32()?)?,
            player_position: Vec3::decode(r)?,
            pitch: r.f32_le()?,
            yaw: r.f32_le()?,
            world_seed: r.i64_le()?,
            spawn_biome_type: SpawnBiomeType::from_raw(r.i16_le()?)?,
            user_defined_biome_name: short(r)?,
            dimension: Dimension::from_raw(r.var_i32()?)?,
            generator: Generator::from_raw(r.var_i32()?)?,
            world_game_mode: GameMode::from_raw(r.var_i32()?)?,
            hardcore: r.bool()?,
            difficulty: Difficulty::from_raw(r.var_i32()?)?,
            world_spawn: BlockPos::decode(r)?,
            achievements_disabled: r.bool()?,
            editor_world_type: EditorWorldType::from_raw(r.var_i32()?)?,
            created_in_editor: r.bool()?,
            exported_from_editor: r.bool()?,
            editor_level_migration_version: r.i8()?,
            day_cycle_lock_time: r.var_i32()?,
            education_edition_offer: EducationEditionOffer::from_raw(r.var_u32()?)?,
            education_features_enabled: r.bool()?,
            education_product_id: short(r)?,
            rain_level: r.f32_le()?,
            lightning_level: r.f32_le()?,
            confirmed_platform_locked_content: r.bool()?,
            multiplayer_game: r.bool()?,
            lan_broadcast_enabled: r.bool()?,
            xbl_broadcast_mode: BroadcastMode::from_raw(r.var_i32()?)?,
            platform_broadcast_mode: BroadcastMode::from_raw(r.var_i32()?)?,
            commands_enabled: r.bool()?,
            texture_pack_required: r.bool()?,
            game_rules: read_list(r, MAX_GAME_RULES, 3, GameRule::decode)?,
            experiments: read_experiments(r)?,
            experiments_previously_toggled: r.bool()?,
            bonus_chest_enabled: r.bool()?,
            start_with_map_enabled: r.bool()?,
            player_permissions: PlayerPermissions::from_raw(r.u8()?)?,
            server_chunk_tick_radius: r.i32_le()?,
            has_locked_behaviour_pack: r.bool()?,
            has_locked_texture_pack: r.bool()?,
            from_locked_world_template: r.bool()?,
            msa_gamer_tags_only: r.bool()?,
            from_world_template: r.bool()?,
            world_template_settings_locked: r.bool()?,
            only_spawn_v1_villagers: r.bool()?,
            persona_disabled: r.bool()?,
            custom_skins_disabled: r.bool()?,
            emote_chat_muted: r.bool()?,
            base_game_version: short(r)?,
            limited_world_width: r.i32_le()?,
            limited_world_depth: r.i32_le()?,
            new_nether: r.bool()?,
            education_shared_resource_uri: EducationSharedResourceUri {
                button_name: short(r)?,
                link_uri: read_string(r, MAX_URL_LEN)?,
            },
            force_experimental_gameplay: read_optional(r, |r| r.bool())?,
            chat_restriction_level: ChatRestrictionLevel::from_raw(r.u8()?)?,
            disable_player_interactions: r.bool()?,
            server_editor_connection_policy: r.var_i32()?,
            allow_anonymous_block_drops_in_editor_worlds: r.bool()?,
            level_id: short(r)?,
            world_name: short(r)?,
            template_content_identity: short(r)?,
            trial: r.bool()?,
            movement_settings: PlayerMovementSettings {
                rewind_history_size: r.var_i32()?,
                server_authoritative_block_breaking: r.bool()?,
            },
            time: r.i64_le()?,
            enchantment_seed: r.var_i32()?,
            blocks: read_list(r, MAX_BLOCK_ENTRIES, 2, |r| {
                Ok(BlockEntry {
                    name: short(r)?,
                    properties: read_network_nbt(r, MAX_NBT_LEN)?,
                })
            })?,
            multiplayer_correlation_id: short(r)?,
            server_authoritative_inventory: r.bool()?,
            game_version: short(r)?,
            property_data: read_network_nbt(r, MAX_NBT_LEN)?,
            server_block_state_checksum: r.u64_le()?,
            world_template_id: Uuid::decode(r)?,
            client_side_generation: r.bool()?,
            block_network_ids_are_hashes: r.bool()?,
            server_authoritative_sound: r.bool()?,
            server_join_information: read_optional(r, ServerJoinInformation::decode)?,
            server_id: short(r)?,
            scenario_id: short(r)?,
            world_id: short(r)?,
            owner_id: short(r)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i64(self.entity_unique_id);
        w.var_u64(self.entity_runtime_id);
        w.var_i32(self.player_game_mode.to_raw());
        self.player_position.encode(w);
        w.f32_le(self.pitch);
        w.f32_le(self.yaw);
        w.i64_le(self.world_seed);
        w.i16_le(self.spawn_biome_type.to_raw());
        w.string(&self.user_defined_biome_name)?;
        w.var_i32(self.dimension.to_raw());
        w.var_i32(self.generator.to_raw());
        w.var_i32(self.world_game_mode.to_raw());
        w.bool(self.hardcore);
        w.var_i32(self.difficulty.to_raw());
        self.world_spawn.encode(w);
        w.bool(self.achievements_disabled);
        w.var_i32(self.editor_world_type.to_raw());
        w.bool(self.created_in_editor);
        w.bool(self.exported_from_editor);
        w.i8(self.editor_level_migration_version);
        w.var_i32(self.day_cycle_lock_time);
        w.var_u32(self.education_edition_offer.to_raw());
        w.bool(self.education_features_enabled);
        w.string(&self.education_product_id)?;
        w.f32_le(self.rain_level);
        w.f32_le(self.lightning_level);
        w.bool(self.confirmed_platform_locked_content);
        w.bool(self.multiplayer_game);
        w.bool(self.lan_broadcast_enabled);
        w.var_i32(self.xbl_broadcast_mode.to_raw());
        w.var_i32(self.platform_broadcast_mode.to_raw());
        w.bool(self.commands_enabled);
        w.bool(self.texture_pack_required);
        write_list(w, &self.game_rules, |w, g| g.encode(w))?;
        write_experiments(w, &self.experiments)?;
        w.bool(self.experiments_previously_toggled);
        w.bool(self.bonus_chest_enabled);
        w.bool(self.start_with_map_enabled);
        w.u8(self.player_permissions.to_raw());
        w.i32_le(self.server_chunk_tick_radius);
        for b in [
            self.has_locked_behaviour_pack,
            self.has_locked_texture_pack,
            self.from_locked_world_template,
            self.msa_gamer_tags_only,
            self.from_world_template,
            self.world_template_settings_locked,
            self.only_spawn_v1_villagers,
            self.persona_disabled,
            self.custom_skins_disabled,
            self.emote_chat_muted,
        ] {
            w.bool(b);
        }
        w.string(&self.base_game_version)?;
        w.i32_le(self.limited_world_width);
        w.i32_le(self.limited_world_depth);
        w.bool(self.new_nether);
        w.string(&self.education_shared_resource_uri.button_name)?;
        w.string(&self.education_shared_resource_uri.link_uri)?;
        write_optional(w, self.force_experimental_gameplay.as_ref(), |w, v| {
            w.bool(*v);
            Ok(())
        })?;
        w.u8(self.chat_restriction_level.to_raw());
        w.bool(self.disable_player_interactions);
        w.var_i32(self.server_editor_connection_policy);
        w.bool(self.allow_anonymous_block_drops_in_editor_worlds);
        w.string(&self.level_id)?;
        w.string(&self.world_name)?;
        w.string(&self.template_content_identity)?;
        w.bool(self.trial);
        w.var_i32(self.movement_settings.rewind_history_size);
        w.bool(self.movement_settings.server_authoritative_block_breaking);
        w.i64_le(self.time);
        w.var_i32(self.enchantment_seed);
        write_list(w, &self.blocks, |w, b| {
            w.string(&b.name)?;
            w.bytes(&b.properties);
            Ok(())
        })?;
        w.string(&self.multiplayer_correlation_id)?;
        w.bool(self.server_authoritative_inventory);
        w.string(&self.game_version)?;
        w.bytes(&self.property_data);
        w.u64_le(self.server_block_state_checksum);
        self.world_template_id.encode(w);
        w.bool(self.client_side_generation);
        w.bool(self.block_network_ids_are_hashes);
        w.bool(self.server_authoritative_sound);
        write_optional(w, self.server_join_information.as_ref(), |w, j| j.encode(w))?;
        w.string(&self.server_id)?;
        w.string(&self.scenario_id)?;
        w.string(&self.world_id)?;
        w.string(&self.owner_id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};
    use crate::packets::nbt::EMPTY_COMPOUND;

    pub(crate) fn flat_world() -> StartGame {
        StartGame {
            entity_unique_id: 1,
            entity_runtime_id: 1,
            player_game_mode: GameMode::Survival,
            player_position: Vec3 {
                x: 0.5,
                y: -57.38,
                z: 0.5,
            },
            pitch: 0.0,
            yaw: 0.0,
            world_seed: 0,
            spawn_biome_type: SpawnBiomeType::Default,
            user_defined_biome_name: "plains".into(),
            dimension: Dimension::Overworld,
            generator: Generator::Overworld,
            world_game_mode: GameMode::Survival,
            hardcore: false,
            difficulty: Difficulty::Normal,
            world_spawn: BlockPos { x: 0, y: -60, z: 0 },
            achievements_disabled: true,
            editor_world_type: EditorWorldType::NotEditor,
            created_in_editor: false,
            exported_from_editor: false,
            editor_level_migration_version: 0,
            day_cycle_lock_time: 0,
            education_edition_offer: EducationEditionOffer::None,
            education_features_enabled: false,
            education_product_id: String::new(),
            rain_level: 0.0,
            lightning_level: 0.0,
            confirmed_platform_locked_content: false,
            multiplayer_game: true,
            lan_broadcast_enabled: false,
            xbl_broadcast_mode: BroadcastMode::Public,
            platform_broadcast_mode: BroadcastMode::Public,
            commands_enabled: true,
            texture_pack_required: false,
            game_rules: vec![
                GameRule {
                    name: "naturalregeneration".into(),
                    editable: false,
                    value: GameRuleValue::Bool(false),
                },
                GameRule {
                    name: "spawnradius".into(),
                    editable: true,
                    value: GameRuleValue::Int(5),
                },
                GameRule {
                    name: "x".into(),
                    editable: false,
                    value: GameRuleValue::Float(1.5),
                },
                GameRule {
                    name: "y".into(),
                    editable: false,
                    value: GameRuleValue::Unset,
                },
            ],
            experiments: vec![],
            experiments_previously_toggled: false,
            bonus_chest_enabled: false,
            start_with_map_enabled: false,
            player_permissions: PlayerPermissions::Member,
            server_chunk_tick_radius: 4,
            has_locked_behaviour_pack: false,
            has_locked_texture_pack: false,
            from_locked_world_template: false,
            msa_gamer_tags_only: false,
            from_world_template: false,
            world_template_settings_locked: false,
            only_spawn_v1_villagers: false,
            persona_disabled: false,
            custom_skins_disabled: false,
            emote_chat_muted: false,
            base_game_version: "1.26.70".into(),
            limited_world_width: 0,
            limited_world_depth: 0,
            new_nether: false,
            education_shared_resource_uri: EducationSharedResourceUri::default(),
            force_experimental_gameplay: None,
            chat_restriction_level: ChatRestrictionLevel::None,
            disable_player_interactions: false,
            server_editor_connection_policy: 0,
            allow_anonymous_block_drops_in_editor_worlds: false,
            level_id: "flat".into(),
            world_name: "Lesslands".into(),
            template_content_identity: String::new(),
            trial: false,
            movement_settings: PlayerMovementSettings {
                rewind_history_size: 40,
                server_authoritative_block_breaking: true,
            },
            time: 6000,
            enchantment_seed: 0,
            blocks: vec![BlockEntry {
                name: "minecraft:test_slab".into(),
                properties: EMPTY_COMPOUND.to_vec(),
            }],
            multiplayer_correlation_id: "00000000-0000-0000-0000-000000000000".into(),
            server_authoritative_inventory: true,
            game_version: "1.26.70".into(),
            property_data: EMPTY_COMPOUND.to_vec(),
            server_block_state_checksum: 0,
            world_template_id: Uuid::default(),
            client_side_generation: false,
            block_network_ids_are_hashes: true,
            server_authoritative_sound: false,
            server_join_information: None,
            server_id: String::new(),
            scenario_id: String::new(),
            world_id: String::new(),
            owner_id: String::new(),
        }
    }

    #[test]
    fn start_game_round_trip() {
        round_trip(&flat_world());
    }

    #[test]
    fn start_game_with_join_information_round_trip() {
        round_trip(&StartGame {
            force_experimental_gameplay: Some(false),
            server_join_information: Some(ServerJoinInformation {
                gathering: Some(GatheringJoinInfo {
                    experience_id: Uuid(1),
                    experience_name: "e".into(),
                    experience_world_id: Some(Uuid(2)),
                    experience_world_name: None,
                    creator_id: "c".into(),
                    target_id: None,
                    scenario_id: Some("s".into()),
                    server_id: None,
                }),
                store_entry_point: Some(StoreEntryPointInfo {
                    store_id: "id".into(),
                    store_name: "name".into(),
                }),
                presence: Some(None),
                managed_chat_enabled: Some(true),
            }),
            ..flat_world()
        });
    }

    #[test]
    fn start_game_rejects_bad_values() {
        let mut bytes = encode(&flat_world());
        if let Some(mode) = bytes.get_mut(2) {
            *mode = 14;
        }
        assert_eq!(
            decode_body::<StartGame>(&bytes),
            Err(DecodeError::InvalidValue("GameMode"))
        );
        let rules = encode(&StartGame {
            game_rules: vec![
                GameRule {
                    name: String::new(),
                    editable: false,
                    value: GameRuleValue::Unset,
                };
                MAX_GAME_RULES + 1
            ],
            ..flat_world()
        });
        assert!(matches!(
            decode_body::<StartGame>(&rules),
            Err(DecodeError::LengthTooLarge { .. })
        ));
        let nbt = encode(&StartGame {
            property_data: vec![10, 0, 1, 0, 1],
            ..flat_world()
        });
        assert!(decode_body::<StartGame>(&nbt).is_err());
    }
}

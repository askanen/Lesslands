use lesslands_proto::packets::common::{BlockPos, Uuid, Vec3};
use lesslands_proto::packets::login::{DisconnectMessage, DisconnectReason};
use lesslands_proto::packets::movement::{
    AbilityLayer, AbilityLayerType, Attribute, CommandPermissions,
};
use lesslands_proto::packets::network_settings::{CompressionAlgorithm, SctpRecoveryProfile};
use lesslands_proto::packets::resource_packs::ResourcePackStack;
use lesslands_proto::packets::start_game::{
    BroadcastMode, ChatRestrictionLevel, Difficulty, Dimension, EditorWorldType,
    EducationEditionOffer, EducationSharedResourceUri, GameMode, GameRule, GameRuleValue,
    Generator, PlayerMovementSettings, PlayerPermissions, SpawnBiomeType, StartGame,
};
use lesslands_proto::packets::{
    Disconnect, GAME_VERSION, NetworkSettings, ResourcePacksInfo, UpdateAbilities, UpdateAttributes,
};

pub const EMPTY_COMPOUND: &[u8] = &[0x0A, 0x00, 0x00];
pub const ACTOR_IDENTIFIERS: &[u8] = &[
    0x0A, 0x00, 0x09, 0x06, b'i', b'd', b'l', b'i', b's', b't', 0x0A, 0x00, 0x00,
];
pub const ABILITY_COUNT: u32 = 20;
pub const DEFAULT_ABILITIES: u32 = 0x3F;
pub const FLY_SPEED: f32 = 0.05;
pub const VERTICAL_FLY_SPEED: f32 = 1.0;
pub const WALK_SPEED: f32 = 0.1;
pub const REWIND_HISTORY: i32 = 40;
pub const CHUNK_TICK_RADIUS: i32 = 4;

pub struct WorldInfo<'a> {
    pub name: &'a str,
    pub seed: i64,
    pub spawn: BlockPos,
    pub hashed_ids: bool,
}

pub fn network_settings(threshold: u16) -> NetworkSettings {
    NetworkSettings {
        compression_threshold: threshold,
        compression_algorithm: CompressionAlgorithm::Flate,
        client_throttle: false,
        client_throttle_threshold: 0,
        client_throttle_scalar: 0.0,
        sctp_recovery_profile: SctpRecoveryProfile::Fast,
    }
}

pub fn disconnect(reason: DisconnectReason, message: &str) -> Disconnect {
    Disconnect {
        reason,
        message: Some(DisconnectMessage {
            message: message.to_owned(),
            filtered_message: String::new(),
        }),
    }
}

pub fn resource_packs_info() -> ResourcePacksInfo {
    ResourcePacksInfo {
        texture_pack_required: false,
        has_addons: false,
        has_scripts: false,
        force_disable_vibrant_visuals: false,
        world_template_uuid: Uuid::default(),
        world_template_version: String::new(),
        texture_packs: Vec::new(),
    }
}

pub fn resource_pack_stack() -> ResourcePackStack {
    ResourcePackStack {
        texture_pack_required: false,
        texture_packs: Vec::new(),
        base_game_version: GAME_VERSION.into(),
        experiments: Vec::new(),
        experiments_previously_toggled: false,
        editor_pack_types: 0,
    }
}

pub fn start_game(world: &WorldInfo<'_>, runtime_id: u64, eye: Vec3) -> StartGame {
    StartGame {
        entity_unique_id: i64::try_from(runtime_id).unwrap_or(i64::MAX),
        entity_runtime_id: runtime_id,
        player_game_mode: GameMode::Survival,
        player_position: eye,
        pitch: 0.0,
        yaw: 0.0,
        world_seed: world.seed,
        spawn_biome_type: SpawnBiomeType::Default,
        user_defined_biome_name: "plains".into(),
        dimension: Dimension::Overworld,
        generator: Generator::Overworld,
        world_game_mode: GameMode::Survival,
        hardcore: false,
        difficulty: Difficulty::Normal,
        world_spawn: world.spawn,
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
        commands_enabled: false,
        texture_pack_required: false,
        game_rules: vec![GameRule {
            name: "showcoordinates".into(),
            editable: false,
            value: GameRuleValue::Bool(true),
        }],
        experiments: Vec::new(),
        experiments_previously_toggled: false,
        bonus_chest_enabled: false,
        start_with_map_enabled: false,
        player_permissions: PlayerPermissions::Member,
        server_chunk_tick_radius: CHUNK_TICK_RADIUS,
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
        base_game_version: GAME_VERSION.into(),
        limited_world_width: 0,
        limited_world_depth: 0,
        new_nether: false,
        education_shared_resource_uri: EducationSharedResourceUri::default(),
        force_experimental_gameplay: None,
        chat_restriction_level: ChatRestrictionLevel::None,
        disable_player_interactions: false,
        server_editor_connection_policy: 0,
        allow_anonymous_block_drops_in_editor_worlds: false,
        level_id: "lesslands".into(),
        world_name: world.name.to_owned(),
        template_content_identity: String::new(),
        trial: false,
        movement_settings: PlayerMovementSettings {
            rewind_history_size: REWIND_HISTORY,
            server_authoritative_block_breaking: true,
        },
        time: 6000,
        enchantment_seed: 0,
        blocks: Vec::new(),
        multiplayer_correlation_id: "00000000-0000-0000-0000-000000000000".into(),
        server_authoritative_inventory: false,
        game_version: GAME_VERSION.into(),
        property_data: EMPTY_COMPOUND.to_vec(),
        server_block_state_checksum: 0,
        world_template_id: Uuid::default(),
        client_side_generation: false,
        block_network_ids_are_hashes: world.hashed_ids,
        server_authoritative_sound: false,
        server_join_information: None,
        server_id: String::new(),
        scenario_id: String::new(),
        world_id: String::new(),
        owner_id: String::new(),
    }
}

fn attribute(name: &str, min: f32, max: f32, value: f32) -> Attribute {
    Attribute {
        min,
        max,
        value,
        default_min: min,
        default_max: max,
        default: value,
        name: name.into(),
        modifiers: Vec::new(),
    }
}

pub fn attributes(runtime_id: u64, tick: u64) -> UpdateAttributes {
    UpdateAttributes {
        entity_runtime_id: runtime_id,
        attributes: vec![
            attribute("minecraft:health", 0.0, 20.0, 20.0),
            attribute("minecraft:movement", 0.0, f32::MAX, WALK_SPEED),
            attribute("minecraft:underwater_movement", 0.0, f32::MAX, 0.02),
            attribute("minecraft:lava_movement", 0.0, f32::MAX, 0.02),
            attribute("minecraft:absorption", 0.0, 16.0, 0.0),
            attribute("minecraft:player.hunger", 0.0, 20.0, 20.0),
            attribute("minecraft:player.saturation", 0.0, 20.0, 5.0),
            attribute("minecraft:player.exhaustion", 0.0, 5.0, 0.0),
            attribute("minecraft:player.level", 0.0, 24_791.0, 0.0),
            attribute("minecraft:player.experience", 0.0, 1.0, 0.0),
        ],
        tick,
    }
}

pub fn abilities(unique_id: i64) -> UpdateAbilities {
    UpdateAbilities {
        entity_unique_id: unique_id,
        player_permissions: PlayerPermissions::Member,
        command_permissions: CommandPermissions::Any,
        layers: vec![AbilityLayer {
            layer_type: AbilityLayerType::Base,
            abilities: (1 << ABILITY_COUNT) - 1,
            values: DEFAULT_ABILITIES,
            fly_speed: FLY_SPEED,
            vertical_fly_speed: VERTICAL_FLY_SPEED,
            walk_speed: WALK_SPEED,
        }],
    }
}

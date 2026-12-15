use lesslands_proto::packets::actor::{
    EntityMetadata, EntityProperties, MetadataValue, SetActorData, actor_flag, metadata_key,
};
use lesslands_proto::packets::common::{BlockPos, Uuid, Vec3};
use lesslands_proto::packets::login::{DisconnectMessage, DisconnectReason};
use lesslands_proto::packets::movement::{
    AbilityLayer, AbilityLayerType, Attribute, CommandPermissions,
};
use lesslands_proto::packets::network_settings::{CompressionAlgorithm, SctpRecoveryProfile};
use lesslands_proto::packets::registries::{
    BiomeDefinition, ItemEntry, ItemVersion, VoxelShape, VoxelShapeName,
};
use lesslands_proto::packets::resource_packs::ResourcePackStack;
use lesslands_proto::packets::start_game::{
    BlockEntry, BroadcastMode, ChatRestrictionLevel, Difficulty, Dimension, EditorWorldType,
    EducationEditionOffer, EducationSharedResourceUri, GameMode, GameRule, GameRuleValue,
    Generator, PlayerMovementSettings, PlayerPermissions, SpawnBiomeType, StartGame,
};
use lesslands_proto::packets::{
    AvailableActorIdentifiers, BiomeDefinitionList, Disconnect, GAME_VERSION, ItemRegistry,
    JigsawStructureData, NetworkSettings, ResourcePacksInfo, UpdateAbilities, UpdateAttributes,
    VoxelShapes,
};
use lesslands_world::nbt::{self, Encoding, TAG_COMPOUND, Tag};
use lesslands_world::vanilla::{self, Vanilla};

use super::Mode;

pub const EMPTY_COMPOUND: &[u8] = &[0x0A, 0x00, 0x00];
pub const JIGSAW_LISTS: [&str; 4] = ["processors", "template_pools", "jigsaws", "structure_sets"];
pub const VANILLA_BIOME_ID: i16 = -1;
pub const ABILITY_COUNT: u32 = 20;
pub const DEFAULT_ABILITIES: u32 = 0x3F;
pub const ABILITY_INVULNERABLE: u32 = 1 << 8;
pub const ABILITY_MAY_FLY: u32 = 1 << 10;
pub const ABILITY_INSTANT_BUILD: u32 = 1 << 11;
pub const CREATIVE_ABILITIES: u32 =
    DEFAULT_ABILITIES | ABILITY_INVULNERABLE | ABILITY_MAY_FLY | ABILITY_INSTANT_BUILD;
pub const AIR_SUPPLY_TICKS: i16 = lesslands_sim::survival::breath::MAX_AIR;
pub const PLAYER_WIDTH: f32 = 0.6;
pub const PLAYER_HEIGHT: f32 = 1.8;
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
    pub difficulty: lesslands_sim::survival::Difficulty,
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

fn game_mode(mode: Mode) -> GameMode {
    match mode {
        Mode::Survival => GameMode::Survival,
        Mode::Creative => GameMode::Creative,
    }
}

fn difficulty(d: lesslands_sim::survival::Difficulty) -> Difficulty {
    use lesslands_sim::survival::Difficulty as Level;
    match d {
        Level::Peaceful => Difficulty::Peaceful,
        Level::Easy => Difficulty::Easy,
        Level::Normal => Difficulty::Normal,
        Level::Hard => Difficulty::Hard,
    }
}

pub fn start_game(
    world: &WorldInfo<'_>,
    runtime_id: u64,
    eye: Vec3,
    blocks: Vec<BlockEntry>,
    mode: Mode,
) -> StartGame {
    StartGame {
        entity_unique_id: i64::try_from(runtime_id).unwrap_or(i64::MAX),
        entity_runtime_id: runtime_id,
        player_game_mode: game_mode(mode),
        player_position: eye,
        pitch: 0.0,
        yaw: 0.0,
        world_seed: 0,
        spawn_biome_type: SpawnBiomeType::Default,
        user_defined_biome_name: "plains".into(),
        dimension: Dimension::Overworld,
        generator: Generator::Overworld,
        world_game_mode: game_mode(mode),
        hardcore: false,
        difficulty: difficulty(world.difficulty),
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
        blocks,
        multiplayer_correlation_id: "00000000-0000-0000-0000-000000000000".into(),
        server_authoritative_inventory: true,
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

pub fn abilities(unique_id: i64, mode: Mode) -> UpdateAbilities {
    UpdateAbilities {
        entity_unique_id: unique_id,
        player_permissions: PlayerPermissions::Member,
        command_permissions: CommandPermissions::Any,
        layers: vec![AbilityLayer {
            layer_type: AbilityLayerType::Base,
            abilities: (1 << ABILITY_COUNT) - 1,
            values: match mode {
                Mode::Survival => DEFAULT_ABILITIES,
                Mode::Creative => CREATIVE_ABILITIES,
            },
            fly_speed: FLY_SPEED,
            vertical_fly_speed: VERTICAL_FLY_SPEED,
            walk_speed: WALK_SPEED,
        }],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnDataError {
    Nbt(nbt::NbtError),
    ItemVersion(i32),
    TooManyBiomeStrings,
}

impl std::fmt::Display for SpawnDataError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nbt(e) => write!(f, "jigsaw structure data: {e}"),
            Self::ItemVersion(v) => write!(f, "unknown item version {v}"),
            Self::TooManyBiomeStrings => f.write_str("too many biome strings"),
        }
    }
}

impl std::error::Error for SpawnDataError {}

pub fn jigsaw_structure_data() -> Result<JigsawStructureData, SpawnDataError> {
    let root = Tag::Compound(
        JIGSAW_LISTS
            .iter()
            .map(|&name| (name.into(), Tag::List(TAG_COMPOUND, Vec::new())))
            .collect(),
    );
    Ok(JigsawStructureData {
        structure_data: nbt::write("", &root, Encoding::NetworkLittleEndian)
            .map_err(SpawnDataError::Nbt)?,
    })
}

pub fn voxel_shapes(shapes: &vanilla::VoxelShapes) -> VoxelShapes {
    VoxelShapes {
        shapes: shapes
            .shapes
            .iter()
            .map(|s| VoxelShape {
                x_size: s.x_size,
                y_size: s.y_size,
                z_size: s.z_size,
                storage: s.storage.clone(),
                x_coordinates: s.x_coordinates.clone(),
                y_coordinates: s.y_coordinates.clone(),
                z_coordinates: s.z_coordinates.clone(),
            })
            .collect(),
        names: shapes
            .names
            .iter()
            .map(|(name, id)| VoxelShapeName {
                name: name.to_string(),
                id: *id,
            })
            .collect(),
        custom_shape_count: shapes.custom_shape_count,
    }
}

pub fn item_registry(items: &[vanilla::ItemEntry]) -> Result<ItemRegistry, SpawnDataError> {
    Ok(ItemRegistry {
        items: items
            .iter()
            .map(|i| {
                Ok(ItemEntry {
                    name: i.name.to_string(),
                    runtime_id: i.runtime_id,
                    component_based: i.component_based,
                    version: ItemVersion::from_raw(i.version)
                        .map_err(|_| SpawnDataError::ItemVersion(i.version))?,
                    data: i.data.clone(),
                })
            })
            .collect::<Result<_, _>>()?,
    })
}

pub fn block_entries(blocks: &[vanilla::BlockDefinition]) -> Vec<BlockEntry> {
    blocks
        .iter()
        .map(|b| BlockEntry {
            name: b.name.to_string(),
            properties: b.properties.clone(),
        })
        .collect()
}

pub fn actor_identifiers(serialised: &[u8]) -> AvailableActorIdentifiers {
    AvailableActorIdentifiers {
        serialised_identifiers: serialised.to_vec(),
    }
}

pub fn biome_definitions(biomes: &[vanilla::Biome]) -> Result<BiomeDefinitionList, SpawnDataError> {
    let mut strings: Vec<String> = Vec::new();
    let mut index: std::collections::HashMap<String, u16> = std::collections::HashMap::new();
    let mut intern = |s: &str| -> Result<u16, SpawnDataError> {
        if let Some(&i) = index.get(s) {
            return Ok(i);
        }
        let i = u16::try_from(strings.len())
            .ok()
            .filter(|&i| i16::try_from(i).is_ok())
            .ok_or(SpawnDataError::TooManyBiomeStrings)?;
        strings.push(s.to_owned());
        index.insert(s.to_owned(), i);
        Ok(i)
    };
    for b in biomes {
        intern(&b.name)?;
    }
    let mut definitions = Vec::with_capacity(biomes.len());
    for b in biomes {
        let name_index =
            i16::try_from(intern(&b.name)?).map_err(|_| SpawnDataError::TooManyBiomeStrings)?;
        let tags = b
            .tags
            .iter()
            .map(|t| intern(t))
            .collect::<Result<Vec<u16>, _>>()?;
        definitions.push(BiomeDefinition {
            name_index,
            biome_id: VANILLA_BIOME_ID,
            temperature: b.temperature,
            downfall: b.downfall,
            foliage_snow: 0.0,
            depth: b.depth,
            scale: b.scale,
            map_water_colour: b.map_water_colour,
            rain: b.rain,
            tags: Some(tags),
        });
    }
    Ok(BiomeDefinitionList {
        definitions,
        strings,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpawnData {
    pub before_start: Vec<lesslands_proto::packets::ServerPacket>,
    pub blocks: Vec<BlockEntry>,
    pub after_start: Vec<lesslands_proto::packets::ServerPacket>,
}

impl SpawnData {
    pub fn new(data: &Vanilla) -> Result<Self, SpawnDataError> {
        Ok(Self {
            before_start: vec![
                jigsaw_structure_data()?.into(),
                voxel_shapes(&data.voxel_shapes).into(),
            ],
            blocks: block_entries(&data.blocks),
            after_start: vec![
                item_registry(&data.items)?.into(),
                actor_identifiers(&data.actor_identifiers).into(),
                biome_definitions(&data.biomes)?.into(),
            ],
        })
    }
}

pub const PLAYER_FLAGS: [u32; 5] = [
    actor_flag::HAS_GRAVITY,
    actor_flag::CLIMB,
    actor_flag::HAS_COLLISION,
    actor_flag::SHOW_NAME,
    actor_flag::ALWAYS_SHOW_NAME,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayerState {
    pub breathing: bool,
    pub sneaking: bool,
    pub sprinting: bool,
    pub swimming: bool,
}

fn player_flags(m: &mut EntityMetadata, state: PlayerState) {
    for flag in PLAYER_FLAGS {
        m.set_flag(flag, true);
    }
    m.set_flag(actor_flag::BREATHING, state.breathing);
    m.set_flag(actor_flag::SNEAKING, state.sneaking);
    m.set_flag(actor_flag::SPRINTING, state.sprinting);
    m.set_flag(actor_flag::SWIMMING, state.swimming);
}

pub fn air_metadata(runtime_id: u64, air: i16, state: PlayerState, tick: u64) -> SetActorData {
    let mut m = EntityMetadata::new();
    player_flags(&mut m, state);
    m.set(metadata_key::AIR_SUPPLY, MetadataValue::Short(air.max(0)));
    SetActorData {
        entity_runtime_id: runtime_id,
        metadata: m,
        properties: EntityProperties::default(),
        tick,
    }
}

pub fn player_metadata(runtime_id: u64, name: &str, tick: u64) -> SetActorData {
    let mut m = EntityMetadata::new();
    player_flags(
        &mut m,
        PlayerState {
            breathing: true,
            ..PlayerState::default()
        },
    );
    m.set(metadata_key::FLAGS_TWO, MetadataValue::Long(0));
    m.set(metadata_key::COLOR_INDEX, MetadataValue::Byte(0));
    m.set(metadata_key::NAME, MetadataValue::String(name.to_owned()));
    m.set(
        metadata_key::AIR_SUPPLY,
        MetadataValue::Short(AIR_SUPPLY_TICKS),
    );
    m.set(metadata_key::EFFECT_COLOR, MetadataValue::Int(0));
    m.set(metadata_key::EFFECT_AMBIENCE, MetadataValue::Byte(0));
    m.set(metadata_key::PLAYER_FLAGS, MetadataValue::Byte(0));
    m.set(metadata_key::SCALE, MetadataValue::Float(1.0));
    m.set(
        metadata_key::AIR_SUPPLY_MAX,
        MetadataValue::Short(AIR_SUPPLY_TICKS),
    );
    m.set(metadata_key::WIDTH, MetadataValue::Float(PLAYER_WIDTH));
    m.set(metadata_key::HEIGHT, MetadataValue::Float(PLAYER_HEIGHT));
    m.set(metadata_key::ALWAYS_SHOW_NAME_TAG, MetadataValue::Byte(1));
    m.set(metadata_key::PLAYER_HAS_DIED, MetadataValue::Byte(0));
    m.set(metadata_key::VISIBLE_MOB_EFFECTS, MetadataValue::Long(0));
    SetActorData {
        entity_runtime_id: runtime_id,
        metadata: m,
        properties: EntityProperties::default(),
        tick,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesslands_proto::Writer;
    use lesslands_proto::packet::Packet;

    const VECTORS: &str =
        include_str!("../../../../tests/data/differential/packets/SetActorData.json");

    fn first_body() -> Option<Vec<u8>> {
        let start = VECTORS.find("\"body\": \"")? + 9;
        let hex = VECTORS.get(start..)?.split('"').next()?;
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
            .collect()
    }

    #[test]
    fn fresh_player_metadata_matches_dragonfly_through_gophertunnel() -> Result<(), String> {
        let mut w = Writer::new();
        player_metadata(1, "Steve", 0)
            .encode(&mut w)
            .map_err(|e| e.to_string())?;
        assert_eq!(Some(w.into_inner()), first_body());
        Ok(())
    }

    #[test]
    fn fresh_players_breathe_fall_collide_and_climb() {
        let data = player_metadata(7, "Alex", 3);
        for flag in [35, 49, 48, 19] {
            assert!(data.metadata.flag(flag), "flag {flag} unset");
        }
        for flag in [1, 3, 57, 114] {
            assert!(!data.metadata.flag(flag), "flag {flag} set");
        }
        for key in [7, 42] {
            assert_eq!(data.metadata.get(key), Some(&MetadataValue::Short(300)));
        }
    }

    #[test]
    fn air_updates_keep_the_base_flags_and_mirror_the_pose() {
        let state = PlayerState {
            breathing: false,
            swimming: true,
            sprinting: true,
            sneaking: false,
        };
        let data = air_metadata(7, -12, state, 9);
        for flag in [49, 48, 19, 14, 15, 57, 3] {
            assert!(data.metadata.flag(flag), "flag {flag} unset");
        }
        for flag in [35, 1] {
            assert!(!data.metadata.flag(flag), "flag {flag} set");
        }
        assert_eq!(data.metadata.get(7), Some(&MetadataValue::Short(0)));
        assert_eq!(data.metadata.len(), 2);
        let full = air_metadata(
            7,
            300,
            PlayerState {
                breathing: true,
                ..PlayerState::default()
            },
            9,
        );
        assert_eq!(
            full.metadata.get(0),
            player_metadata(7, "Alex", 9).metadata.get(0)
        );
    }

    #[test]
    fn creative_abilities_allow_flight_and_instant_build() {
        let survival = abilities(1, Mode::Survival);
        let creative = abilities(1, Mode::Creative);
        let values = |a: &UpdateAbilities| a.layers.first().map_or(0, |l| l.values);
        assert_eq!(values(&survival) & ABILITY_MAY_FLY, 0);
        assert_eq!(values(&creative), 0x3F | 1 << 8 | 1 << 10 | 1 << 11);
    }
}

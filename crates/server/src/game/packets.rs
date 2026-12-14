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

pub const EMPTY_COMPOUND: &[u8] = &[0x0A, 0x00, 0x00];
pub const JIGSAW_LISTS: [&str; 4] = ["processors", "template_pools", "jigsaws", "structure_sets"];
pub const VANILLA_BIOME_ID: i16 = -1;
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

pub fn start_game(
    world: &WorldInfo<'_>,
    runtime_id: u64,
    eye: Vec3,
    blocks: Vec<BlockEntry>,
) -> StartGame {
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
        blocks,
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

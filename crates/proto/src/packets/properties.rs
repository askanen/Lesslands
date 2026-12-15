#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::fmt::Debug;

use proptest::prelude::*;
use proptest::strategy::Union;
use proptest::test_runner::TestCaseError;

use super::actor::{
    AddItemActor, EntityMetadata, EntityProperties, MetadataValue, MoveActorAbsolute, RemoveActor,
    SetActorData, SetActorMotion, TakeItemActor,
};
use super::block::{BlockActorData, BlockEvent, LevelEvent, UpdateBlock};
use super::chunk::{LevelChunk, NetworkChunkPublisherUpdate};
use super::common::{BlockPos, ChunkPos, Uuid, Vec2, Vec3};
use super::crafting::{
    ContainerSetData, CraftingData, MAX_RECIPE_INPUTS, MAX_RECIPE_OUTPUTS, MAX_RECIPES, RecipeInput,
};
use super::diagnostics::{
    NetworkStackLatency, PacketViolationWarning, ViolationSeverity, ViolationType,
};
use super::inventory::{
    ContainerClose, ContainerOpen, FullContainerName, Interact, InventoryContent, InventorySlot,
    InventoryTransaction, MobEquipment, ReleaseItem, TransactionData, UseItemOnEntity,
};
use super::item::{ItemInstance, ItemStack};
use super::limits::*;
use super::login::{
    ClientToServerHandshake, Disconnect, DisconnectMessage, DisconnectReason, Login, PlayStatus,
    PlayStatusKind, ServerToClientHandshake,
};
use super::movement::{
    ACTOR_FLAG_COUNT, AbilityLayer, AbilityLayerType, ActorFlags, Attribute, AttributeModifier,
    ClientMovementPredictionSync, CommandPermissions, CorrectPlayerMovePrediction, ModifierOperand,
    ModifierOperation, MoveMode, MovePlayer, PredictionType, TeleportData, UpdateAbilities,
    UpdateAttributes,
};
use super::nbt::read_network_nbt;
use super::network_settings::{
    CompressionAlgorithm, NetworkSettings, RequestNetworkSettings, SctpRecoveryProfile,
};
use super::player_auth_input::{
    INPUT_FLAG_COUNT, InputFlag, InputFlags, InputMode, InteractionModel, InventoryAction,
    InventorySourceType, LegacySetItemSlot, PlayMode, PlayerAction, PlayerAuthInput,
    PlayerBlockAction, PredictedResult, TriggerType, UseItemAction, UseItemTransaction,
};
use super::registries::{
    AvailableActorIdentifiers, BiomeDefinition, BiomeDefinitionList, CreativeCategory,
    CreativeContent, CreativeGroup, CreativeItem, ItemEntry, ItemRegistry, ItemVersion,
    JigsawStructureData, VoxelShape, VoxelShapeName, VoxelShapes,
};
use super::resource_packs::{
    ClientCacheStatus, Experiment, PackResponse, ResourcePackClientResponse, ResourcePackStack,
    ResourcePacksInfo, ResourcePacksReadyForValidation, StackResourcePack, TexturePackInfo,
};
use super::sound::LevelSoundEvent;
use super::spawn::{
    ChunkRadiusUpdated, LoadingScreenType, RequestChunkRadius, ServerboundLoadingScreen,
    SetLocalPlayerAsInitialised, SetTime,
};
use super::stack_request::{
    ContainerInfo, DescriptorCount, ItemDescriptor, ItemStackRequest, ItemStackResponse,
    ResultItem, SlotInfo, SlotRef, StackAction, StackRequest, StackResponse,
};
use super::start_game::{
    self, BlockEntry, BroadcastMode, ChatRestrictionLevel, Difficulty, Dimension, EditorWorldType,
    EducationEditionOffer, EducationSharedResourceUri, GameMode, GameRule, GameRuleValue,
    GatheringJoinInfo, Generator, PlayerMovementSettings, PlayerPermissions, ServerJoinInformation,
    SpawnBiomeType, StartGame, StoreEntryPointInfo,
};
use super::survival::{
    ActorEvent, MAX_TEXT_CHAT_ID_LEN, MAX_TEXT_LEN, MAX_TEXT_PARAMETERS, MAX_TEXT_SOURCE_LEN,
    MAX_TEXT_XUID_LEN, PlayerActionPacket, Respawn, RespawnState, Text, TextKind,
};
use super::{ClientPacket, ServerPacket};
use crate::io::{DecodeError, Reader, Writer};
use crate::packet::{Packet, decode_body};
use crate::properties::{config, finite_f32};

fn short() -> impl Strategy<Value = String> {
    "\\PC{0,40}"
}

fn blob(max: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..max)
}

fn vec3() -> impl Strategy<Value = Vec3> {
    (finite_f32(), finite_f32(), finite_f32()).prop_map(|(x, y, z)| Vec3 { x, y, z })
}

fn vec2() -> impl Strategy<Value = Vec2> {
    (finite_f32(), finite_f32()).prop_map(|(x, y)| Vec2 { x, y })
}

fn block_pos() -> impl Strategy<Value = BlockPos> {
    (any::<i32>(), any::<i32>(), any::<i32>()).prop_map(|(x, y, z)| BlockPos { x, y, z })
}

fn chunk_pos() -> impl Strategy<Value = ChunkPos> {
    (any::<i32>(), any::<i32>()).prop_map(|(x, z)| ChunkPos { x, z })
}

fn uuid() -> impl Strategy<Value = Uuid> {
    any::<u128>().prop_map(Uuid)
}

fn small<T: Debug>(s: impl Strategy<Value = T>, max: usize) -> impl Strategy<Value = Vec<T>> {
    prop::collection::vec(s, 0..max)
}

fn raw<R: Copy + Debug + 'static, T: Debug + 'static>(
    raws: &[R],
    from: fn(R) -> Result<T, DecodeError>,
) -> impl Strategy<Value = T> {
    prop::sample::select(raws.to_vec()).prop_map(move |r| from(r).unwrap())
}

fn raw_range<T: Debug + 'static>(
    range: std::ops::RangeInclusive<i32>,
    from: fn(i32) -> Result<T, DecodeError>,
) -> impl Strategy<Value = T> {
    range.prop_map(move |r| from(r).unwrap())
}

fn nbt_string(out: &mut Writer, s: &str) {
    out.string(s).unwrap();
}

#[derive(Debug, Clone)]
enum Nbt {
    Byte(u8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(u32),
    Double(u64),
    ByteArray(Vec<u8>),
    String(String),
    IntList(Vec<i32>),
    StringList(Vec<String>),
    CompoundList(Vec<Vec<(String, Nbt)>>),
    EmptyList,
    Compound(Vec<(String, Nbt)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Nbt {
    fn tag(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::IntList(_) | Self::StringList(_) | Self::CompoundList(_) | Self::EmptyList => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Byte(v) => w.u8(*v),
            Self::Short(v) => w.i16_le(*v),
            Self::Int(v) => w.var_i32(*v),
            Self::Long(v) => w.var_i64(*v),
            Self::Float(bits) => w.u32_le(*bits),
            Self::Double(bits) => w.u64_le(*bits),
            Self::ByteArray(v) => {
                w.var_i32(v.len() as i32);
                w.bytes(v);
            }
            Self::String(s) => nbt_string(w, s),
            Self::IntList(v) => {
                w.u8(3);
                w.var_i32(v.len() as i32);
                v.iter().for_each(|x| w.var_i32(*x));
            }
            Self::StringList(v) => {
                w.u8(8);
                w.var_i32(v.len() as i32);
                v.iter().for_each(|x| nbt_string(w, x));
            }
            Self::CompoundList(v) => {
                w.u8(10);
                w.var_i32(v.len() as i32);
                v.iter().for_each(|members| write_members(w, members));
            }
            Self::EmptyList => {
                w.u8(0);
                w.var_i32(0);
            }
            Self::Compound(members) => write_members(w, members),
            Self::IntArray(v) => {
                w.var_i32(v.len() as i32);
                v.iter().for_each(|x| w.var_i32(*x));
            }
            Self::LongArray(v) => {
                w.var_i32(v.len() as i32);
                v.iter().for_each(|x| w.var_i64(*x));
            }
        }
    }
}

fn write_members(w: &mut Writer, members: &[(String, Nbt)]) {
    for (name, value) in members {
        w.u8(value.tag());
        nbt_string(w, name);
        value.write(w);
    }
    w.u8(0);
}

fn nbt_value() -> impl Strategy<Value = Nbt> {
    let leaf = prop_oneof![
        any::<u8>().prop_map(Nbt::Byte),
        any::<i16>().prop_map(Nbt::Short),
        any::<i32>().prop_map(Nbt::Int),
        any::<i64>().prop_map(Nbt::Long),
        any::<u32>().prop_map(Nbt::Float),
        any::<u64>().prop_map(Nbt::Double),
        blob(12).prop_map(Nbt::ByteArray),
        short().prop_map(Nbt::String),
        small(any::<i32>(), 6).prop_map(Nbt::IntList),
        small(short(), 4).prop_map(Nbt::StringList),
        Just(Nbt::EmptyList),
        small(any::<i32>(), 6).prop_map(Nbt::IntArray),
        small(any::<i64>(), 6).prop_map(Nbt::LongArray),
    ];
    leaf.prop_recursive(5, 48, 4, |inner| {
        prop_oneof![
            small((short(), inner.clone()), 4).prop_map(Nbt::Compound),
            small(small((short(), inner), 3), 3).prop_map(Nbt::CompoundList),
        ]
    })
}

fn nbt_root() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        1 => Just(vec![0u8]),
        8 => small((short(), nbt_value()), 5).prop_map(|members| {
            let mut w = Writer::new();
            w.u8(10);
            nbt_string(&mut w, "");
            write_members(&mut w, &members);
            w.into_inner()
        }),
    ]
}

fn nested_compounds(levels: usize) -> Vec<u8> {
    let mut v = vec![10u8, 0];
    for _ in 0..levels {
        v.extend_from_slice(&[10, 1, b'a']);
    }
    v.extend(std::iter::repeat_n(0u8, levels + 1));
    v
}

fn scan(bytes: &[u8], max: usize) -> (Result<Vec<u8>, DecodeError>, usize) {
    let mut r = Reader::new(bytes);
    let out = read_network_nbt(&mut r, max);
    (out, r.remaining())
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn nbt_skip_returns_exactly_the_bytes_of_a_valid_tree(
        tree in nbt_root(),
        tail in blob(8),
    ) {
        let mut input = tree.clone();
        input.extend_from_slice(&tail);
        let (out, remaining) = scan(&input, MAX_NBT_LEN);
        prop_assert_eq!(out, Ok(tree));
        prop_assert_eq!(remaining, tail.len());
    }

    #[test]
    fn nbt_skip_refuses_every_strict_prefix_and_every_smaller_cap(tree in nbt_root()) {
        for cut in 0..tree.len() {
            prop_assert!(scan(&tree[..cut], MAX_NBT_LEN).0.is_err());
        }
        if tree.len() > 1 {
            let refused = matches!(
                scan(&tree, tree.len() - 1).0,
                Err(DecodeError::LengthTooLarge { .. })
            );
            prop_assert!(refused);
        }
        prop_assert!(scan(&tree, tree.len()).0.is_ok());
    }

    #[test]
    fn nbt_skip_of_arbitrary_bytes_stays_within_the_cap(
        data in blob(160),
        max in 0usize..200,
    ) {
        let (out, remaining) = scan(&data, max);
        if let Ok(out) = out {
            prop_assert!(out.len() <= max);
            prop_assert_eq!(out.len() + remaining, data.len());
            prop_assert_eq!(&out[..], &data[..out.len()]);
            prop_assert_eq!(scan(&out, max).0, Ok(out.clone()));
        }
    }

    #[test]
    fn nbt_skip_of_mutated_trees_never_panics_and_stays_stable(
        tree in nbt_root(),
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 1..6),
    ) {
        let mut data = tree;
        for (at, mask) in flips {
            let len = data.len();
            data[at % len] ^= mask;
        }
        if let Ok(out) = scan(&data, MAX_NBT_LEN).0 {
            prop_assert!(out.len() <= MAX_NBT_LEN);
            prop_assert_eq!(scan(&out, MAX_NBT_LEN).0, Ok(out.clone()));
        }
    }

    #[test]
    fn nbt_skip_bounds_the_nesting(levels in 0usize..(2 * MAX_NBT_DEPTH)) {
        let bytes = nested_compounds(levels);
        let (out, _) = scan(&bytes, 1 << 20);
        if levels < MAX_NBT_DEPTH {
            prop_assert_eq!(out, Ok(bytes));
        } else {
            prop_assert_eq!(out, Err(DecodeError::InvalidValue("nbt depth")));
        }
    }

    #[test]
    fn nbt_skip_bounds_declared_lengths(declared in any::<i32>(), tag in 7u8..=12) {
        let mut w = Writer::new();
        w.u8(10);
        w.var_u32(0);
        w.u8(tag);
        w.var_u32(0);
        if tag == 9 {
            w.u8(1);
        }
        w.var_i32(declared);
        w.bytes(&[0; 8]);
        let (out, _) = scan(w.as_slice(), 1024);
        if let Ok(out) = out {
            prop_assert!(out.len() <= 1024);
        }
    }
}

fn texture_pack() -> impl Strategy<Value = TexturePackInfo> {
    (
        (uuid(), short(), any::<u64>(), short(), short(), short()),
        (any::<bool>(), any::<bool>(), any::<bool>(), short()),
    )
        .prop_map(
            |(
                (uuid, version, size, content_key, sub_pack_name, content_identity),
                (a, b, c, url),
            )| {
                TexturePackInfo {
                    uuid,
                    version,
                    size,
                    content_key,
                    sub_pack_name,
                    content_identity,
                    has_scripts: a,
                    addon_pack: b,
                    rtx_enabled: c,
                    download_url: url,
                }
            },
        )
}

fn experiment() -> impl Strategy<Value = Experiment> {
    (short(), any::<bool>()).prop_map(|(name, enabled)| Experiment { name, enabled })
}

fn item_stack() -> impl Strategy<Value = ItemStack> {
    (
        any::<i32>(),
        any::<u16>(),
        any::<u32>(),
        any::<i32>(),
        blob(12),
    )
        .prop_map(
            |(network_id, count, metadata, block_runtime_id, user_data)| ItemStack {
                network_id,
                count,
                metadata,
                block_runtime_id,
                user_data,
            },
        )
}

fn item_instance() -> impl Strategy<Value = ItemInstance> {
    (
        any::<i16>(),
        any::<u16>(),
        any::<u32>(),
        proptest::option::of(any::<i32>()),
        any::<u32>(),
        blob(12),
    )
        .prop_map(
            |(network_id, count, metadata, stack_network_id, block_runtime_id, user_data)| {
                ItemInstance {
                    network_id,
                    count,
                    metadata,
                    stack_network_id,
                    block_runtime_id,
                    user_data,
                }
            },
        )
}

fn login() -> impl Strategy<Value = Login> {
    (any::<i32>(), blob(48)).prop_map(|(client_protocol, connection_request)| Login {
        client_protocol,
        connection_request,
    })
}

fn server_handshake() -> impl Strategy<Value = ServerToClientHandshake> {
    blob(48).prop_map(|jwt| ServerToClientHandshake { jwt })
}

fn play_status() -> impl Strategy<Value = PlayStatus> {
    raw_range(0..=9, PlayStatusKind::from_raw).prop_map(|status| PlayStatus { status })
}

fn disconnect() -> impl Strategy<Value = Disconnect> {
    (
        raw_range(0..=159, DisconnectReason::from_raw),
        proptest::option::of((short(), short())),
    )
        .prop_map(|(reason, message)| Disconnect {
            reason,
            message: message.map(|(message, filtered_message)| DisconnectMessage {
                message,
                filtered_message,
            }),
        })
}

fn request_network_settings() -> impl Strategy<Value = RequestNetworkSettings> {
    any::<i32>().prop_map(|client_protocol| RequestNetworkSettings { client_protocol })
}

fn network_settings() -> impl Strategy<Value = NetworkSettings> {
    (
        any::<u16>(),
        raw(&[0u16, 0xFFFF], CompressionAlgorithm::from_raw),
        any::<bool>(),
        any::<u8>(),
        finite_f32(),
        raw(&[0u8, 1, 2], SctpRecoveryProfile::from_raw),
    )
        .prop_map(|(a, b, c, d, e, f)| NetworkSettings {
            compression_threshold: a,
            compression_algorithm: b,
            client_throttle: c,
            client_throttle_threshold: d,
            client_throttle_scalar: e,
            sctp_recovery_profile: f,
        })
}

fn resource_packs_info() -> impl Strategy<Value = ResourcePacksInfo> {
    (
        any::<[bool; 4]>(),
        uuid(),
        short(),
        small(texture_pack(), 4),
    )
        .prop_map(|(flags, uuid, version, packs)| ResourcePacksInfo {
            texture_pack_required: flags[0],
            has_addons: flags[1],
            has_scripts: flags[2],
            force_disable_vibrant_visuals: flags[3],
            world_template_uuid: uuid,
            world_template_version: version,
            texture_packs: packs,
        })
}

fn resource_pack_stack() -> impl Strategy<Value = ResourcePackStack> {
    (
        any::<bool>(),
        small(
            (short(), short(), short()).prop_map(|(uuid, version, sub_pack_name)| {
                StackResourcePack {
                    uuid,
                    version,
                    sub_pack_name,
                }
            }),
            4,
        ),
        short(),
        small(experiment(), 4),
        any::<bool>(),
        0u8..=3,
    )
        .prop_map(
            |(a, packs, version, experiments, b, editor)| ResourcePackStack {
                texture_pack_required: a,
                texture_packs: packs,
                base_game_version: version,
                experiments,
                experiments_previously_toggled: b,
                editor_pack_types: editor,
            },
        )
}

fn pack_response() -> impl Strategy<Value = ResourcePackClientResponse> {
    prop_oneof![
        Just(PackResponse::Refused),
        small("\\PC{0,30}", 5)
            .prop_filter("a pack list is never empty on the wire", |v| !v.is_empty())
            .prop_map(PackResponse::SendPacks),
        Just(PackResponse::AllPacksDownloaded),
        Just(PackResponse::Completed),
    ]
    .prop_map(|response| ResourcePackClientResponse { response })
}

fn game_rule() -> impl Strategy<Value = GameRule> {
    (
        short(),
        any::<bool>(),
        prop_oneof![
            Just(GameRuleValue::Unset),
            any::<bool>().prop_map(GameRuleValue::Bool),
            any::<u32>().prop_map(GameRuleValue::Int),
            finite_f32().prop_map(GameRuleValue::Float),
        ],
    )
        .prop_map(|(name, editable, value)| GameRule {
            name,
            editable,
            value,
        })
}

fn join_information() -> impl Strategy<Value = ServerJoinInformation> {
    let gathering = (
        (uuid(), short(), proptest::option::of(uuid())),
        (
            proptest::option::of(short()),
            short(),
            proptest::option::of(uuid()),
        ),
        (proptest::option::of(short()), proptest::option::of(short())),
    )
        .prop_map(
            |(
                (experience_id, experience_name, experience_world_id),
                (experience_world_name, creator_id, target_id),
                (scenario_id, server_id),
            )| GatheringJoinInfo {
                experience_id,
                experience_name,
                experience_world_id,
                experience_world_name,
                creator_id,
                target_id,
                scenario_id,
                server_id,
            },
        );
    (
        proptest::option::of(gathering),
        proptest::option::of((short(), short())),
        proptest::option::of(proptest::option::of(short())),
        proptest::option::of(any::<bool>()),
    )
        .prop_map(
            |(gathering, store, presence, managed)| ServerJoinInformation {
                gathering,
                store_entry_point: store.map(|(store_id, store_name)| StoreEntryPointInfo {
                    store_id,
                    store_name,
                }),
                presence,
                managed_chat_enabled: managed,
            },
        )
}

fn start_game_packet() -> impl Strategy<Value = StartGame> {
    let identity = (
        any::<i64>(),
        any::<u64>(),
        raw_range(0..=6, GameMode::from_raw),
        vec3(),
        finite_f32(),
        finite_f32(),
        any::<i64>(),
        raw(&[0i16, 1], SpawnBiomeType::from_raw),
        short(),
        raw_range(0..=2, Dimension::from_raw),
        raw_range(0..=5, Generator::from_raw),
    );
    let world = (
        raw_range(0..=6, GameMode::from_raw),
        any::<bool>(),
        raw_range(0..=3, Difficulty::from_raw),
        block_pos(),
        raw_range(0..=3, EditorWorldType::from_raw),
        any::<i8>(),
        any::<i32>(),
        raw(&[0u32, 1, 2], EducationEditionOffer::from_raw),
        short(),
        finite_f32(),
        finite_f32(),
    );
    let network = (
        raw_range(0..=4, BroadcastMode::from_raw),
        raw_range(0..=4, BroadcastMode::from_raw),
        small(game_rule(), 5),
        small(experiment(), 4),
        raw(&[0u8, 1, 2, 3], PlayerPermissions::from_raw),
        any::<i32>(),
        any::<[bool; 20]>(),
        short(),
        (any::<i32>(), any::<i32>()),
        raw(&[0u8, 1, 2], ChatRestrictionLevel::from_raw),
    );
    let tail = (
        (short(), short(), short()),
        (any::<i32>(), any::<i32>(), any::<i64>()),
        small((short(), nbt_root()), 4),
        (short(), short(), nbt_root()),
        (any::<u64>(), uuid()),
        proptest::option::of(join_information()),
        [short(), short(), short(), short()],
    );
    (identity, world, network, tail).prop_map(|(identity, world, network, tail)| {
        let mut p = start_game::tests::flat_world();
        let (a, b, c, d, e, f, g, h, i, j, k) = identity;
        p.entity_unique_id = a;
        p.entity_runtime_id = b;
        p.player_game_mode = c;
        p.player_position = d;
        p.pitch = e;
        p.yaw = f;
        p.world_seed = g;
        p.spawn_biome_type = h;
        p.user_defined_biome_name = i;
        p.dimension = j;
        p.generator = k;
        let (a, b, c, d, e, f, g, h, i, j, k) = world;
        p.world_game_mode = a;
        p.hardcore = b;
        p.difficulty = c;
        p.world_spawn = d;
        p.editor_world_type = e;
        p.editor_level_migration_version = f;
        p.day_cycle_lock_time = g;
        p.education_edition_offer = h;
        p.education_product_id = i;
        p.rain_level = j;
        p.lightning_level = k;
        let (a, b, c, d, e, f, g, h, (i, j), k) = network;
        p.xbl_broadcast_mode = a;
        p.platform_broadcast_mode = b;
        p.game_rules = c;
        p.experiments = d;
        p.player_permissions = e;
        p.server_chunk_tick_radius = f;
        p.has_locked_behaviour_pack = g[0];
        p.has_locked_texture_pack = g[1];
        p.from_locked_world_template = g[2];
        p.msa_gamer_tags_only = g[3];
        p.from_world_template = g[4];
        p.world_template_settings_locked = g[5];
        p.only_spawn_v1_villagers = g[6];
        p.persona_disabled = g[7];
        p.custom_skins_disabled = g[8];
        p.emote_chat_muted = g[9];
        p.commands_enabled = g[10];
        p.trial = g[11];
        p.new_nether = g[12];
        p.bonus_chest_enabled = g[13];
        p.server_authoritative_inventory = g[14];
        p.achievements_disabled = g[15];
        p.client_side_generation = g[16];
        p.server_authoritative_sound = g[17];
        p.block_network_ids_are_hashes = g[18];
        p.multiplayer_game = g[19];
        p.base_game_version = h;
        p.limited_world_width = i;
        p.limited_world_depth = j;
        p.chat_restriction_level = k;
        let (
            (button_name, link_uri, level_id),
            (policy, rewind, time),
            blocks,
            (world_name, template, property_data),
            (checksum, template_id),
            join,
            [server_id, scenario_id, world_id, owner_id],
        ) = tail;
        p.education_shared_resource_uri = EducationSharedResourceUri {
            button_name,
            link_uri,
        };
        p.level_id = level_id;
        p.server_editor_connection_policy = policy;
        p.movement_settings = PlayerMovementSettings {
            rewind_history_size: rewind,
            server_authoritative_block_breaking: g[15],
        };
        p.time = time;
        p.blocks = blocks
            .into_iter()
            .map(|(name, properties)| BlockEntry { name, properties })
            .collect();
        p.world_name = world_name;
        p.template_content_identity = template;
        p.property_data = property_data;
        p.server_block_state_checksum = checksum;
        p.world_template_id = template_id;
        p.server_join_information = join;
        p.server_id = server_id;
        p.scenario_id = scenario_id;
        p.world_id = world_id;
        p.owner_id = owner_id;
        p
    })
}

fn item_registry() -> impl Strategy<Value = ItemRegistry> {
    small(
        (
            short(),
            any::<i16>(),
            any::<bool>(),
            raw_range(0..=2, ItemVersion::from_raw),
            nbt_root(),
        ),
        3,
    )
    .prop_map(|items| ItemRegistry {
        items: items
            .into_iter()
            .map(
                |(name, runtime_id, component_based, version, data)| ItemEntry {
                    name,
                    runtime_id,
                    component_based,
                    version,
                    data,
                },
            )
            .collect(),
    })
}

fn creative_content() -> impl Strategy<Value = CreativeContent> {
    (
        small(
            (
                raw(&[0u8, 1, 2, 3, 4, 5, 6], CreativeCategory::from_raw),
                short(),
                item_stack(),
            ),
            3,
        ),
        small((any::<u32>(), item_stack(), any::<u32>()), 3),
    )
        .prop_map(|(groups, items)| CreativeContent {
            groups: groups
                .into_iter()
                .map(|(category, name, icon)| CreativeGroup {
                    category,
                    name,
                    icon,
                })
                .collect(),
            items: items
                .into_iter()
                .map(|(creative_network_id, item, group_index)| CreativeItem {
                    creative_network_id,
                    item,
                    group_index,
                })
                .collect(),
        })
}

fn biome_list() -> impl Strategy<Value = BiomeDefinitionList> {
    let definition = (
        (any::<i16>(), any::<i16>()),
        prop::array::uniform5(finite_f32()),
        any::<i32>(),
        any::<bool>(),
        proptest::option::of(small(any::<u16>(), 4)),
    )
        .prop_map(
            |((name_index, biome_id), f, map_water_colour, rain, tags)| BiomeDefinition {
                name_index,
                biome_id,
                temperature: f[0],
                downfall: f[1],
                foliage_snow: f[2],
                depth: f[3],
                scale: f[4],
                map_water_colour,
                rain,
                tags,
            },
        );
    (small(definition, 3), small(short(), 4)).prop_map(|(definitions, strings)| {
        BiomeDefinitionList {
            definitions,
            strings,
        }
    })
}

fn voxel_shapes() -> impl Strategy<Value = VoxelShapes> {
    let shape = (
        any::<[u8; 3]>(),
        blob(12),
        [
            small(finite_f32(), 4),
            small(finite_f32(), 4),
            small(finite_f32(), 4),
        ],
    )
        .prop_map(|(sizes, storage, [x, y, z])| VoxelShape {
            x_size: sizes[0],
            y_size: sizes[1],
            z_size: sizes[2],
            storage,
            x_coordinates: x,
            y_coordinates: y,
            z_coordinates: z,
        });
    (
        small(shape, 3),
        small(
            (short(), any::<u16>()).prop_map(|(name, id)| VoxelShapeName { name, id }),
            4,
        ),
        any::<u16>(),
    )
        .prop_map(|(shapes, names, custom_shape_count)| VoxelShapes {
            shapes,
            names,
            custom_shape_count,
        })
}

fn update_attributes() -> impl Strategy<Value = UpdateAttributes> {
    let modifier = (
        short(),
        short(),
        finite_f32(),
        raw_range(0..=3, ModifierOperation::from_raw),
        raw_range(0..=2, ModifierOperand::from_raw),
        any::<bool>(),
    )
        .prop_map(
            |(id, name, amount, operation, operand, serializable)| AttributeModifier {
                id,
                name,
                amount,
                operation,
                operand,
                serializable,
            },
        );
    let attribute = (
        prop::array::uniform6(finite_f32()),
        short(),
        small(modifier, 3),
    )
        .prop_map(|(f, name, modifiers)| Attribute {
            min: f[0],
            max: f[1],
            value: f[2],
            default_min: f[3],
            default_max: f[4],
            default: f[5],
            name,
            modifiers,
        });
    (any::<u64>(), small(attribute, 3), any::<u64>()).prop_map(
        |(entity_runtime_id, attributes, tick)| UpdateAttributes {
            entity_runtime_id,
            attributes,
            tick,
        },
    )
}

fn update_abilities() -> impl Strategy<Value = UpdateAbilities> {
    let layer = (
        raw(&[0u16, 1, 2, 3, 4, 5], AbilityLayerType::from_raw),
        any::<u32>(),
        any::<u32>(),
        prop::array::uniform3(finite_f32()),
    )
        .prop_map(|(layer_type, abilities, values, f)| AbilityLayer {
            layer_type,
            abilities,
            values,
            fly_speed: f[0],
            vertical_fly_speed: f[1],
            walk_speed: f[2],
        });
    (
        any::<i64>(),
        raw(&[0u8, 1, 2, 3], PlayerPermissions::from_raw),
        raw(&[0u8, 1, 2, 3, 4, 5], CommandPermissions::from_raw),
        small(layer, 5),
    )
        .prop_map(
            |(entity_unique_id, player_permissions, command_permissions, layers)| UpdateAbilities {
                entity_unique_id,
                player_permissions,
                command_permissions,
                layers,
            },
        )
}

fn move_player() -> impl Strategy<Value = MovePlayer> {
    (
        any::<u64>(),
        vec3(),
        prop::array::uniform3(finite_f32()),
        raw(&[0u8, 1, 2, 3], MoveMode::from_raw),
        any::<bool>(),
        any::<u64>(),
        proptest::option::of((any::<i32>(), any::<i32>())),
        any::<u64>(),
    )
        .prop_map(
            |(id, position, f, mode, on_ground, ridden, teleport, tick)| MovePlayer {
                entity_runtime_id: id,
                position,
                pitch: f[0],
                yaw: f[1],
                head_yaw: f[2],
                mode,
                on_ground,
                ridden_entity_runtime_id: ridden,
                teleport: teleport.map(|(cause, source_entity_type)| TeleportData {
                    cause,
                    source_entity_type,
                }),
                tick,
            },
        )
}

fn correct_prediction() -> impl Strategy<Value = CorrectPlayerMovePrediction> {
    (
        raw(&[0u8, 1], PredictionType::from_raw),
        vec3(),
        vec3(),
        vec2(),
        proptest::option::of(finite_f32()),
        any::<bool>(),
        any::<u64>(),
    )
        .prop_map(
            |(
                prediction_type,
                position,
                delta,
                rotation,
                vehicle_angular_velocity,
                on_ground,
                tick,
            )| {
                CorrectPlayerMovePrediction {
                    prediction_type,
                    position,
                    delta,
                    rotation,
                    vehicle_angular_velocity,
                    on_ground,
                    tick,
                }
            },
        )
}

fn prediction_sync() -> impl Strategy<Value = ClientMovementPredictionSync> {
    (
        small(0..ACTOR_FLAG_COUNT, 12),
        prop::array::uniform12(finite_f32()),
        any::<i64>(),
        any::<bool>(),
    )
        .prop_map(|(flags, f, entity_unique_id, flying)| {
            let mut actor_flags = ActorFlags::default();
            for flag in flags {
                assert!(actor_flags.insert(flag));
            }
            ClientMovementPredictionSync {
                actor_flags,
                bounding_box_scale: f[0],
                bounding_box_width: f[1],
                bounding_box_height: f[2],
                movement_speed: f[3],
                underwater_movement_speed: f[4],
                lava_movement_speed: f[5],
                jump_strength: f[6],
                health: f[7],
                hunger: f[8],
                friction_modifier: f[9],
                bounciness: f[10],
                air_drag_modifier: f[11],
                entity_unique_id,
                flying,
            }
        })
}

fn input_flags() -> impl Strategy<Value = InputFlags> {
    small(0..INPUT_FLAG_COUNT as i32, 12).prop_map(|ids| {
        let mut flags = InputFlags::default();
        for id in ids {
            flags.insert(InputFlag::from_raw(id).unwrap());
        }
        flags
    })
}

fn inventory_action() -> impl Strategy<Value = InventoryAction> {
    (
        raw(&[0u32, 1, 2, 3, 99_999], InventorySourceType::from_raw),
        proptest::option::of(any::<i8>()),
        proptest::option::of(any::<u32>()),
        any::<u32>(),
        item_instance(),
        item_instance(),
    )
        .prop_map(
            |(source_type, window_id, source_flags, slot, old_item, new_item)| InventoryAction {
                source_type,
                window_id,
                source_flags,
                slot,
                old_item,
                new_item,
            },
        )
}

fn use_item_transaction() -> impl Strategy<Value = UseItemTransaction> {
    let legacy = proptest::option::of(small(
        (any::<u8>(), blob(8)).prop_map(|(container_id, slots)| LegacySetItemSlot {
            container_id,
            slots,
        }),
        3,
    ));
    (
        (any::<i32>(), legacy, small(inventory_action(), 3)),
        (
            raw_range(0..=3, UseItemAction::from_raw),
            raw(&[0u8, 1, 2], TriggerType::from_raw),
            block_pos(),
            any::<u8>(),
            any::<i32>(),
            any::<u8>(),
        ),
        (
            item_instance(),
            vec3(),
            vec3(),
            any::<u32>(),
            raw(&[0u8, 1], PredictedResult::from_raw),
            any::<u8>(),
        ),
    )
        .prop_map(|(a, b, c)| UseItemTransaction {
            legacy_request_id: a.0,
            legacy_set_item_slots: a.1,
            actions: a.2,
            action_type: b.0,
            trigger_type: b.1,
            block_position: b.2,
            block_face: b.3,
            hotbar_slot: b.4,
            hand: b.5,
            held_item: c.0,
            position: c.1,
            clicked_position: c.2,
            block_runtime_id: c.3,
            client_prediction: c.4,
            client_cooldown_state: c.5,
        })
}

fn player_auth_input() -> impl Strategy<Value = PlayerAuthInput> {
    let block_action = (
        raw_range(0..=38, PlayerAction::from_raw),
        block_pos(),
        any::<i32>(),
    )
        .prop_map(|(action, position, face)| PlayerBlockAction {
            action,
            position,
            face,
        });
    (
        (
            prop::array::uniform3(finite_f32()),
            vec3(),
            vec2(),
            input_flags(),
            raw(&[0u32, 1, 2, 3, 4, 5], InputMode::from_raw),
            raw(&[0u32, 1, 2, 3, 4, 5, 6, 7, 8], PlayMode::from_raw),
            raw_range(0..=2, InteractionModel::from_raw),
        ),
        (
            prop::array::uniform2(finite_f32()),
            any::<u64>(),
            vec3(),
            proptest::option::of(use_item_transaction().prop_map(Box::new)),
            proptest::option::of(stack_request().prop_map(Box::new)),
            proptest::option::of(small(block_action, 4)),
            proptest::option::of(vec2()),
            proptest::option::of(any::<i64>()),
            (vec2(), vec3(), vec2()),
        ),
    )
        .prop_map(|(a, b)| PlayerAuthInput {
            pitch: a.0[0],
            yaw: a.0[1],
            position: a.1,
            move_vector: a.2,
            head_yaw: a.0[2],
            input_flags: a.3,
            input_mode: a.4,
            play_mode: a.5,
            interaction_model: a.6,
            interact_pitch: b.0[0],
            interact_yaw: b.0[1],
            tick: b.1,
            delta: b.2,
            item_interaction: b.3,
            item_stack_request: b.4,
            block_actions: b.5,
            vehicle_rotation: b.6,
            client_predicted_vehicle: b.7,
            analogue_move_vector: b.8.0,
            camera_orientation: b.8.1,
            raw_move_vector: b.8.2,
        })
}

fn violation() -> impl Strategy<Value = PacketViolationWarning> {
    (
        raw(&[-1i32, 0], ViolationType::from_raw),
        raw(&[-1i32, 0, 1, 2], ViolationSeverity::from_raw),
        any::<i32>(),
        short(),
    )
        .prop_map(
            |(violation_type, severity, packet_id, context)| PacketViolationWarning {
                violation_type,
                severity,
                packet_id,
                context,
            },
        )
}

fn level_chunk() -> impl Strategy<Value = LevelChunk> {
    (
        (chunk_pos(), any::<i32>(), 0..=MAX_SUB_CHUNKS),
        (proptest::option::of(any::<i32>()), any::<bool>()),
        small(any::<u64>(), 4),
        blob(32),
        any::<bool>(),
    )
        .prop_map(
            |(
                (position, dimension, sub_chunk_count),
                (sub_chunk_limit, cache_enabled),
                blob_hashes,
                raw_payload,
                client_biome_update,
            )| {
                LevelChunk {
                    position,
                    dimension,
                    sub_chunk_count,
                    sub_chunk_limit,
                    cache_enabled,
                    blob_hashes,
                    raw_payload,
                    client_biome_update,
                }
            },
        )
}

fn publisher_update() -> impl Strategy<Value = NetworkChunkPublisherUpdate> {
    (block_pos(), any::<u32>(), small(chunk_pos(), 6)).prop_map(
        |(position, radius, saved_chunks)| NetworkChunkPublisherUpdate {
            position,
            radius,
            saved_chunks,
        },
    )
}

fn loading_screen() -> impl Strategy<Value = ServerboundLoadingScreen> {
    (
        raw_range(0..=2, LoadingScreenType::from_raw),
        proptest::option::of(any::<u32>()),
    )
        .prop_map(
            |(screen_type, loading_screen_id)| ServerboundLoadingScreen {
                screen_type,
                loading_screen_id,
            },
        )
}

fn stack_latency() -> impl Strategy<Value = NetworkStackLatency> {
    (any::<i64>(), any::<bool>()).prop_map(|(timestamp, needs_response)| NetworkStackLatency {
        timestamp,
        needs_response,
    })
}

fn actor_identifiers() -> impl Strategy<Value = AvailableActorIdentifiers> {
    blob(48).prop_map(|serialised_identifiers| AvailableActorIdentifiers {
        serialised_identifiers,
    })
}

fn jigsaw() -> impl Strategy<Value = JigsawStructureData> {
    nbt_root().prop_map(|structure_data| JigsawStructureData { structure_data })
}

fn metadata_value() -> impl Strategy<Value = MetadataValue> {
    prop_oneof![
        any::<u8>().prop_map(MetadataValue::Byte),
        any::<i16>().prop_map(MetadataValue::Short),
        any::<i32>().prop_map(MetadataValue::Int),
        finite_f32().prop_map(MetadataValue::Float),
        short().prop_map(MetadataValue::String),
        nbt_root().prop_map(MetadataValue::Compound),
        block_pos().prop_map(MetadataValue::BlockPos),
        any::<i64>().prop_map(MetadataValue::Long),
        vec3().prop_map(MetadataValue::Vec3),
    ]
}

fn set_actor_data() -> impl Strategy<Value = SetActorData> {
    (
        any::<u64>(),
        small((any::<u32>(), metadata_value()), 12),
        small((any::<u32>(), any::<i32>()), 4),
        small((any::<u32>(), finite_f32()), 4),
        any::<u64>(),
    )
        .prop_map(|(entity_runtime_id, entries, ints, floats, tick)| {
            let mut metadata = EntityMetadata::new();
            for (key, value) in entries {
                metadata.set(key, value);
            }
            SetActorData {
                entity_runtime_id,
                metadata,
                properties: EntityProperties { ints, floats },
                tick,
            }
        })
}

fn update_block() -> impl Strategy<Value = UpdateBlock> {
    (block_pos(), any::<u32>(), any::<u32>(), any::<u32>()).prop_map(
        |(position, block_runtime_id, flags, layer)| UpdateBlock {
            position,
            block_runtime_id,
            flags,
            layer,
        },
    )
}

fn level_sound_event() -> impl Strategy<Value = LevelSoundEvent> {
    (
        ("[a-z._]{0,24}", "[a-z:_]{0,24}"),
        vec3(),
        any::<i32>(),
        (any::<bool>(), any::<bool>()),
        any::<i64>(),
        proptest::option::of(vec3()),
    )
        .prop_map(
            |(
                (sound, entity_type),
                position,
                extra_data,
                (baby_mob, disable_relative_volume),
                entity_unique_id,
                fire_at_position,
            )| {
                LevelSoundEvent {
                    sound,
                    position,
                    extra_data,
                    entity_type,
                    baby_mob,
                    disable_relative_volume,
                    entity_unique_id,
                    fire_at_position,
                }
            },
        )
}

fn block_event() -> impl Strategy<Value = BlockEvent> {
    (block_pos(), any::<i32>(), any::<i32>()).prop_map(|(position, event_type, event_data)| {
        BlockEvent {
            position,
            event_type,
            event_data,
        }
    })
}

fn block_actor_data() -> impl Strategy<Value = BlockActorData> {
    (block_pos(), nbt_root()).prop_map(|(position, nbt)| BlockActorData { position, nbt })
}

fn level_event() -> impl Strategy<Value = LevelEvent> {
    (any::<i32>(), vec3(), any::<i32>()).prop_map(|(event, position, data)| LevelEvent {
        event,
        position,
        data,
    })
}

fn container_name() -> impl Strategy<Value = FullContainerName> {
    (any::<u8>(), proptest::option::of(any::<u32>())).prop_map(|(container_id, dynamic_id)| {
        FullContainerName {
            container_id,
            dynamic_id,
        }
    })
}

fn slot_ref() -> impl Strategy<Value = SlotRef> {
    (container_name(), any::<u8>(), any::<i32>()).prop_map(|(container, slot, stack_network_id)| {
        SlotRef {
            container,
            slot,
            stack_network_id,
        }
    })
}

fn descriptor_count() -> impl Strategy<Value = DescriptorCount> {
    let descriptor = prop_oneof![
        Just(ItemDescriptor::Invalid),
        (short(), any::<i32>())
            .prop_map(|(name, metadata)| ItemDescriptor::Default { name, metadata }),
        (short(), any::<i16>()).prop_map(|(expression, version)| ItemDescriptor::MoLang {
            expression,
            version
        }),
        short().prop_map(|tag| ItemDescriptor::ItemTag { tag }),
    ];
    (descriptor, any::<u16>()).prop_map(|(descriptor, count)| DescriptorCount { descriptor, count })
}

fn result_item() -> impl Strategy<Value = ResultItem> {
    (
        proptest::option::of((short(), any::<i32>())),
        any::<i16>(),
        any::<u32>(),
        blob(12),
    )
        .prop_map(
            |(identifier, count, block_runtime_id, user_data)| ResultItem {
                identifier,
                count,
                block_runtime_id,
                user_data,
            },
        )
}

fn stack_action() -> impl Strategy<Value = StackAction> {
    Union::new(vec![
        (any::<u8>(), slot_ref(), slot_ref())
            .prop_map(|(count, source, destination)| StackAction::Take {
                count,
                source,
                destination,
            })
            .boxed(),
        (any::<u8>(), slot_ref(), slot_ref())
            .prop_map(|(count, source, destination)| StackAction::Place {
                count,
                source,
                destination,
            })
            .boxed(),
        (slot_ref(), slot_ref())
            .prop_map(|(source, destination)| StackAction::Swap {
                source,
                destination,
            })
            .boxed(),
        (any::<u8>(), slot_ref(), any::<bool>())
            .prop_map(|(count, source, randomly)| StackAction::Drop {
                count,
                source,
                randomly,
            })
            .boxed(),
        (any::<u8>(), slot_ref())
            .prop_map(|(count, source)| StackAction::Destroy { count, source })
            .boxed(),
        (any::<u8>(), slot_ref())
            .prop_map(|(count, source)| StackAction::Consume { count, source })
            .boxed(),
        any::<u8>()
            .prop_map(|results_slot| StackAction::Create { results_slot })
            .boxed(),
        Just(StackAction::LabTableCombine).boxed(),
        (any::<i32>(), any::<i32>())
            .prop_map(|(primary, secondary)| StackAction::BeaconPayment { primary, secondary })
            .boxed(),
        (any::<i32>(), any::<i32>(), any::<i32>())
            .prop_map(|(hotbar_slot, predicted_durability, stack_network_id)| {
                StackAction::MineBlock {
                    hotbar_slot,
                    predicted_durability,
                    stack_network_id,
                }
            })
            .boxed(),
        (any::<u32>(), any::<u8>())
            .prop_map(|(recipe_network_id, crafts)| StackAction::CraftRecipe {
                recipe_network_id,
                crafts,
            })
            .boxed(),
        (any::<u32>(), any::<u8>(), small(descriptor_count(), 3))
            .prop_map(
                |(recipe_network_id, crafts, ingredients)| StackAction::AutoCraftRecipe {
                    recipe_network_id,
                    crafts,
                    ingredients,
                },
            )
            .boxed(),
        (any::<u32>(), any::<u8>())
            .prop_map(
                |(creative_item_network_id, crafts)| StackAction::CraftCreative {
                    creative_item_network_id,
                    crafts,
                },
            )
            .boxed(),
        (any::<u32>(), any::<i32>())
            .prop_map(
                |(recipe_network_id, filter_string_index)| StackAction::CraftRecipeOptional {
                    recipe_network_id,
                    filter_string_index,
                },
            )
            .boxed(),
        (any::<i32>(), any::<u8>(), any::<i32>())
            .prop_map(
                |(recipe_network_id, crafts, cost)| StackAction::CraftGrindstone {
                    recipe_network_id,
                    crafts,
                    cost,
                },
            )
            .boxed(),
        (short(), any::<u8>())
            .prop_map(|(pattern, times)| StackAction::CraftLoom { pattern, times })
            .boxed(),
        (short(), any::<u8>())
            .prop_map(|(track, crafts)| StackAction::CraftDiscPress { track, crafts })
            .boxed(),
        Just(StackAction::CraftNonImplemented).boxed(),
        (small(result_item(), 3), any::<u8>())
            .prop_map(|(results, times)| StackAction::CraftResultsDeprecated { results, times })
            .boxed(),
    ])
}

fn stack_request() -> impl Strategy<Value = StackRequest> {
    (
        any::<i32>(),
        small(stack_action(), 5),
        small(short(), 3),
        any::<i32>(),
    )
        .prop_map(
            |(request_id, actions, filter_strings, filter_cause)| StackRequest {
                request_id,
                actions,
                filter_strings,
                filter_cause,
            },
        )
}

fn item_stack_request() -> impl Strategy<Value = ItemStackRequest> {
    small(stack_request(), 4).prop_map(|requests| ItemStackRequest { requests })
}

fn slot_info() -> impl Strategy<Value = SlotInfo> {
    (
        (any::<u8>(), any::<u8>(), any::<u8>()),
        proptest::option::of(any::<i32>()),
        short(),
        proptest::option::of(short()),
        any::<i16>(),
    )
        .prop_map(
            |((slot, hotbar_slot, count), stack_network_id, custom_name, filtered, durability)| {
                SlotInfo {
                    slot,
                    hotbar_slot,
                    count,
                    stack_network_id,
                    custom_name,
                    filtered_custom_name: filtered,
                    durability_correction: i32::from(durability),
                }
            },
        )
}

fn item_stack_response() -> impl Strategy<Value = ItemStackResponse> {
    let container = (container_name(), small(slot_info(), 4))
        .prop_map(|(container, slots)| ContainerInfo { container, slots });
    let response = (
        any::<u8>(),
        any::<i32>(),
        proptest::option::of(small(container, 3)),
    )
        .prop_map(|(status, request_id, containers)| StackResponse {
            status,
            request_id,
            containers,
        });
    small(response, 4).prop_map(|responses| ItemStackResponse { responses })
}

fn add_item_actor() -> impl Strategy<Value = AddItemActor> {
    (
        (any::<i64>(), any::<u64>(), item_instance()),
        (vec3(), vec3()),
        small((any::<u32>(), metadata_value()), 6),
        any::<bool>(),
    )
        .prop_map(|(ids, motion, entries, from_fishing)| {
            let mut metadata = EntityMetadata::new();
            for (key, value) in entries {
                metadata.set(key, value);
            }
            AddItemActor {
                entity_unique_id: ids.0,
                entity_runtime_id: ids.1,
                item: ids.2,
                position: motion.0,
                velocity: motion.1,
                metadata,
                from_fishing,
            }
        })
}

fn move_actor_absolute() -> impl Strategy<Value = MoveActorAbsolute> {
    (any::<u64>(), any::<u8>(), vec3(), any::<[u8; 3]>()).prop_map(
        |(entity_runtime_id, flags, position, angles)| MoveActorAbsolute {
            entity_runtime_id,
            flags,
            position,
            pitch: angles[0],
            yaw: angles[1],
            head_yaw: angles[2],
        },
    )
}

fn inventory_content() -> impl Strategy<Value = InventoryContent> {
    (
        any::<u32>(),
        small(item_instance(), 6),
        container_name(),
        item_instance(),
    )
        .prop_map(
            |(window_id, content, container, storage_item)| InventoryContent {
                window_id,
                content,
                container,
                storage_item,
            },
        )
}

fn inventory_slot() -> impl Strategy<Value = InventorySlot> {
    (
        any::<u32>(),
        any::<u32>(),
        proptest::option::of(container_name()),
        proptest::option::of(item_instance()),
        item_instance(),
    )
        .prop_map(
            |(window_id, slot, container, storage_item, new_item)| InventorySlot {
                window_id,
                slot,
                container,
                storage_item,
                new_item,
            },
        )
}

fn mob_equipment() -> impl Strategy<Value = MobEquipment> {
    (any::<u64>(), item_instance(), any::<[u8; 3]>()).prop_map(
        |(entity_runtime_id, new_item, slots)| MobEquipment {
            entity_runtime_id,
            new_item,
            inventory_slot: slots[0],
            hotbar_slot: slots[1],
            window_id: slots[2],
        },
    )
}

fn interact() -> impl Strategy<Value = Interact> {
    (any::<u8>(), any::<u64>(), proptest::option::of(vec3())).prop_map(
        |(action, target_runtime_id, position)| Interact {
            action,
            target_runtime_id,
            position,
        },
    )
}

fn inventory_transaction() -> impl Strategy<Value = InventoryTransaction> {
    let data = prop_oneof![
        Just(TransactionData::Normal),
        Just(TransactionData::Mismatch),
        use_item_transaction().prop_map(|t| TransactionData::UseItem(Box::new(t))),
        (
            (any::<u64>(), any::<i32>(), any::<i32>(), any::<u8>()),
            item_instance(),
            vec3(),
            vec3(),
        )
            .prop_map(|(a, held_item, position, clicked_position)| {
                TransactionData::UseItemOnEntity(Box::new(UseItemOnEntity {
                    target_runtime_id: a.0,
                    action_type: a.1,
                    hotbar_slot: a.2,
                    hand: a.3,
                    held_item,
                    position,
                    clicked_position,
                }))
            }),
        (
            any::<i32>(),
            any::<i32>(),
            item_instance(),
            vec3(),
            any::<u8>(),
        )
            .prop_map(
                |(action_type, hotbar_slot, held_item, head_position, hand)| {
                    TransactionData::ReleaseItem(Box::new(ReleaseItem {
                        action_type,
                        hotbar_slot,
                        held_item,
                        head_position,
                        hand,
                    }))
                }
            ),
    ];
    (use_item_transaction(), data).prop_map(|(t, data)| {
        let data = match data {
            TransactionData::UseItem(mut inner) => {
                inner.legacy_request_id = 0;
                inner.legacy_set_item_slots = None;
                inner.actions = Vec::new();
                TransactionData::UseItem(inner)
            }
            other => other,
        };
        InventoryTransaction {
            legacy_request_id: t.legacy_request_id,
            legacy_set_item_slots: t.legacy_set_item_slots,
            actions: t.actions,
            data,
        }
    })
}

fn respawn() -> impl Strategy<Value = Respawn> {
    (vec3(), 0u8..3, any::<u64>()).prop_map(|(position, state, entity_runtime_id)| Respawn {
        position,
        state: RespawnState::from_raw(state).unwrap(),
        entity_runtime_id,
    })
}

fn actor_event() -> impl Strategy<Value = ActorEvent> {
    (
        any::<u64>(),
        any::<u8>(),
        any::<i32>(),
        prop::option::of(vec3()),
    )
        .prop_map(
            |(entity_runtime_id, event, data, fire_at_position)| ActorEvent {
                entity_runtime_id,
                event,
                data,
                fire_at_position,
            },
        )
}

fn player_action_packet() -> impl Strategy<Value = PlayerActionPacket> {
    (
        any::<u64>(),
        0i32..39,
        block_pos(),
        block_pos(),
        any::<i32>(),
    )
        .prop_map(
            |(entity_runtime_id, action, block_position, result_position, face)| {
                PlayerActionPacket {
                    entity_runtime_id,
                    action: PlayerAction::from_raw(action).unwrap(),
                    block_position,
                    result_position,
                    face,
                }
            },
        )
}

fn text() -> impl Strategy<Value = Text> {
    (
        0u8..12,
        any::<bool>(),
        "\\PC{0,20}",
        "\\PC{1,40}",
        small(short(), MAX_TEXT_PARAMETERS),
        any::<bool>(),
        "[0-9]{0,20}",
        short(),
        prop::option::of(short()),
    )
        .prop_map(
            |(
                kind,
                needs_translation,
                source,
                message,
                parameters,
                queue,
                xuid,
                chat,
                filtered,
            )| {
                let kind = TextKind::from_raw(kind).unwrap();
                let authored = matches!(
                    kind,
                    TextKind::Chat | TextKind::Whisper | TextKind::Announcement
                );
                let with_parameters = matches!(
                    kind,
                    TextKind::Translation | TextKind::Popup | TextKind::JukeboxPopup
                );
                Text {
                    kind,
                    needs_translation,
                    source_name: if authored { source } else { String::new() },
                    message,
                    parameters: if with_parameters {
                        parameters
                    } else {
                        Vec::new()
                    },
                    queue: with_parameters && queue,
                    xuid,
                    platform_chat_id: chat,
                    filtered_message: filtered,
                }
            },
        )
}

fn flips() -> impl Strategy<Value = Vec<(usize, u8)>> {
    prop::collection::vec((any::<usize>(), any::<u8>()), 0..4)
}

fn mutate(bytes: &[u8], flips: &[(usize, u8)], cut: usize, extra: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for &(at, mask) in flips {
        if !out.is_empty() {
            let len = out.len();
            out[at % len] ^= mask;
        }
    }
    if cut.is_multiple_of(4) {
        out.truncate((cut / 4) % (bytes.len() + 1));
    }
    out.extend_from_slice(extra);
    out
}

fn encode<P: Packet>(p: &P) -> Vec<u8> {
    let mut w = Writer::new();
    p.encode(&mut w).unwrap();
    w.into_inner()
}

fn check<P: Packet + PartialEq + Debug>(
    p: &P,
    flips: &[(usize, u8)],
    cut: usize,
    extra: &[u8],
) -> Result<(), TestCaseError> {
    let bytes = encode(p);
    let decoded = decode_body::<P>(&bytes);
    prop_assert_eq!(decoded.as_ref(), Ok(p));
    prop_assert_eq!(encode(decoded.as_ref().unwrap()), bytes.clone());
    if P::ID != AvailableActorIdentifiers::ID {
        for end in 0..bytes.len() {
            prop_assert!(P::decode(&mut Reader::new(&bytes[..end])).is_err());
        }
    }
    let mutated = mutate(&bytes, flips, cut, extra);
    if let Ok(q) = decode_body::<P>(&mutated) {
        let again = encode(&q);
        let q2 = decode_body::<P>(&again);
        prop_assert!(q2.is_ok());
        prop_assert_eq!(encode(&q2.unwrap()), again);
    }
    Ok(())
}

macro_rules! packet_properties {
    ($($name:ident: $ty:ty = $strategy:expr;)*) => {
        proptest! {
            #![proptest_config(config(128))]
            $(
                #[test]
                fn $name(
                    p in $strategy,
                    flips in flips(),
                    cut in any::<usize>(),
                    extra in blob(4),
                ) {
                    check::<$ty>(&p, &flips, cut, &extra)?;
                }
            )*
        }

        fn samples() -> Vec<BoxedStrategy<(u32, Vec<u8>)>> {
            vec![$(
                ($strategy)
                    .prop_map(|p: $ty| (<$ty as Packet>::ID, encode(&p)))
                    .boxed()
            ),*]
        }
    };
}

fn unit<P: Packet + Clone + Debug + 'static>(value: P) -> impl Strategy<Value = P> {
    Just(value)
}

packet_properties! {
    request_network_settings_round_trip: RequestNetworkSettings = request_network_settings();
    network_settings_round_trip: NetworkSettings = network_settings();
    login_round_trip: Login = login();
    server_to_client_handshake_round_trip: ServerToClientHandshake = server_handshake();
    client_to_server_handshake_round_trip: ClientToServerHandshake = unit(ClientToServerHandshake);
    play_status_round_trip: PlayStatus = play_status();
    disconnect_round_trip: Disconnect = disconnect();
    resource_packs_info_round_trip: ResourcePacksInfo = resource_packs_info();
    resource_pack_stack_round_trip: ResourcePackStack = resource_pack_stack();
    resource_pack_client_response_round_trip: ResourcePackClientResponse = pack_response();
    resource_packs_ready_round_trip: ResourcePacksReadyForValidation = unit(ResourcePacksReadyForValidation);
    client_cache_status_round_trip: ClientCacheStatus = any::<bool>().prop_map(|enabled| ClientCacheStatus { enabled });
    start_game_round_trip: StartGame = start_game_packet();
    item_registry_round_trip: ItemRegistry = item_registry();
    creative_content_round_trip: CreativeContent = creative_content();
    biome_definition_list_round_trip: BiomeDefinitionList = biome_list();
    available_actor_identifiers_round_trip: AvailableActorIdentifiers = actor_identifiers();
    jigsaw_structure_data_round_trip: JigsawStructureData = jigsaw();
    voxel_shapes_round_trip: VoxelShapes = voxel_shapes();
    update_attributes_round_trip: UpdateAttributes = update_attributes();
    update_abilities_round_trip: UpdateAbilities = update_abilities();
    set_time_round_trip: SetTime = any::<i32>().prop_map(|time| SetTime { time });
    chunk_radius_updated_round_trip: ChunkRadiusUpdated = any::<i32>().prop_map(|chunk_radius| ChunkRadiusUpdated { chunk_radius });
    request_chunk_radius_round_trip: RequestChunkRadius = (any::<i32>(), any::<u8>()).prop_map(|(chunk_radius, max_chunk_radius)| RequestChunkRadius { chunk_radius, max_chunk_radius });
    set_local_player_initialised_round_trip: SetLocalPlayerAsInitialised = any::<u64>().prop_map(|entity_runtime_id| SetLocalPlayerAsInitialised { entity_runtime_id });
    serverbound_loading_screen_round_trip: ServerboundLoadingScreen = loading_screen();
    network_chunk_publisher_update_round_trip: NetworkChunkPublisherUpdate = publisher_update();
    level_chunk_round_trip: LevelChunk = level_chunk();
    move_player_round_trip: MovePlayer = move_player();
    correct_player_move_prediction_round_trip: CorrectPlayerMovePrediction = correct_prediction();
    client_movement_prediction_sync_round_trip: ClientMovementPredictionSync = prediction_sync();
    player_auth_input_round_trip: PlayerAuthInput = player_auth_input();
    network_stack_latency_round_trip: NetworkStackLatency = stack_latency();
    packet_violation_warning_round_trip: PacketViolationWarning = violation();
    set_actor_data_round_trip: SetActorData = set_actor_data();
    update_block_round_trip: UpdateBlock = update_block();
    level_event_round_trip: LevelEvent = level_event();
    block_event_round_trip: BlockEvent = block_event();
    block_actor_data_round_trip: BlockActorData = block_actor_data();
    level_sound_event_round_trip: LevelSoundEvent = level_sound_event();
    add_item_actor_round_trip: AddItemActor = add_item_actor();
    remove_actor_round_trip: RemoveActor = any::<i64>().prop_map(|entity_unique_id| RemoveActor { entity_unique_id });
    take_item_actor_round_trip: TakeItemActor = (any::<u64>(), any::<u64>()).prop_map(|(item_runtime_id, taker_runtime_id)| TakeItemActor { item_runtime_id, taker_runtime_id });
    move_actor_absolute_round_trip: MoveActorAbsolute = move_actor_absolute();
    set_actor_motion_round_trip: SetActorMotion = (any::<u64>(), vec3(), any::<u64>()).prop_map(|(entity_runtime_id, velocity, tick)| SetActorMotion { entity_runtime_id, velocity, tick });
    inventory_content_round_trip: InventoryContent = inventory_content();
    inventory_slot_round_trip: InventorySlot = inventory_slot();
    mob_equipment_round_trip: MobEquipment = mob_equipment();
    interact_round_trip: Interact = interact();
    container_open_round_trip: ContainerOpen = (any::<u8>(), any::<u8>(), block_pos(), any::<i64>()).prop_map(|(window_id, container_type, position, entity_unique_id)| ContainerOpen { window_id, container_type, position, entity_unique_id });
    container_close_round_trip: ContainerClose = (any::<u8>(), any::<u8>(), any::<bool>()).prop_map(|(window_id, container_type, server_side)| ContainerClose { window_id, container_type, server_side });
    inventory_transaction_round_trip: InventoryTransaction = inventory_transaction();
    item_stack_request_round_trip: ItemStackRequest = item_stack_request();
    item_stack_response_round_trip: ItemStackResponse = item_stack_response();
    respawn_round_trip: Respawn = respawn();
    actor_event_round_trip: ActorEvent = actor_event();
    player_action_packet_round_trip: PlayerActionPacket = player_action_packet();
    text_round_trip: Text = text();
}

fn request_bounds(q: &StackRequest) -> bool {
    q.actions.len() <= MAX_STACK_ACTIONS
        && q.filter_strings.len() <= MAX_FILTER_STRINGS
        && q.filter_strings
            .iter()
            .all(|s| s.len() <= MAX_SHORT_STRING_LEN)
        && q.actions.iter().all(|a| match a {
            StackAction::AutoCraftRecipe { ingredients, .. } => {
                ingredients.len() <= MAX_STACK_INGREDIENTS
            }
            StackAction::CraftResultsDeprecated { results, .. } => {
                results.len() <= MAX_STACK_RESULTS
                    && results
                        .iter()
                        .all(|r| r.user_data.len() <= MAX_ITEM_USER_DATA_LEN)
            }
            _ => true,
        })
}

fn client_bounds(p: &ClientPacket) -> bool {
    match p {
        ClientPacket::Login(p) => p.connection_request.len() <= MAX_LOGIN_REQUEST_LEN,
        ClientPacket::ResourcePackClientResponse(p) => match &p.response {
            PackResponse::SendPacks(ids) => {
                ids.len() <= MAX_RESOURCE_PACKS && ids.iter().all(|id| id.len() <= MAX_PACK_ID_LEN)
            }
            _ => true,
        },
        ClientPacket::PlayerAuthInput(p) => {
            p.input_flags.len() <= INPUT_FLAG_COUNT
                && p.block_actions
                    .as_ref()
                    .is_none_or(|a| a.len() <= MAX_BLOCK_ACTIONS)
                && p.item_stack_request.as_deref().is_none_or(request_bounds)
                && p.item_interaction.as_ref().is_none_or(|t| {
                    t.actions.len() <= MAX_INVENTORY_ACTIONS
                        && t.held_item.user_data.len() <= MAX_ITEM_USER_DATA_LEN
                        && t.actions.iter().all(|a| {
                            a.old_item.user_data.len() <= MAX_ITEM_USER_DATA_LEN
                                && a.new_item.user_data.len() <= MAX_ITEM_USER_DATA_LEN
                        })
                        && t.legacy_set_item_slots.as_ref().is_none_or(|s| {
                            s.len() <= MAX_LEGACY_SET_ITEM_SLOTS
                                && s.iter().all(|x| x.slots.len() <= MAX_LEGACY_SLOTS_LEN)
                        })
                })
        }
        ClientPacket::PacketViolationWarning(p) => p.context.len() <= MAX_VIOLATION_CONTEXT_LEN,
        ClientPacket::ItemStackRequest(p) => {
            p.requests.len() <= MAX_STACK_REQUESTS && p.requests.iter().all(request_bounds)
        }
        ClientPacket::InventoryTransaction(p) => {
            p.actions.len() <= MAX_INVENTORY_ACTIONS
                && p.legacy_set_item_slots.as_ref().is_none_or(|s| {
                    s.len() <= MAX_LEGACY_SET_ITEM_SLOTS
                        && s.iter().all(|x| x.slots.len() <= MAX_LEGACY_SLOTS_LEN)
                })
        }
        ClientPacket::MobEquipment(p) => p.new_item.user_data.len() <= MAX_ITEM_USER_DATA_LEN,
        ClientPacket::Interact(_) | ClientPacket::ContainerClose(_) => true,
        ClientPacket::RequestNetworkSettings(_)
        | ClientPacket::ClientToServerHandshake(_)
        | ClientPacket::ClientCacheStatus(_)
        | ClientPacket::ResourcePacksReadyForValidation(_)
        | ClientPacket::RequestChunkRadius(_)
        | ClientPacket::SetLocalPlayerAsInitialised(_)
        | ClientPacket::ServerboundLoadingScreen(_)
        | ClientPacket::ClientMovementPredictionSync(_)
        | ClientPacket::NetworkStackLatency(_)
        | ClientPacket::Respawn(_)
        | ClientPacket::PlayerActionPacket(_) => true,
    }
}

fn server_bounds(p: &ServerPacket) -> bool {
    match p {
        ServerPacket::ServerToClientHandshake(p) => p.jwt.len() <= MAX_HANDSHAKE_JWT_LEN,
        ServerPacket::Disconnect(p) => p.message.as_ref().is_none_or(|m| {
            m.message.len() <= MAX_DISCONNECT_MESSAGE_LEN
                && m.filtered_message.len() <= MAX_DISCONNECT_MESSAGE_LEN
        }),
        ServerPacket::ResourcePacksInfo(p) => {
            p.texture_packs.len() <= MAX_RESOURCE_PACKS
                && p.world_template_version.len() <= MAX_SHORT_STRING_LEN
                && p.texture_packs.iter().all(|t| {
                    t.version.len() <= MAX_SHORT_STRING_LEN
                        && t.content_key.len() <= MAX_SHORT_STRING_LEN
                        && t.download_url.len() <= MAX_URL_LEN
                })
        }
        ServerPacket::ResourcePackStack(p) => {
            p.texture_packs.len() <= MAX_RESOURCE_PACKS
                && p.experiments.len() <= MAX_EXPERIMENTS
                && p.editor_pack_types <= 3
        }
        ServerPacket::JigsawStructureData(p) => p.structure_data.len() <= MAX_LARGE_NBT_LEN,
        ServerPacket::BlockActorData(p) => p.nbt.len() <= MAX_NBT_LEN,
        ServerPacket::VoxelShapes(p) => {
            p.shapes.len() <= MAX_VOXEL_SHAPES
                && p.names.len() <= MAX_VOXEL_NAMES
                && p.shapes.iter().all(|s| {
                    s.storage.len() <= MAX_VOXEL_STORAGE
                        && s.x_coordinates.len() <= MAX_VOXEL_COORDINATES
                        && s.y_coordinates.len() <= MAX_VOXEL_COORDINATES
                        && s.z_coordinates.len() <= MAX_VOXEL_COORDINATES
                })
        }
        ServerPacket::StartGame(p) => {
            p.game_rules.len() <= MAX_GAME_RULES
                && p.experiments.len() <= MAX_EXPERIMENTS
                && p.blocks.len() <= MAX_BLOCK_ENTRIES
                && p.blocks.iter().all(|b| b.properties.len() <= MAX_NBT_LEN)
                && p.property_data.len() <= MAX_NBT_LEN
        }
        ServerPacket::ItemRegistry(p) => {
            p.items.len() <= MAX_ITEM_ENTRIES && p.items.iter().all(|i| i.data.len() <= MAX_NBT_LEN)
        }
        ServerPacket::AvailableActorIdentifiers(p) => {
            p.serialised_identifiers.len() <= MAX_LARGE_NBT_LEN
        }
        ServerPacket::BiomeDefinitionList(p) => {
            p.definitions.len() <= MAX_BIOMES
                && p.strings.len() <= MAX_BIOME_STRINGS
                && p.definitions
                    .iter()
                    .all(|d| d.tags.as_ref().is_none_or(|t| t.len() <= MAX_BIOME_TAGS))
        }
        ServerPacket::CreativeContent(p) => {
            p.groups.len() <= MAX_CREATIVE_GROUPS
                && p.items.len() <= MAX_CREATIVE_ITEMS
                && p.items
                    .iter()
                    .all(|i| i.item.user_data.len() <= MAX_ITEM_USER_DATA_LEN)
        }
        ServerPacket::UpdateAttributes(p) => {
            p.attributes.len() <= MAX_ATTRIBUTES
                && p.attributes
                    .iter()
                    .all(|a| a.modifiers.len() <= MAX_ATTRIBUTE_MODIFIERS)
        }
        ServerPacket::UpdateAbilities(p) => p.layers.len() <= MAX_ABILITY_LAYERS,
        ServerPacket::NetworkChunkPublisherUpdate(p) => p.saved_chunks.len() <= MAX_SAVED_CHUNKS,
        ServerPacket::LevelChunk(p) => {
            p.sub_chunk_count <= MAX_SUB_CHUNKS
                && p.blob_hashes.len() <= MAX_BLOB_HASHES
                && p.raw_payload.len() <= MAX_CHUNK_PAYLOAD_LEN
        }
        ServerPacket::SetActorData(p) => {
            p.metadata.len() <= MAX_METADATA_ENTRIES
                && p.metadata.entries().windows(2).all(|w| w[0].0 < w[1].0)
                && p.metadata.entries().iter().all(|(_, v)| match v {
                    MetadataValue::String(s) => s.len() <= MAX_METADATA_STRING_LEN,
                    MetadataValue::Compound(c) => c.len() <= MAX_NBT_LEN,
                    _ => true,
                })
                && p.properties.ints.len() <= MAX_ENTITY_PROPERTIES
                && p.properties.floats.len() <= MAX_ENTITY_PROPERTIES
        }
        ServerPacket::InventoryContent(p) => p.content.len() <= MAX_CONTAINER_SLOTS,
        ServerPacket::ItemStackResponse(p) => {
            p.responses.len() <= MAX_STACK_REQUESTS
                && p.responses.iter().all(|r| {
                    r.containers.as_ref().is_none_or(|c| {
                        c.len() <= MAX_RESPONSE_CONTAINERS
                            && c.iter().all(|c| {
                                c.slots.len() <= MAX_RESPONSE_SLOTS
                                    && c.slots
                                        .iter()
                                        .all(|s| i16::try_from(s.durability_correction).is_ok())
                            })
                    })
                })
        }
        ServerPacket::AddItemActor(p) => p.metadata.len() <= MAX_METADATA_ENTRIES,
        ServerPacket::LevelSoundEvent(p) => {
            p.sound.len() <= MAX_SHORT_STRING_LEN && p.entity_type.len() <= MAX_SHORT_STRING_LEN
        }
        ServerPacket::Text(p) => {
            p.message.len() <= MAX_TEXT_LEN
                && !p.message.is_empty()
                && p.source_name.len() <= MAX_TEXT_SOURCE_LEN
                && p.parameters.len() <= MAX_TEXT_PARAMETERS
                && p.parameters.iter().all(|x| x.len() <= MAX_TEXT_LEN)
                && p.xuid.len() <= MAX_TEXT_XUID_LEN
                && p.platform_chat_id.len() <= MAX_TEXT_CHAT_ID_LEN
                && p.filtered_message
                    .as_ref()
                    .is_none_or(|m| m.len() <= MAX_TEXT_LEN)
        }
        ServerPacket::CraftingData(p) => {
            let inputs = |i: &[RecipeInput]| i.len() <= MAX_RECIPE_INPUTS;
            let outputs = |o: &[ItemStack]| {
                o.len() <= MAX_RECIPE_OUTPUTS
                    && o.iter()
                        .all(|i| i.user_data.len() <= MAX_ITEM_USER_DATA_LEN)
            };
            p.shaped.len() <= MAX_RECIPES
                && p.shapeless.len() <= MAX_RECIPES
                && p.multi.len() <= MAX_RECIPES
                && p.user_data_shapeless.len() <= MAX_RECIPES
                && p.shaped.iter().all(|r| {
                    inputs(&r.input)
                        && outputs(&r.output)
                        && (1..=3).contains(&r.width)
                        && (1..=3).contains(&r.height)
                        && usize::try_from(r.width * r.height).ok() == Some(r.input.len())
                })
                && p.shapeless
                    .iter()
                    .chain(&p.user_data_shapeless)
                    .all(|r| inputs(&r.input) && outputs(&r.output))
        }
        ServerPacket::NetworkSettings(_)
        | ServerPacket::ContainerSetData(_)
        | ServerPacket::BlockEvent(_)
        | ServerPacket::Respawn(_)
        | ServerPacket::ActorEvent(_)
        | ServerPacket::RemoveActor(_)
        | ServerPacket::TakeItemActor(_)
        | ServerPacket::MoveActorAbsolute(_)
        | ServerPacket::SetActorMotion(_)
        | ServerPacket::InventorySlot(_)
        | ServerPacket::MobEquipment(_)
        | ServerPacket::ContainerOpen(_)
        | ServerPacket::ContainerClose(_)
        | ServerPacket::UpdateBlock(_)
        | ServerPacket::LevelEvent(_)
        | ServerPacket::PlayStatus(_)
        | ServerPacket::SetTime(_)
        | ServerPacket::ChunkRadiusUpdated(_)
        | ServerPacket::MovePlayer(_)
        | ServerPacket::CorrectPlayerMovePrediction(_)
        | ServerPacket::NetworkStackLatency(_) => true,
    }
}

fn client_ids() -> Vec<u32> {
    vec![
        RequestNetworkSettings::ID,
        Login::ID,
        ClientToServerHandshake::ID,
        ClientCacheStatus::ID,
        ResourcePackClientResponse::ID,
        ResourcePacksReadyForValidation::ID,
        RequestChunkRadius::ID,
        SetLocalPlayerAsInitialised::ID,
        ServerboundLoadingScreen::ID,
        PlayerAuthInput::ID,
        ClientMovementPredictionSync::ID,
        NetworkStackLatency::ID,
        PacketViolationWarning::ID,
        ItemStackRequest::ID,
        InventoryTransaction::ID,
        MobEquipment::ID,
        Interact::ID,
        ContainerClose::ID,
        Respawn::ID,
        PlayerActionPacket::ID,
    ]
}

fn server_ids() -> Vec<u32> {
    vec![
        NetworkSettings::ID,
        ServerToClientHandshake::ID,
        PlayStatus::ID,
        Disconnect::ID,
        ResourcePacksInfo::ID,
        ResourcePackStack::ID,
        JigsawStructureData::ID,
        VoxelShapes::ID,
        StartGame::ID,
        ItemRegistry::ID,
        AvailableActorIdentifiers::ID,
        BiomeDefinitionList::ID,
        CreativeContent::ID,
        UpdateAttributes::ID,
        UpdateAbilities::ID,
        SetTime::ID,
        ChunkRadiusUpdated::ID,
        NetworkChunkPublisherUpdate::ID,
        LevelChunk::ID,
        MovePlayer::ID,
        CorrectPlayerMovePrediction::ID,
        NetworkStackLatency::ID,
        SetActorData::ID,
        UpdateBlock::ID,
        LevelEvent::ID,
        AddItemActor::ID,
        RemoveActor::ID,
        TakeItemActor::ID,
        MoveActorAbsolute::ID,
        SetActorMotion::ID,
        InventoryContent::ID,
        InventorySlot::ID,
        MobEquipment::ID,
        ItemStackResponse::ID,
        ContainerOpen::ID,
        ContainerClose::ID,
        Respawn::ID,
        ActorEvent::ID,
        Text::ID,
        CraftingData::ID,
        ContainerSetData::ID,
        BlockEvent::ID,
        BlockActorData::ID,
    ]
}

fn wire_sample() -> impl Strategy<Value = (u32, Vec<u8>)> {
    Union::new(samples())
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn client_packets_from_arbitrary_bytes_never_panic_and_respect_bounds(
        id in prop::sample::select(client_ids()),
        data in blob(160),
    ) {
        if let Ok(p) = ClientPacket::decode_body(id, &data) {
            prop_assert!(client_bounds(&p));
            prop_assert_eq!(p.id(), id);
        }
    }

    #[test]
    fn server_packets_from_arbitrary_bytes_never_panic_and_respect_bounds(
        id in prop::sample::select(server_ids()),
        data in blob(160),
    ) {
        if let Ok(p) = ServerPacket::decode_body(id, &data) {
            prop_assert!(server_bounds(&p));
            prop_assert_eq!(p.id(), id);
        }
    }

    #[test]
    fn full_packets_from_arbitrary_bytes_never_panic(data in blob(160)) {
        let _ = ClientPacket::decode(&data);
        let _ = ServerPacket::decode(&data);
    }

    #[test]
    fn mutated_valid_packets_respect_bounds_and_stay_stable(
        (id, body) in wire_sample(),
        flips in flips(),
        cut in any::<usize>(),
        extra in blob(4),
    ) {
        let mutated = mutate(&body, &flips, cut, &extra);
        if let Ok(p) = ClientPacket::decode_body(id, &mutated) {
            prop_assert!(client_bounds(&p));
            let mut w = Writer::new();
            p.encode_body(&mut w).unwrap();
            let again = ClientPacket::decode_body(id, w.as_slice());
            prop_assert!(again.is_ok());
            let mut w2 = Writer::new();
            again.unwrap().encode_body(&mut w2).unwrap();
            prop_assert_eq!(w2.as_slice(), w.as_slice());
        }
        if let Ok(p) = ServerPacket::decode_body(id, &mutated) {
            prop_assert!(server_bounds(&p));
            let mut w = Writer::new();
            p.encode_body(&mut w).unwrap();
            let again = ServerPacket::decode_body(id, w.as_slice());
            prop_assert!(again.is_ok());
            let mut w2 = Writer::new();
            again.unwrap().encode_body(&mut w2).unwrap();
            prop_assert_eq!(w2.as_slice(), w.as_slice());
        }
    }

    #[test]
    fn valid_packets_decode_through_the_direction_enums(
        (id, body) in wire_sample(),
    ) {
        let client = ClientPacket::decode_body(id, &body);
        let server = ServerPacket::decode_body(id, &body);
        prop_assert!(client.is_ok() || server.is_ok());
        if let Ok(p) = client {
            let mut w = Writer::new();
            p.encode(&mut w).unwrap();
            let (header, decoded) = ClientPacket::decode(w.as_slice()).unwrap();
            prop_assert_eq!(header.id, id);
            prop_assert_eq!(decoded, p);
        }
        if let Ok(p) = server {
            let mut w = Writer::new();
            p.encode(&mut w).unwrap();
            let (header, decoded) = ServerPacket::decode(w.as_slice()).unwrap();
            prop_assert_eq!(header.id, id);
            prop_assert_eq!(decoded, p);
        }
    }
}

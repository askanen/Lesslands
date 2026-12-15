#![forbid(unsafe_code)]

use std::fmt::Debug;

use lesslands_proto::io::Writer;
use lesslands_proto::packet::{Header, Packet, decode_body};
use lesslands_proto::packets::actor::{
    AddItemActor, EntityMetadata, EntityProperties, MetadataValue, MoveActorAbsolute, RemoveActor,
    SetActorData, SetActorMotion, TakeItemActor, actor_flag, metadata_key,
};
use lesslands_proto::packets::block::{LevelEvent, UpdateBlock, level_event, update_flags};
use lesslands_proto::packets::chunk::{LevelChunk, NetworkChunkPublisherUpdate};
use lesslands_proto::packets::common::{BlockPos, ChunkPos, Uuid, Vec2, Vec3};
use lesslands_proto::packets::diagnostics::{
    NetworkStackLatency, PacketViolationWarning, ViolationSeverity, ViolationType,
};
use lesslands_proto::packets::inventory::{
    ContainerClose, ContainerOpen, FullContainerName, Interact, InventoryContent, InventorySlot,
    InventoryTransaction, MobEquipment, ReleaseItem, TransactionData, UseItemOnEntity,
};
use lesslands_proto::packets::item::{ItemInstance, ItemStack};
use lesslands_proto::packets::login::{
    ClientToServerHandshake, Disconnect, DisconnectMessage, DisconnectReason, Login, PlayStatus,
    PlayStatusKind, ServerToClientHandshake,
};
use lesslands_proto::packets::movement::{
    AbilityLayer, AbilityLayerType, ActorFlags, Attribute, AttributeModifier,
    ClientMovementPredictionSync, CommandPermissions, CorrectPlayerMovePrediction, ModifierOperand,
    ModifierOperation, MoveMode, MovePlayer, PredictionType, TeleportData, UpdateAbilities,
    UpdateAttributes,
};
use lesslands_proto::packets::network_settings::{
    CompressionAlgorithm, NetworkSettings, RequestNetworkSettings, SctpRecoveryProfile,
};
use lesslands_proto::packets::player_auth_input::{
    InputFlag, InputFlags, InputMode, InteractionModel, InventoryAction, InventorySourceType,
    LegacySetItemSlot, PlayMode, PlayerAction, PlayerAuthInput, PlayerBlockAction, PredictedResult,
    TriggerType, UseItemAction, UseItemTransaction,
};
use lesslands_proto::packets::registries::{
    AvailableActorIdentifiers, BiomeDefinition, BiomeDefinitionList, CreativeCategory,
    CreativeContent, CreativeGroup, CreativeItem, ItemEntry, ItemRegistry, ItemVersion,
    JigsawStructureData, VoxelShape, VoxelShapeName, VoxelShapes,
};
use lesslands_proto::packets::resource_packs::{
    ClientCacheStatus, Experiment, PackResponse, ResourcePackClientResponse, ResourcePackStack,
    ResourcePacksInfo, ResourcePacksReadyForValidation, StackResourcePack, TexturePackInfo,
};
use lesslands_proto::packets::sound::{LevelSoundEvent, sound_event};
use lesslands_proto::packets::spawn::{
    ChunkRadiusUpdated, LoadingScreenType, RequestChunkRadius, ServerboundLoadingScreen,
    SetLocalPlayerAsInitialised, SetTime,
};
use lesslands_proto::packets::stack_request::{
    ContainerInfo, DescriptorCount, ItemDescriptor, ItemStackRequest, ItemStackResponse, SlotInfo,
    SlotRef, StackAction, StackRequest, StackResponse,
};
use lesslands_proto::packets::start_game::{
    BlockEntry, BroadcastMode, ChatRestrictionLevel, Difficulty, Dimension, EditorWorldType,
    EducationEditionOffer, EducationSharedResourceUri, GameMode, GameRule, GameRuleValue,
    GatheringJoinInfo, Generator, PlayerMovementSettings, PlayerPermissions, ServerJoinInformation,
    SpawnBiomeType, StartGame, StoreEntryPointInfo,
};
use lesslands_proto::packets::{ClientPacket, ServerPacket};
use serde_json::Value;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/differential/packets/"
);

fn load(name: &str) -> Value {
    let path = format!("{DIR}{name}.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[track_caller]
fn hex(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
        .collect()
}

#[derive(Clone, Copy)]
struct F<'a>(&'a Value);

impl<'a> F<'a> {
    #[track_caller]
    fn get(self, k: &str) -> F<'a> {
        F(self.0.get(k).unwrap_or_else(|| panic!("missing field {k}")))
    }
    #[track_caller]
    fn at(self, i: usize) -> F<'a> {
        F(self.0.get(i).unwrap_or_else(|| panic!("missing index {i}")))
    }
    fn is_null(self) -> bool {
        self.0.is_null()
    }
    #[track_caller]
    fn u(self) -> u64 {
        self.0
            .as_u64()
            .unwrap_or_else(|| panic!("not u64: {}", self.0))
    }
    #[track_caller]
    fn i(self) -> i64 {
        self.0
            .as_i64()
            .unwrap_or_else(|| panic!("not i64: {}", self.0))
    }
    #[track_caller]
    fn b(self) -> bool {
        self.0
            .as_bool()
            .unwrap_or_else(|| panic!("not bool: {}", self.0))
    }
    #[track_caller]
    fn s(self) -> String {
        self.0
            .as_str()
            .unwrap_or_else(|| panic!("not a string: {}", self.0))
            .to_owned()
    }
    #[track_caller]
    fn hex(self) -> Vec<u8> {
        hex(self.0.as_str().expect("hex string"))
    }
    #[track_caller]
    fn f(self) -> f32 {
        f32::from_bits(self.u() as u32)
    }
    #[track_caller]
    fn list(self) -> Vec<F<'a>> {
        self.0
            .as_array()
            .unwrap_or_else(|| panic!("not an array: {}", self.0))
            .iter()
            .map(F)
            .collect()
    }
    fn opt(self) -> Option<F<'a>> {
        (!self.0.is_null()).then_some(self)
    }
    fn u8(self) -> u8 {
        self.u() as u8
    }
    fn u16(self) -> u16 {
        self.u() as u16
    }
    fn u32(self) -> u32 {
        self.u() as u32
    }
    fn i8(self) -> i8 {
        self.i() as i8
    }
    fn i16(self) -> i16 {
        self.i() as i16
    }
    fn i32(self) -> i32 {
        self.i() as i32
    }
    fn vec3(self) -> Vec3 {
        Vec3 {
            x: self.at(0).f(),
            y: self.at(1).f(),
            z: self.at(2).f(),
        }
    }
    fn vec2(self) -> Vec2 {
        Vec2 {
            x: self.at(0).f(),
            y: self.at(1).f(),
        }
    }
    fn block_pos(self) -> BlockPos {
        BlockPos {
            x: self.at(0).i32(),
            y: self.at(1).i32(),
            z: self.at(2).i32(),
        }
    }
    fn uuid(self) -> Uuid {
        let bytes: [u8; 16] = self.hex().try_into().expect("16-byte uuid");
        Uuid(u128::from_be_bytes(bytes))
    }
    fn strings(self) -> Vec<String> {
        self.list().into_iter().map(F::s).collect()
    }
}

fn encode<P: Packet>(p: &P) -> Vec<u8> {
    let mut w = Writer::new();
    p.encode(&mut w).expect("encode");
    w.into_inner()
}

#[derive(Default)]
struct Report {
    cases: usize,
    rejected_as_expected: usize,
    order_only: usize,
}

#[track_caller]
fn run<P: Packet + Debug>(name: &str, build: impl Fn(F<'_>) -> P) -> Report {
    run_with(name, build, |_| true)
}

#[track_caller]
fn run_with<P: Packet + Debug>(
    name: &str,
    build: impl Fn(F<'_>) -> P,
    canonical_order: impl Fn(F<'_>) -> bool,
) -> Report {
    let file = load(name);
    assert_eq!(F(&file).get("packet").s(), name);
    assert_eq!(F(&file).get("id").u32(), P::ID, "{name} id");
    let direction = F(&file).get("direction").s();
    let mut report = Report::default();
    for (n, case) in F(&file).get("cases").list().into_iter().enumerate() {
        report.cases += 1;
        let body = case.get("body").hex();
        let decoded = decode_body::<P>(&body);
        let mut framed = Writer::new();
        Header::new(P::ID).encode(&mut framed);
        framed.bytes(&body);
        let framed = framed.into_inner();
        let via_enum = match direction.as_str() {
            "client" => ClientPacket::decode(&framed).map(|_| ()),
            "server" => ServerPacket::decode(&framed).map(|_| ()),
            _ => ClientPacket::decode(&framed)
                .map(|_| ())
                .and(ServerPacket::decode(&framed).map(|_| ())),
        };
        let expect = case.0.get("expect").and_then(Value::as_str);
        if let Some(reason) = expect {
            assert!(
                decoded.is_err() && via_enum.is_err(),
                "{name} case {n}: expected {reason}, decoded {decoded:?}"
            );
            report.rejected_as_expected += 1;
            continue;
        }
        let decoded = decoded.unwrap_or_else(|e| panic!("{name} case {n}: {e:?}"));
        assert_eq!(via_enum, Ok(()), "{name} case {n} through the enum");
        let expected = build(case.get("fields"));
        assert_eq!(
            format!("{decoded:?}"),
            format!("{expected:?}"),
            "{name} case {n}: decoded values differ"
        );
        if canonical_order(case.get("fields")) {
            assert_eq!(
                hex_string(&encode(&expected)),
                hex_string(&body),
                "{name} case {n}: our encoding of their values"
            );
            assert_eq!(encode(&decoded), body, "{name} case {n}: re-encoding");
        } else {
            report.order_only += 1;
            assert_eq!(
                decode_body::<P>(&encode(&expected)).map(|p| format!("{p:?}")),
                Ok(format!("{expected:?}")),
                "{name} case {n}: reordered encoding must decode to the same values"
            );
        }
    }
    report
}

fn hex_string(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn item_stack(f: F<'_>) -> ItemStack {
    ItemStack {
        network_id: f.get("network_id").i32(),
        count: f.get("count").u16(),
        metadata: f.get("metadata").u32(),
        block_runtime_id: f.get("block_runtime_id").i32(),
        user_data: f.get("user_data").hex(),
    }
}

fn item_instance(f: F<'_>) -> ItemInstance {
    ItemInstance {
        network_id: f.get("network_id").i16(),
        count: f.get("count").u16(),
        metadata: f.get("metadata").u32(),
        stack_network_id: f.get("stack_network_id").opt().map(F::i32),
        block_runtime_id: f.get("block_runtime_id").u32(),
        user_data: f.get("user_data").hex(),
    }
}

fn experiments(f: F<'_>) -> Vec<Experiment> {
    f.list()
        .into_iter()
        .map(|e| Experiment {
            name: e.get("name").s(),
            enabled: e.get("enabled").b(),
        })
        .collect()
}

fn floats(f: F<'_>) -> Vec<f32> {
    f.list().into_iter().map(F::f).collect()
}

#[test]
fn header_matches_gophertunnel() {
    let file = load("header");
    let cases = F(&file).get("cases").list();
    assert!(!cases.is_empty());
    for c in cases {
        let h = Header {
            id: c.get("id").u32(),
            sender_sub_client: c.get("sender_sub_client").u8(),
            target_sub_client: c.get("target_sub_client").u8(),
        };
        let bytes = c.get("bytes").hex();
        let mut w = Writer::new();
        h.encode(&mut w);
        assert_eq!(w.into_inner(), bytes);
        let mut r = lesslands_proto::Reader::new(&bytes);
        assert_eq!(Header::decode(&mut r), Ok(h));
        assert_eq!(r.remaining(), 0);
    }
}

#[test]
fn small_client_packets_match_gophertunnel() {
    run("RequestNetworkSettings", |f| RequestNetworkSettings {
        client_protocol: f.get("client_protocol").i32(),
    });
    run("Login", |f| Login {
        client_protocol: f.get("client_protocol").i32(),
        connection_request: f.get("connection_request").hex(),
    });
    run("ClientToServerHandshake", |_| ClientToServerHandshake);
    run("ClientCacheStatus", |f| ClientCacheStatus {
        enabled: f.get("enabled").b(),
    });
    run("ResourcePackClientResponse", |f| {
        ResourcePackClientResponse {
            response: match f.get("response").s().as_str() {
                "refused" => PackResponse::Refused,
                "send_packs" => PackResponse::SendPacks(f.get("packs").strings()),
                "all_packs_downloaded" => PackResponse::AllPacksDownloaded,
                _ => PackResponse::Completed,
            },
        }
    });
    run("ResourcePacksReadyForValidation", |_| {
        ResourcePacksReadyForValidation
    });
    run("RequestChunkRadius", |f| RequestChunkRadius {
        chunk_radius: f.get("chunk_radius").i32(),
        max_chunk_radius: f.get("max_chunk_radius").u8(),
    });
    run("SetLocalPlayerAsInitialised", |f| {
        SetLocalPlayerAsInitialised {
            entity_runtime_id: f.get("entity_runtime_id").u(),
        }
    });
    run("ServerboundLoadingScreen", |f| ServerboundLoadingScreen {
        screen_type: LoadingScreenType::from_raw(f.get("screen_type").i32()).expect("type"),
        loading_screen_id: f.get("loading_screen_id").opt().map(F::u32),
    });
    run("NetworkStackLatency", |f| NetworkStackLatency {
        timestamp: f.get("timestamp").i(),
        needs_response: f.get("needs_response").b(),
    });
    run("PacketViolationWarning", |f| PacketViolationWarning {
        violation_type: ViolationType::from_raw(f.get("violation_type").i32()).expect("type"),
        severity: ViolationSeverity::from_raw(f.get("severity").i32()).expect("severity"),
        packet_id: f.get("packet_id").i32(),
        context: f.get("context").s(),
    });
}

fn actor_flags(f: F<'_>) -> ActorFlags {
    let mut flags = ActorFlags::default();
    for flag in f.list() {
        assert!(flags.insert(flag.u() as usize), "flag {}", flag.u());
    }
    flags
}

#[test]
fn client_movement_prediction_sync_matches_gophertunnel() {
    let r = run("ClientMovementPredictionSync", |f| {
        let v = floats(f.get("floats"));
        ClientMovementPredictionSync {
            actor_flags: actor_flags(f.get("actor_flags")),
            bounding_box_scale: v[0],
            bounding_box_width: v[1],
            bounding_box_height: v[2],
            movement_speed: v[3],
            underwater_movement_speed: v[4],
            lava_movement_speed: v[5],
            jump_strength: v[6],
            health: v[7],
            hunger: v[8],
            friction_modifier: v[9],
            bounciness: v[10],
            air_drag_modifier: v[11],
            entity_unique_id: f.get("entity_unique_id").i(),
            flying: f.get("flying").b(),
        }
    });
    assert_eq!(r.cases, 30);
}

#[test]
fn actor_flag_count_matches_gophertunnel() {
    let file = load("ClientMovementPredictionSync");
    let count = F(&file)
        .get("cases")
        .at(0)
        .get("fields")
        .get("flag_count")
        .u() as usize;
    assert_eq!(count, lesslands_proto::packets::movement::ACTOR_FLAG_COUNT);
}

fn use_item(f: F<'_>) -> UseItemTransaction {
    UseItemTransaction {
        legacy_request_id: f.get("legacy_request_id").i32(),
        legacy_set_item_slots: f.get("legacy_set_item_slots").opt().map(|l| {
            l.list()
                .into_iter()
                .map(|s| LegacySetItemSlot {
                    container_id: s.get("container_id").u8(),
                    slots: s.get("slots").hex(),
                })
                .collect()
        }),
        actions: f
            .get("actions")
            .list()
            .into_iter()
            .map(|a| InventoryAction {
                source_type: InventorySourceType::from_raw(a.get("source_type").u32())
                    .expect("source type"),
                window_id: a.get("window_id").opt().map(F::i8),
                source_flags: a.get("source_flags").opt().map(F::u32),
                slot: a.get("slot").u32(),
                old_item: item_instance(a.get("old_item")),
                new_item: item_instance(a.get("new_item")),
            })
            .collect(),
        action_type: UseItemAction::from_raw(f.get("action_type").i32()).expect("action"),
        trigger_type: TriggerType::from_raw(f.get("trigger_type").u8()).expect("trigger"),
        block_position: f.get("block_position").block_pos(),
        block_face: f.get("block_face").u8(),
        hotbar_slot: f.get("hotbar_slot").i32(),
        hand: f.get("hand").u8(),
        held_item: item_instance(f.get("held_item")),
        position: f.get("position").vec3(),
        clicked_position: f.get("clicked_position").vec3(),
        block_runtime_id: f.get("block_runtime_id").u32(),
        client_prediction: PredictedResult::from_raw(f.get("client_prediction").u8())
            .expect("prediction"),
        client_cooldown_state: f.get("client_cooldown_state").u8(),
    }
}

#[test]
fn player_auth_input_matches_gophertunnel() {
    let r = run_with(
        "PlayerAuthInput",
        |f| {
            let mut flags = InputFlags::default();
            for id in f.get("input_flags").list() {
                flags.insert(InputFlag::from_raw(id.i32()).expect("input flag"));
            }
            PlayerAuthInput {
                pitch: f.get("pitch").f(),
                yaw: f.get("yaw").f(),
                position: f.get("position").vec3(),
                move_vector: f.get("move_vector").vec2(),
                head_yaw: f.get("head_yaw").f(),
                input_flags: flags,
                input_mode: InputMode::from_raw(f.get("input_mode").u32()).expect("mode"),
                play_mode: PlayMode::from_raw(f.get("play_mode").u32()).expect("play mode"),
                interaction_model: InteractionModel::from_raw(f.get("interaction_model").i32())
                    .expect("model"),
                interact_pitch: f.get("interact_pitch").f(),
                interact_yaw: f.get("interact_yaw").f(),
                tick: f.get("tick").u(),
                delta: f.get("delta").vec3(),
                item_interaction: f
                    .get("item_interaction")
                    .opt()
                    .map(|t| Box::new(use_item(t))),
                item_stack_request: f
                    .get("item_stack_request")
                    .opt()
                    .map(|q| Box::new(stack_request(q))),
                block_actions: f.get("block_actions").opt().map(|l| {
                    l.list()
                        .into_iter()
                        .map(|a| PlayerBlockAction {
                            action: PlayerAction::from_raw(a.get("action").i32()).expect("action"),
                            position: a.get("position").block_pos(),
                            face: a.get("face").i32(),
                        })
                        .collect()
                }),
                vehicle_rotation: f.get("vehicle_rotation").opt().map(F::vec2),
                client_predicted_vehicle: f.get("client_predicted_vehicle").opt().map(F::i),
                analogue_move_vector: f.get("analogue_move_vector").vec2(),
                camera_orientation: f.get("camera_orientation").vec3(),
                raw_move_vector: f.get("raw_move_vector").vec2(),
            }
        },
        |f| f.get("flags_sorted").b(),
    );
    assert_eq!(r.rejected_as_expected, 0);
    assert!(r.order_only > 0);
}

#[test]
fn small_server_packets_match_gophertunnel() {
    run("NetworkSettings", |f| NetworkSettings {
        compression_threshold: f.get("compression_threshold").u16(),
        compression_algorithm: CompressionAlgorithm::from_raw(f.get("compression_algorithm").u16())
            .expect("algorithm"),
        client_throttle: f.get("client_throttle").b(),
        client_throttle_threshold: f.get("client_throttle_threshold").u8(),
        client_throttle_scalar: f.get("client_throttle_scalar").f(),
        sctp_recovery_profile: SctpRecoveryProfile::from_raw(f.get("sctp_recovery_profile").u8())
            .expect("profile"),
    });
    run("ServerToClientHandshake", |f| ServerToClientHandshake {
        jwt: f.get("jwt").hex(),
    });
    run("PlayStatus", |f| PlayStatus {
        status: PlayStatusKind::from_raw(f.get("status").i32()).expect("status"),
    });
    run("Disconnect", |f| Disconnect {
        reason: DisconnectReason::from_raw(f.get("reason").i32()).expect("reason"),
        message: f.get("message").opt().map(|m| DisconnectMessage {
            message: m.get("message").s(),
            filtered_message: m.get("filtered_message").s(),
        }),
    });
    run("SetTime", |f| SetTime {
        time: f.get("time").i32(),
    });
    run("ChunkRadiusUpdated", |f| ChunkRadiusUpdated {
        chunk_radius: f.get("chunk_radius").i32(),
    });
    run("NetworkChunkPublisherUpdate", |f| {
        NetworkChunkPublisherUpdate {
            position: f.get("position").block_pos(),
            radius: f.get("radius").u32(),
            saved_chunks: f
                .get("saved_chunks")
                .list()
                .into_iter()
                .map(|c| ChunkPos {
                    x: c.at(0).i32(),
                    z: c.at(1).i32(),
                })
                .collect(),
        }
    });
    run("LevelChunk", |f| LevelChunk {
        position: ChunkPos {
            x: f.get("position").at(0).i32(),
            z: f.get("position").at(1).i32(),
        },
        dimension: f.get("dimension").i32(),
        sub_chunk_count: f.get("sub_chunk_count").u32(),
        sub_chunk_limit: f.get("sub_chunk_limit").opt().map(F::i32),
        cache_enabled: f.get("cache_enabled").b(),
        blob_hashes: f.get("blob_hashes").list().into_iter().map(F::u).collect(),
        raw_payload: f.get("raw_payload").hex(),
        client_biome_update: f.get("client_biome_update").b(),
    });
    run("AvailableActorIdentifiers", |f| AvailableActorIdentifiers {
        serialised_identifiers: f.get("serialised_identifiers").hex(),
    });
    run("JigsawStructureData", |f| JigsawStructureData {
        structure_data: f.get("structure_data").hex(),
    });
}

#[test]
fn resource_pack_packets_match_gophertunnel() {
    run("ResourcePacksInfo", |f| ResourcePacksInfo {
        texture_pack_required: f.get("texture_pack_required").b(),
        has_addons: f.get("has_addons").b(),
        has_scripts: f.get("has_scripts").b(),
        force_disable_vibrant_visuals: f.get("force_disable_vibrant_visuals").b(),
        world_template_uuid: f.get("world_template_uuid").uuid(),
        world_template_version: f.get("world_template_version").s(),
        texture_packs: f
            .get("texture_packs")
            .list()
            .into_iter()
            .map(|p| TexturePackInfo {
                uuid: p.get("uuid").uuid(),
                version: p.get("version").s(),
                size: p.get("size").u(),
                content_key: p.get("content_key").s(),
                sub_pack_name: p.get("sub_pack_name").s(),
                content_identity: p.get("content_identity").s(),
                has_scripts: p.get("has_scripts").b(),
                addon_pack: p.get("addon_pack").b(),
                rtx_enabled: p.get("rtx_enabled").b(),
                download_url: p.get("download_url").s(),
            })
            .collect(),
    });
    run("ResourcePackStack", |f| ResourcePackStack {
        texture_pack_required: f.get("texture_pack_required").b(),
        texture_packs: f
            .get("texture_packs")
            .list()
            .into_iter()
            .map(|p| StackResourcePack {
                uuid: p.get("uuid").s(),
                version: p.get("version").s(),
                sub_pack_name: p.get("sub_pack_name").s(),
            })
            .collect(),
        base_game_version: f.get("base_game_version").s(),
        experiments: experiments(f.get("experiments")),
        experiments_previously_toggled: f.get("experiments_previously_toggled").b(),
        editor_pack_types: f.get("editor_pack_types").u8(),
    });
}

#[test]
fn movement_packets_match_gophertunnel() {
    run("MovePlayer", |f| MovePlayer {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        position: f.get("position").vec3(),
        pitch: f.get("pitch").f(),
        yaw: f.get("yaw").f(),
        head_yaw: f.get("head_yaw").f(),
        mode: MoveMode::from_raw(f.get("mode").u8()).expect("mode"),
        on_ground: f.get("on_ground").b(),
        ridden_entity_runtime_id: f.get("ridden_entity_runtime_id").u(),
        teleport: f.get("teleport").opt().map(|t| TeleportData {
            cause: t.get("cause").i32(),
            source_entity_type: t.get("source_entity_type").i32(),
        }),
        tick: f.get("tick").u(),
    });
    run("CorrectPlayerMovePrediction", |f| {
        CorrectPlayerMovePrediction {
            prediction_type: PredictionType::from_raw(f.get("prediction_type").u8()).expect("type"),
            position: f.get("position").vec3(),
            delta: f.get("delta").vec3(),
            rotation: f.get("rotation").vec2(),
            vehicle_angular_velocity: f.get("vehicle_angular_velocity").opt().map(F::f),
            on_ground: f.get("on_ground").b(),
            tick: f.get("tick").u(),
        }
    });
    run("UpdateAttributes", |f| UpdateAttributes {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        attributes: f
            .get("attributes")
            .list()
            .into_iter()
            .map(|a| {
                let v = floats(a.get("floats"));
                Attribute {
                    min: v[0],
                    max: v[1],
                    value: v[2],
                    default_min: v[3],
                    default_max: v[4],
                    default: v[5],
                    name: a.get("name").s(),
                    modifiers: a
                        .get("modifiers")
                        .list()
                        .into_iter()
                        .map(|m| AttributeModifier {
                            id: m.get("id").s(),
                            name: m.get("name").s(),
                            amount: m.get("amount").f(),
                            operation: ModifierOperation::from_raw(m.get("operation").i32())
                                .expect("operation"),
                            operand: ModifierOperand::from_raw(m.get("operand").i32())
                                .expect("operand"),
                            serializable: m.get("serializable").b(),
                        })
                        .collect(),
                }
            })
            .collect(),
        tick: f.get("tick").u(),
    });
    run("UpdateAbilities", |f| UpdateAbilities {
        entity_unique_id: f.get("entity_unique_id").i(),
        player_permissions: PlayerPermissions::from_raw(f.get("player_permissions").u8())
            .expect("permissions"),
        command_permissions: CommandPermissions::from_raw(f.get("command_permissions").u8())
            .expect("command permissions"),
        layers: f
            .get("layers")
            .list()
            .into_iter()
            .map(|l| {
                let v = floats(l.get("floats"));
                AbilityLayer {
                    layer_type: AbilityLayerType::from_raw(l.get("layer_type").u16())
                        .expect("layer"),
                    abilities: l.get("abilities").u32(),
                    values: l.get("values").u32(),
                    fly_speed: v[0],
                    vertical_fly_speed: v[1],
                    walk_speed: v[2],
                }
            })
            .collect(),
    });
}

#[test]
fn registry_packets_match_gophertunnel() {
    run("ItemRegistry", |f| ItemRegistry {
        items: f
            .get("items")
            .list()
            .into_iter()
            .map(|i| ItemEntry {
                name: i.get("name").s(),
                runtime_id: i.get("runtime_id").i16(),
                component_based: i.get("component_based").b(),
                version: ItemVersion::from_raw(i.get("version").i32()).expect("version"),
                data: i.get("data").hex(),
            })
            .collect(),
    });
    run("CreativeContent", |f| CreativeContent {
        groups: f
            .get("groups")
            .list()
            .into_iter()
            .map(|g| CreativeGroup {
                category: CreativeCategory::from_raw(g.get("category").u8()).expect("category"),
                name: g.get("name").s(),
                icon: item_stack(g.get("icon")),
            })
            .collect(),
        items: f
            .get("items")
            .list()
            .into_iter()
            .map(|i| CreativeItem {
                creative_network_id: i.get("creative_network_id").u32(),
                item: item_stack(i.get("item")),
                group_index: i.get("group_index").u32(),
            })
            .collect(),
    });
    let r = run("BiomeDefinitionList", |f| BiomeDefinitionList {
        definitions: f
            .get("definitions")
            .list()
            .into_iter()
            .map(|d| {
                let v = floats(d.get("floats"));
                BiomeDefinition {
                    name_index: d.get("name_index").i16(),
                    biome_id: d.get("biome_id").i16(),
                    temperature: v[0],
                    downfall: v[1],
                    foliage_snow: v[2],
                    depth: v[3],
                    scale: v[4],
                    map_water_colour: d.get("map_water_colour").i32(),
                    rain: d.get("rain").b(),
                    tags: d
                        .get("tags")
                        .opt()
                        .map(|t| t.list().into_iter().map(F::u16).collect()),
                }
            })
            .collect(),
        strings: f.get("strings").strings(),
    });
    assert_eq!(r.rejected_as_expected, 1);
    run("VoxelShapes", |f| VoxelShapes {
        shapes: f
            .get("shapes")
            .list()
            .into_iter()
            .map(|s| VoxelShape {
                x_size: s.get("x_size").u8(),
                y_size: s.get("y_size").u8(),
                z_size: s.get("z_size").u8(),
                storage: s.get("storage").hex(),
                x_coordinates: floats(s.get("x")),
                y_coordinates: floats(s.get("y")),
                z_coordinates: floats(s.get("z")),
            })
            .collect(),
        names: f
            .get("names")
            .list()
            .into_iter()
            .map(|n| VoxelShapeName {
                name: n.get("name").s(),
                id: n.get("id").u16(),
            })
            .collect(),
        custom_shape_count: f.get("custom_shape_count").u16(),
    });
}

fn join_information(f: F<'_>) -> ServerJoinInformation {
    ServerJoinInformation {
        gathering: f.get("gathering").opt().map(|g| GatheringJoinInfo {
            experience_id: g.get("experience_id").uuid(),
            experience_name: g.get("experience_name").s(),
            experience_world_id: g.get("experience_world_id").opt().map(F::uuid),
            experience_world_name: g.get("experience_world_name").opt().map(F::s),
            creator_id: g.get("creator_id").s(),
            target_id: g.get("target_id").opt().map(F::uuid),
            scenario_id: g.get("scenario_id").opt().map(F::s),
            server_id: g.get("server_id").opt().map(F::s),
        }),
        store_entry_point: f
            .get("store_entry_point")
            .opt()
            .map(|s| StoreEntryPointInfo {
                store_id: s.get("store_id").s(),
                store_name: s.get("store_name").s(),
            }),
        presence: f
            .get("presence")
            .opt()
            .map(|p| p.get("rich_presence_id").opt().map(F::s)),
        managed_chat_enabled: f.get("managed_chat_enabled").opt().map(F::b),
    }
}

fn start_game(f: F<'_>) -> StartGame {
    let b: Vec<bool> = f.get("bools").list().into_iter().map(F::b).collect();
    StartGame {
        entity_unique_id: f.get("entity_unique_id").i(),
        entity_runtime_id: f.get("entity_runtime_id").u(),
        player_game_mode: GameMode::from_raw(f.get("player_game_mode").i32()).expect("mode"),
        player_position: f.get("player_position").vec3(),
        pitch: f.get("pitch").f(),
        yaw: f.get("yaw").f(),
        world_seed: f.get("world_seed").i(),
        spawn_biome_type: SpawnBiomeType::from_raw(f.get("spawn_biome_type").i16())
            .expect("biome type"),
        user_defined_biome_name: f.get("user_defined_biome_name").s(),
        dimension: Dimension::from_raw(f.get("dimension").i32()).expect("dimension"),
        generator: Generator::from_raw(f.get("generator").i32()).expect("generator"),
        world_game_mode: GameMode::from_raw(f.get("world_game_mode").i32()).expect("mode"),
        hardcore: b[0],
        difficulty: Difficulty::from_raw(f.get("difficulty").i32()).expect("difficulty"),
        world_spawn: f.get("world_spawn").block_pos(),
        achievements_disabled: b[1],
        editor_world_type: EditorWorldType::from_raw(f.get("editor_world_type").i32())
            .expect("editor"),
        created_in_editor: b[2],
        exported_from_editor: b[3],
        editor_level_migration_version: f.get("editor_level_migration_version").i8(),
        day_cycle_lock_time: f.get("day_cycle_lock_time").i32(),
        education_edition_offer: EducationEditionOffer::from_raw(
            f.get("education_edition_offer").u32(),
        )
        .expect("offer"),
        education_features_enabled: b[4],
        education_product_id: f.get("education_product_id").s(),
        rain_level: f.get("rain_level").f(),
        lightning_level: f.get("lightning_level").f(),
        confirmed_platform_locked_content: b[5],
        multiplayer_game: b[6],
        lan_broadcast_enabled: b[7],
        xbl_broadcast_mode: BroadcastMode::from_raw(f.get("xbl_broadcast_mode").i32())
            .expect("broadcast"),
        platform_broadcast_mode: BroadcastMode::from_raw(f.get("platform_broadcast_mode").i32())
            .expect("broadcast"),
        commands_enabled: b[8],
        texture_pack_required: b[9],
        game_rules: f
            .get("game_rules")
            .list()
            .into_iter()
            .map(|r| GameRule {
                name: r.get("name").s(),
                editable: r.get("editable").b(),
                value: match r.get("value").opt() {
                    None => GameRuleValue::Unset,
                    Some(v) if v.0.get("bool").is_some() => GameRuleValue::Bool(v.get("bool").b()),
                    Some(v) if v.0.get("int").is_some() => GameRuleValue::Int(v.get("int").u32()),
                    Some(v) => GameRuleValue::Float(v.get("float").f()),
                },
            })
            .collect(),
        experiments: experiments(f.get("experiments")),
        experiments_previously_toggled: b[10],
        bonus_chest_enabled: b[11],
        start_with_map_enabled: b[12],
        player_permissions: PlayerPermissions::from_raw(f.get("player_permissions").u8())
            .expect("permissions"),
        server_chunk_tick_radius: f.get("server_chunk_tick_radius").i32(),
        has_locked_behaviour_pack: b[13],
        has_locked_texture_pack: b[14],
        from_locked_world_template: b[15],
        msa_gamer_tags_only: b[16],
        from_world_template: b[17],
        world_template_settings_locked: b[18],
        only_spawn_v1_villagers: b[19],
        persona_disabled: b[20],
        custom_skins_disabled: b[21],
        emote_chat_muted: b[22],
        base_game_version: f.get("base_game_version").s(),
        limited_world_width: f.get("limited_world_width").i32(),
        limited_world_depth: f.get("limited_world_depth").i32(),
        new_nether: b[23],
        education_shared_resource_uri: EducationSharedResourceUri {
            button_name: f
                .get("education_shared_resource_uri")
                .get("button_name")
                .s(),
            link_uri: f.get("education_shared_resource_uri").get("link_uri").s(),
        },
        force_experimental_gameplay: f.get("force_experimental_gameplay").opt().map(F::b),
        chat_restriction_level: ChatRestrictionLevel::from_raw(
            f.get("chat_restriction_level").u8(),
        )
        .expect("chat"),
        disable_player_interactions: b[24],
        server_editor_connection_policy: f.get("server_editor_connection_policy").i32(),
        allow_anonymous_block_drops_in_editor_worlds: b[25],
        level_id: f.get("level_id").s(),
        world_name: f.get("world_name").s(),
        template_content_identity: f.get("template_content_identity").s(),
        trial: b[26],
        movement_settings: PlayerMovementSettings {
            rewind_history_size: f.get("rewind_history_size").i32(),
            server_authoritative_block_breaking: f.get("server_authoritative_block_breaking").b(),
        },
        time: f.get("time").i(),
        enchantment_seed: f.get("enchantment_seed").i32(),
        blocks: f
            .get("blocks")
            .list()
            .into_iter()
            .map(|e| BlockEntry {
                name: e.get("name").s(),
                properties: e.get("properties").hex(),
            })
            .collect(),
        multiplayer_correlation_id: f.get("multiplayer_correlation_id").s(),
        server_authoritative_inventory: b[27],
        game_version: f.get("game_version").s(),
        property_data: f.get("property_data").hex(),
        server_block_state_checksum: f.get("server_block_state_checksum").u(),
        world_template_id: f.get("world_template_id").uuid(),
        client_side_generation: b[28],
        block_network_ids_are_hashes: f.get("block_network_ids_are_hashes").b(),
        server_authoritative_sound: b[29],
        server_join_information: f.get("server_join_information").opt().map(join_information),
        server_id: f.get("server_id").s(),
        scenario_id: f.get("scenario_id").s(),
        world_id: f.get("world_id").s(),
        owner_id: f.get("owner_id").s(),
    }
}

#[test]
fn start_game_matches_gophertunnel() {
    let r = run("StartGame", start_game);
    assert_eq!(r.cases, 4);
    let file = load("StartGame");
    assert!(
        F(&file)
            .get("cases")
            .list()
            .iter()
            .any(|c| !c.get("fields").get("server_join_information").is_null())
    );
}

fn metadata_value(e: F<'_>) -> MetadataValue {
    let v = e.get("value");
    match e.get("type").s().as_str() {
        "byte" => MetadataValue::Byte(v.u8()),
        "short" => MetadataValue::Short(v.i16()),
        "int" => MetadataValue::Int(v.i32()),
        "float" => MetadataValue::Float(v.f()),
        "string" => MetadataValue::String(v.s()),
        "compound" => MetadataValue::Compound(v.hex()),
        "block_pos" => MetadataValue::BlockPos(v.block_pos()),
        "long" => MetadataValue::Long(v.i()),
        "vec3" => MetadataValue::Vec3(v.vec3()),
        other => panic!("metadata type {other}"),
    }
}

#[test]
fn actor_and_block_packets_match_gophertunnel() {
    let report = run("SetActorData", |f| {
        let mut metadata = EntityMetadata::new();
        for e in f.get("metadata").list() {
            metadata.set(e.get("key").u32(), metadata_value(e));
        }
        SetActorData {
            entity_runtime_id: f.get("entity_runtime_id").u(),
            metadata,
            properties: EntityProperties {
                ints: f
                    .get("ints")
                    .list()
                    .into_iter()
                    .map(|p| (p.get("index").u32(), p.get("value").i32()))
                    .collect(),
                floats: f
                    .get("floats")
                    .list()
                    .into_iter()
                    .map(|p| (p.get("index").u32(), p.get("value").f()))
                    .collect(),
            },
            tick: f.get("tick").u(),
        }
    });
    assert_eq!(report.cases, 30);
    run("UpdateBlock", |f| UpdateBlock {
        position: f.get("position").block_pos(),
        block_runtime_id: f.get("block_runtime_id").u32(),
        flags: f.get("flags").u32(),
        layer: f.get("layer").u32(),
    });
    run("LevelEvent", |f| LevelEvent {
        event: f.get("event").i32(),
        position: f.get("position").vec3(),
        data: f.get("data").i32(),
    });
}

#[test]
fn actor_and_block_constants_match_gophertunnel() {
    let file = load("SetActorData");
    let fresh = F(&file).get("cases").at(0).get("fields").get("metadata");
    let keys: Vec<u32> = fresh
        .list()
        .into_iter()
        .map(|e| e.get("key").u32())
        .collect();
    assert_eq!(
        keys,
        [
            metadata_key::FLAGS,
            metadata_key::COLOR_INDEX,
            metadata_key::NAME,
            metadata_key::AIR_SUPPLY,
            metadata_key::EFFECT_COLOR,
            metadata_key::EFFECT_AMBIENCE,
            metadata_key::PLAYER_FLAGS,
            metadata_key::SCALE,
            metadata_key::AIR_SUPPLY_MAX,
            metadata_key::WIDTH,
            metadata_key::HEIGHT,
            metadata_key::ALWAYS_SHOW_NAME_TAG,
            metadata_key::FLAGS_TWO,
            metadata_key::PLAYER_HAS_DIED,
            metadata_key::VISIBLE_MOB_EFFECTS,
        ]
    );
    let flags = fresh.at(0).get("value").i();
    let expected = [
        actor_flag::SHOW_NAME,
        actor_flag::ALWAYS_SHOW_NAME,
        actor_flag::CLIMB,
        actor_flag::BREATHING,
        actor_flag::HAS_COLLISION,
        actor_flag::HAS_GRAVITY,
    ]
    .iter()
    .fold(0i64, |acc, bit| acc | 1 << bit);
    assert_eq!(flags, expected);
    let events = load("LevelEvent");
    let first: Vec<i32> = (0..4)
        .map(|i| {
            F(&events)
                .get("cases")
                .at(i)
                .get("fields")
                .get("event")
                .i32()
        })
        .collect();
    assert_eq!(
        first,
        [
            level_event::START_BLOCK_CRACKING,
            level_event::STOP_BLOCK_CRACKING,
            level_event::UPDATE_BLOCK_CRACKING,
            level_event::PARTICLES_DESTROY_BLOCK,
        ]
    );
    let blocks = load("UpdateBlock");
    assert_eq!(
        F(&blocks)
            .get("cases")
            .at(0)
            .get("fields")
            .get("flags")
            .u32(),
        update_flags::NETWORK
    );
}

fn container_name(f: F<'_>) -> FullContainerName {
    FullContainerName {
        container_id: f.get("container_id").u8(),
        dynamic_id: f.get("dynamic_id").opt().map(F::u32),
    }
}

fn slot_ref(f: F<'_>) -> SlotRef {
    SlotRef {
        container: container_name(f.get("container")),
        slot: f.get("slot").u8(),
        stack_network_id: f.get("stack_network_id").i32(),
    }
}

fn stack_action(f: F<'_>) -> StackAction {
    let count = || f.get("count").u8();
    match f.get("variant").u() {
        0 => StackAction::Take {
            count: count(),
            source: slot_ref(f.get("source")),
            destination: slot_ref(f.get("destination")),
        },
        1 => StackAction::Place {
            count: count(),
            source: slot_ref(f.get("source")),
            destination: slot_ref(f.get("destination")),
        },
        2 => StackAction::Swap {
            source: slot_ref(f.get("source")),
            destination: slot_ref(f.get("destination")),
        },
        3 => StackAction::Drop {
            count: count(),
            source: slot_ref(f.get("source")),
            randomly: f.get("randomly").b(),
        },
        4 => StackAction::Destroy {
            count: count(),
            source: slot_ref(f.get("source")),
        },
        5 => StackAction::Consume {
            count: count(),
            source: slot_ref(f.get("source")),
        },
        6 => StackAction::Create {
            results_slot: f.get("results_slot").u8(),
        },
        7 => StackAction::LabTableCombine,
        8 => StackAction::BeaconPayment {
            primary: f.get("primary").i32(),
            secondary: f.get("secondary").i32(),
        },
        9 => StackAction::MineBlock {
            hotbar_slot: f.get("hotbar_slot").i32(),
            predicted_durability: f.get("predicted_durability").i32(),
            stack_network_id: f.get("stack_network_id").i32(),
        },
        10 => StackAction::CraftRecipe {
            recipe_network_id: f.get("recipe_network_id").u32(),
            crafts: f.get("crafts").u8(),
        },
        11 => StackAction::AutoCraftRecipe {
            recipe_network_id: f.get("recipe_network_id").u32(),
            crafts: f.get("crafts").u8(),
            ingredients: f
                .get("ingredients")
                .list()
                .into_iter()
                .map(|e| DescriptorCount {
                    descriptor: match e.get("kind").s().as_str() {
                        "invalid" => ItemDescriptor::Invalid,
                        "default" => ItemDescriptor::Default {
                            name: e.get("name").s(),
                            metadata: e.get("metadata").i32(),
                        },
                        "molang" => ItemDescriptor::MoLang {
                            expression: e.get("expression").s(),
                            version: e.get("version").i16(),
                        },
                        _ => ItemDescriptor::ItemTag {
                            tag: e.get("tag").s(),
                        },
                    },
                    count: e.get("count").u16(),
                })
                .collect(),
        },
        12 => StackAction::CraftCreative {
            creative_item_network_id: f.get("creative_item_network_id").u32(),
            crafts: f.get("crafts").u8(),
        },
        13 => StackAction::CraftRecipeOptional {
            recipe_network_id: f.get("recipe_network_id").u32(),
            filter_string_index: f.get("filter_string_index").i32(),
        },
        14 => StackAction::CraftGrindstone {
            recipe_network_id: f.get("recipe_network_id").u32() as i32,
            crafts: f.get("crafts").u8(),
            cost: f.get("cost").i32(),
        },
        15 => StackAction::CraftLoom {
            pattern: f.get("pattern").s(),
            times: f.get("times").u8(),
        },
        16 => StackAction::CraftDiscPress {
            track: f.get("track").s(),
            crafts: f.get("crafts").u8(),
        },
        17 => StackAction::CraftNonImplemented,
        _ => StackAction::CraftResultsDeprecated {
            results: Vec::new(),
            times: f.get("times").u8(),
        },
    }
}

fn stack_request(f: F<'_>) -> StackRequest {
    StackRequest {
        request_id: f.get("request_id").i32(),
        actions: f
            .get("actions")
            .list()
            .into_iter()
            .map(stack_action)
            .collect(),
        filter_strings: f.get("filter_strings").strings(),
        filter_cause: f.get("filter_cause").i32(),
    }
}

fn entity_metadata(f: F<'_>) -> EntityMetadata {
    let mut metadata = EntityMetadata::new();
    for e in f.list() {
        metadata.set(e.get("key").u32(), metadata_value(e));
    }
    metadata
}

#[test]
fn item_actor_packets_match_gophertunnel() {
    let r = run("AddItemActor", |f| AddItemActor {
        entity_unique_id: f.get("entity_unique_id").i(),
        entity_runtime_id: f.get("entity_runtime_id").u(),
        item: item_instance(f.get("item")),
        position: f.get("position").vec3(),
        velocity: f.get("velocity").vec3(),
        metadata: entity_metadata(f.get("metadata")),
        from_fishing: f.get("from_fishing").b(),
    });
    assert_eq!(r.cases, 20);
    run("RemoveActor", |f| RemoveActor {
        entity_unique_id: f.get("entity_unique_id").i(),
    });
    run("TakeItemActor", |f| TakeItemActor {
        item_runtime_id: f.get("item_runtime_id").u(),
        taker_runtime_id: f.get("taker_runtime_id").u(),
    });
    run("MoveActorAbsolute", |f| {
        let degrees: Vec<u8> = f
            .get("degrees")
            .list()
            .into_iter()
            .map(|d| MoveActorAbsolute::angle(d.f()))
            .collect();
        let angles: Vec<u8> = f.get("angles").list().into_iter().map(F::u8).collect();
        assert_eq!(degrees, angles);
        MoveActorAbsolute {
            entity_runtime_id: f.get("entity_runtime_id").u(),
            flags: f.get("flags").u8(),
            position: f.get("position").vec3(),
            pitch: angles[0],
            yaw: angles[1],
            head_yaw: angles[2],
        }
    });
    run("SetActorMotion", |f| SetActorMotion {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        velocity: f.get("velocity").vec3(),
        tick: f.get("tick").u(),
    });
}

#[test]
fn inventory_packets_match_gophertunnel() {
    run("InventoryContent", |f| InventoryContent {
        window_id: f.get("window_id").u32(),
        content: f
            .get("content")
            .list()
            .into_iter()
            .map(item_instance)
            .collect(),
        container: container_name(f.get("container")),
        storage_item: item_instance(f.get("storage_item")),
    });
    run("InventorySlot", |f| InventorySlot {
        window_id: f.get("window_id").u32(),
        slot: f.get("slot").u32(),
        container: f.get("container").opt().map(container_name),
        storage_item: f.get("storage_item").opt().map(item_instance),
        new_item: item_instance(f.get("new_item")),
    });
    run("MobEquipment", |f| MobEquipment {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        new_item: item_instance(f.get("new_item")),
        inventory_slot: f.get("inventory_slot").u8(),
        hotbar_slot: f.get("hotbar_slot").u8(),
        window_id: f.get("window_id").u8(),
    });
    run("Interact", |f| Interact {
        action: f.get("action").u8(),
        target_runtime_id: f.get("target_runtime_id").u(),
        position: f.get("position").opt().map(F::vec3),
    });
    run("ContainerOpen", |f| ContainerOpen {
        window_id: f.get("window_id").u8(),
        container_type: f.get("container_type").u8(),
        position: f.get("position").block_pos(),
        entity_unique_id: f.get("entity_unique_id").i(),
    });
    run("ContainerClose", |f| ContainerClose {
        window_id: f.get("window_id").u8(),
        container_type: f.get("container_type").u8(),
        server_side: f.get("server_side").b(),
    });
    let r = run("InventoryTransaction", |f| {
        let d = f.get("data");
        let data = match d.get("type").u() {
            0 => TransactionData::Normal,
            1 => TransactionData::Mismatch,
            2 => TransactionData::UseItem(Box::new(use_item(d.get("use_item")))),
            3 => TransactionData::UseItemOnEntity(Box::new(UseItemOnEntity {
                target_runtime_id: d.get("target_runtime_id").u(),
                action_type: d.get("action_type").i32(),
                hotbar_slot: d.get("hotbar_slot").i32(),
                hand: d.get("hand").u8(),
                held_item: item_instance(d.get("held_item")),
                position: d.get("position").vec3(),
                clicked_position: d.get("clicked_position").vec3(),
            })),
            _ => TransactionData::ReleaseItem(Box::new(ReleaseItem {
                action_type: d.get("action_type").i32(),
                hotbar_slot: d.get("hotbar_slot").i32(),
                held_item: item_instance(d.get("held_item")),
                head_position: d.get("head_position").vec3(),
                hand: d.get("hand").u8(),
            })),
        };
        InventoryTransaction {
            legacy_request_id: f.get("legacy_request_id").i32(),
            legacy_set_item_slots: f.get("legacy_set_item_slots").opt().map(|l| {
                l.list()
                    .into_iter()
                    .map(|s| LegacySetItemSlot {
                        container_id: s.get("container_id").u8(),
                        slots: s.get("slots").hex(),
                    })
                    .collect()
            }),
            actions: f
                .get("actions")
                .list()
                .into_iter()
                .map(|a| InventoryAction {
                    source_type: InventorySourceType::from_raw(a.get("source_type").u32())
                        .expect("source type"),
                    window_id: a.get("window_id").opt().map(F::i8),
                    source_flags: a.get("source_flags").opt().map(F::u32),
                    slot: a.get("slot").u32(),
                    old_item: item_instance(a.get("old_item")),
                    new_item: item_instance(a.get("new_item")),
                })
                .collect(),
            data,
        }
    });
    assert_eq!(r.cases, 30);
}

#[test]
fn item_stack_packets_match_gophertunnel() {
    let r = run("ItemStackRequest", |f| ItemStackRequest {
        requests: f
            .get("requests")
            .list()
            .into_iter()
            .map(stack_request)
            .collect(),
    });
    assert_eq!(r.cases, 40);
    run("ItemStackResponse", |f| ItemStackResponse {
        responses: f
            .get("responses")
            .list()
            .into_iter()
            .map(|r| StackResponse {
                status: r.get("status").u8(),
                request_id: r.get("request_id").i32(),
                containers: r.get("containers").opt().map(|c| {
                    c.list()
                        .into_iter()
                        .map(|c| ContainerInfo {
                            container: container_name(c.get("container")),
                            slots: c
                                .get("slots")
                                .list()
                                .into_iter()
                                .map(|s| SlotInfo {
                                    slot: s.get("slot").u8(),
                                    hotbar_slot: s.get("hotbar_slot").u8(),
                                    count: s.get("count").u8(),
                                    stack_network_id: s.get("stack_network_id").opt().map(F::i32),
                                    custom_name: s.get("custom_name").s(),
                                    filtered_custom_name: s
                                        .get("filtered_custom_name")
                                        .opt()
                                        .map(F::s),
                                    durability_correction: s.get("durability_correction").i32(),
                                })
                                .collect(),
                        })
                        .collect()
                }),
            })
            .collect(),
    });
}

#[test]
fn survival_packets_match_gophertunnel() {
    use lesslands_proto::packets::survival::{
        ActorEvent, PlayerActionPacket, RESPAWN_ACTION, Respawn, RespawnState, Text, TextKind,
        actor_event,
    };
    assert_eq!(
        run("Respawn", |f| Respawn {
            position: f.get("position").vec3(),
            state: RespawnState::from_raw(f.get("state").u8()).expect("state"),
            entity_runtime_id: f.get("entity_runtime_id").u(),
        })
        .cases,
        20
    );
    let sounds = run("LevelSoundEvent", |f| LevelSoundEvent {
        sound: f.get("sound").s(),
        position: f.get("position").vec3(),
        extra_data: f.get("extra_data").i32(),
        entity_type: f.get("entity_type").s(),
        baby_mob: f.get("baby_mob").b(),
        disable_relative_volume: f.get("disable_relative_volume").b(),
        entity_unique_id: f.get("entity_unique_id").i(),
        fire_at_position: f.get("fire_at_position").opt().map(F::vec3),
    });
    assert_eq!(sounds.cases, 24);
    let file = load("LevelSoundEvent");
    assert_eq!(
        F(&file).get("cases").at(0).get("fields").get("sound").s(),
        sound_event::PLACE
    );
    run("ActorEvent", |f| ActorEvent {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        event: f.get("event").u8(),
        data: f.get("data").i32(),
        fire_at_position: f.get("fire_at_position").opt().map(F::vec3),
    });
    run("PlayerAction", |f| PlayerActionPacket {
        entity_runtime_id: f.get("entity_runtime_id").u(),
        action: PlayerAction::from_raw(f.get("action").i32()).expect("action"),
        block_position: f.get("block_position").block_pos(),
        result_position: f.get("result_position").block_pos(),
        face: f.get("face").i32(),
    });
    let report = run("Text", |f| Text {
        kind: TextKind::from_raw(f.get("kind").u8()).expect("kind"),
        needs_translation: f.get("needs_translation").b(),
        source_name: f.get("source_name").s(),
        message: f.get("message").s(),
        parameters: f.get("parameters").strings(),
        queue: f.get("queue").b(),
        xuid: f.get("xuid").s(),
        platform_chat_id: f.get("platform_chat_id").s(),
        filtered_message: f.get("filtered_message").opt().map(F::s),
    });
    assert_eq!(report.cases, 36);
    let first = load("PlayerAction");
    let action = F(&first)
        .get("cases")
        .at(0)
        .get("fields")
        .get("action")
        .i32();
    assert_eq!(action, RESPAWN_ACTION);
    let events = load("ActorEvent");
    let cases = F(&events).get("cases");
    assert_eq!(
        cases.at(0).get("fields").get("event").u8(),
        actor_event::HURT
    );
    assert_eq!(
        cases.at(1).get("fields").get("event").u8(),
        actor_event::DEATH
    );
}

fn recipe_input(f: F<'_>) -> lesslands_proto::packets::crafting::RecipeInput {
    use lesslands_proto::packets::crafting::{RecipeDescriptor, RecipeInput};
    let descriptor = match f.get("kind").s().as_str() {
        "invalid" => RecipeDescriptor::Invalid,
        "name" => RecipeDescriptor::Default {
            name: f.get("name").s(),
            metadata: f.get("metadata").i32(),
        },
        "item_tag" => RecipeDescriptor::ItemTag {
            tag: f.get("tag").s(),
        },
        "tags" => RecipeDescriptor::MoLang {
            expression: f.get("expression").s(),
        },
        other => panic!("descriptor kind {other}"),
    };
    RecipeInput {
        descriptor,
        count: f.get("count").i32(),
    }
}

fn unlock(f: F<'_>) -> Option<lesslands_proto::packets::crafting::UnlockRequirement> {
    f.opt()
        .map(|u| lesslands_proto::packets::crafting::UnlockRequirement {
            context: u.get("context").i32(),
            ingredients: u
                .get("ingredients")
                .list()
                .into_iter()
                .map(recipe_input)
                .collect(),
        })
}

fn shapeless(f: F<'_>) -> lesslands_proto::packets::crafting::ShapelessRecipe {
    lesslands_proto::packets::crafting::ShapelessRecipe {
        recipe_id: f.get("recipe_id").s(),
        input: f
            .get("input")
            .list()
            .into_iter()
            .map(recipe_input)
            .collect(),
        output: f.get("output").list().into_iter().map(item_stack).collect(),
        uuid: f.get("uuid").uuid(),
        block: f.get("block").s(),
        priority: f.get("priority").i32(),
        unlock: unlock(f.get("unlock")),
        network_id: f.get("network_id").u32(),
    }
}

#[test]
fn crafting_packets_match_gophertunnel() {
    use lesslands_proto::packets::crafting::{
        ContainerSetData, CraftingData, MultiRecipe, ShapedRecipe, container_type,
        furnace_container, furnace_data,
    };
    let report = run("CraftingData", |f| CraftingData {
        shaped: f
            .get("shaped")
            .list()
            .into_iter()
            .map(|s| ShapedRecipe {
                recipe_id: s.get("recipe_id").s(),
                width: s.get("width").i32(),
                height: s.get("height").i32(),
                input: s
                    .get("input")
                    .list()
                    .into_iter()
                    .map(recipe_input)
                    .collect(),
                output: s.get("output").list().into_iter().map(item_stack).collect(),
                uuid: s.get("uuid").uuid(),
                block: s.get("block").s(),
                priority: s.get("priority").i32(),
                assume_symmetry: s.get("assume_symmetry").b(),
                unlock: unlock(s.get("unlock")),
                network_id: s.get("network_id").u32(),
            })
            .collect(),
        shapeless: f
            .get("shapeless")
            .list()
            .into_iter()
            .map(shapeless)
            .collect(),
        multi: f
            .get("multi")
            .list()
            .into_iter()
            .map(|m| MultiRecipe {
                uuid: m.get("uuid").uuid(),
                network_id: m.get("network_id").u32(),
            })
            .collect(),
        user_data_shapeless: f
            .get("user_data_shapeless")
            .list()
            .into_iter()
            .map(shapeless)
            .collect(),
        clear_recipes: f.get("clear_recipes").b(),
    });
    assert_eq!(report.cases, 24);
    let report = run("ContainerSetData", |f| ContainerSetData {
        window_id: f.get("window_id").u8(),
        key: f.get("key").i32(),
        value: f.get("value").i32(),
    });
    assert_eq!(report.cases, 16);
    assert_eq!(
        (
            container_type::WORKBENCH,
            container_type::FURNACE,
            container_type::BLAST_FURNACE,
            container_type::SMOKER
        ),
        (1, 2, 27, 28)
    );
    assert_eq!(
        (
            furnace_container::FUEL,
            furnace_container::INGREDIENT,
            furnace_container::RESULT
        ),
        (24, 25, 26)
    );
    assert_eq!(
        (
            furnace_data::COOK_TIME,
            furnace_data::LIT_TIME,
            furnace_data::LIT_DURATION
        ),
        (0, 1, 2)
    );
}

#[test]
fn container_packets_match_gophertunnel() {
    use lesslands_proto::packets::block::{BlockActorData, BlockEvent, block_event};
    use lesslands_proto::packets::crafting::container_type;
    use lesslands_proto::packets::inventory::container;
    let report = run("BlockEvent", |f| BlockEvent {
        position: f.get("position").block_pos(),
        event_type: f.get("event_type").i32(),
        event_data: f.get("event_data").i32(),
    });
    assert_eq!(report.cases, 16);
    let report = run("BlockActorData", |f| BlockActorData {
        position: f.get("position").block_pos(),
        nbt: f.get("nbt").hex(),
    });
    assert_eq!(report.cases, 12);
    assert_eq!(block_event::CHANGE_CHEST_STATE, 1);
    assert_eq!(container_type::CONTAINER, 0);
    assert_eq!((container::LEVEL_ENTITY, container::BARREL), (7, 58));
    assert_eq!(
        (
            sound_event::CHEST_OPEN,
            sound_event::CHEST_CLOSED,
            sound_event::BARREL_OPEN,
            sound_event::BARREL_CLOSE
        ),
        (
            "chest.open",
            "chest.closed",
            "block.barrel.open",
            "block.barrel.close"
        )
    );
}

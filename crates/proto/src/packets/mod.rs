pub mod actor;
pub mod block;
pub mod chunk;
pub mod common;
pub mod crafting;
pub mod diagnostics;
pub mod inventory;
pub mod item;
pub mod limits;
pub mod login;
pub mod movement;
mod nbt;
pub mod network_settings;
pub mod player_auth_input;
pub mod registries;
pub mod resource_packs;
pub mod sound;
pub mod spawn;
pub mod stack_request;
pub mod start_game;
pub mod survival;

use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::{Header, Packet, decode_body};

pub use actor::{
    AddItemActor, MoveActorAbsolute, RemoveActor, SetActorData, SetActorMotion, TakeItemActor,
};
pub use block::{BlockActorData, BlockEvent, LevelEvent, UpdateBlock};
pub use chunk::{LevelChunk, NetworkChunkPublisherUpdate};
pub use crafting::{ContainerSetData, CraftingData};
pub use diagnostics::{NetworkStackLatency, PacketViolationWarning};
pub use inventory::{
    ContainerClose, ContainerOpen, Interact, InventoryContent, InventorySlot, InventoryTransaction,
    MobEquipment,
};
pub use login::{ClientToServerHandshake, Disconnect, Login, PlayStatus, ServerToClientHandshake};
pub use movement::{
    ClientMovementPredictionSync, CorrectPlayerMovePrediction, MovePlayer, UpdateAbilities,
    UpdateAttributes,
};
pub use network_settings::{NetworkSettings, RequestNetworkSettings};
pub use player_auth_input::PlayerAuthInput;
pub use registries::{
    AvailableActorIdentifiers, BiomeDefinitionList, CreativeContent, ItemRegistry,
    JigsawStructureData, VoxelShapes,
};
pub use resource_packs::{
    ClientCacheStatus, ResourcePackClientResponse, ResourcePackStack, ResourcePacksInfo,
    ResourcePacksReadyForValidation,
};
pub use sound::LevelSoundEvent;
pub use spawn::{
    ChunkRadiusUpdated, RequestChunkRadius, ServerboundLoadingScreen, SetLocalPlayerAsInitialised,
    SetTime,
};
pub use stack_request::{ItemStackRequest, ItemStackResponse};
pub use start_game::StartGame;
pub use survival::{ActorEvent, PlayerActionPacket, Respawn, Text};

pub const PROTOCOL_VERSION: i32 = 2259;
pub const GAME_VERSION: &str = "1.26.70";

macro_rules! packet_enum {
    ($name:ident { $($variant:ident($ty:ty)),* $(,)? }) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $($variant($ty)),*
        }

        impl $name {
            pub fn id(&self) -> u32 {
                match self {
                    $(Self::$variant(_) => <$variant as Packet>::ID),*
                }
            }

            pub fn decode_body(id: u32, body: &[u8]) -> Result<Self, DecodeError> {
                $(
                    if id == <$variant as Packet>::ID {
                        return decode_body::<$variant>(body).map(|p| Self::$variant(p.into()));
                    }
                )*
                Err(DecodeError::UnknownPacket(id))
            }

            pub fn decode(packet: &[u8]) -> Result<(Header, Self), DecodeError> {
                let mut r = Reader::new(packet);
                let header = Header::decode(&mut r)?;
                let body = r.bytes(r.remaining())?;
                Ok((header, Self::decode_body(header.id, body)?))
            }

            pub fn encode_body(&self, w: &mut Writer) -> Result<(), EncodeError> {
                match self {
                    $(Self::$variant(p) => p.encode(w)),*
                }
            }

            pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
                Header::new(self.id()).encode(w);
                self.encode_body(w)
            }
        }

        $(
            impl From<$variant> for $name {
                fn from(p: $variant) -> Self {
                    Self::$variant(p.into())
                }
            }
        )*
    };
}

packet_enum!(ClientPacket {
    RequestNetworkSettings(RequestNetworkSettings),
    Login(Login),
    ClientToServerHandshake(ClientToServerHandshake),
    ClientCacheStatus(ClientCacheStatus),
    ResourcePackClientResponse(ResourcePackClientResponse),
    ResourcePacksReadyForValidation(ResourcePacksReadyForValidation),
    RequestChunkRadius(RequestChunkRadius),
    SetLocalPlayerAsInitialised(SetLocalPlayerAsInitialised),
    ServerboundLoadingScreen(ServerboundLoadingScreen),
    PlayerAuthInput(PlayerAuthInput),
    ClientMovementPredictionSync(ClientMovementPredictionSync),
    NetworkStackLatency(NetworkStackLatency),
    PacketViolationWarning(PacketViolationWarning),
    ItemStackRequest(ItemStackRequest),
    InventoryTransaction(InventoryTransaction),
    MobEquipment(MobEquipment),
    Interact(Interact),
    ContainerClose(ContainerClose),
    Respawn(Respawn),
    PlayerActionPacket(PlayerActionPacket),
});

packet_enum!(ServerPacket {
    NetworkSettings(NetworkSettings),
    ServerToClientHandshake(ServerToClientHandshake),
    PlayStatus(PlayStatus),
    Disconnect(Disconnect),
    ResourcePacksInfo(ResourcePacksInfo),
    ResourcePackStack(ResourcePackStack),
    JigsawStructureData(JigsawStructureData),
    VoxelShapes(VoxelShapes),
    StartGame(Box<StartGame>),
    ItemRegistry(ItemRegistry),
    AvailableActorIdentifiers(AvailableActorIdentifiers),
    BiomeDefinitionList(BiomeDefinitionList),
    CreativeContent(CreativeContent),
    UpdateAttributes(UpdateAttributes),
    UpdateAbilities(UpdateAbilities),
    SetTime(SetTime),
    ChunkRadiusUpdated(ChunkRadiusUpdated),
    NetworkChunkPublisherUpdate(NetworkChunkPublisherUpdate),
    LevelChunk(LevelChunk),
    MovePlayer(MovePlayer),
    CorrectPlayerMovePrediction(CorrectPlayerMovePrediction),
    NetworkStackLatency(NetworkStackLatency),
    SetActorData(SetActorData),
    UpdateBlock(UpdateBlock),
    LevelEvent(LevelEvent),
    LevelSoundEvent(LevelSoundEvent),
    AddItemActor(AddItemActor),
    RemoveActor(RemoveActor),
    TakeItemActor(TakeItemActor),
    MoveActorAbsolute(MoveActorAbsolute),
    SetActorMotion(SetActorMotion),
    InventoryContent(InventoryContent),
    InventorySlot(InventorySlot),
    MobEquipment(MobEquipment),
    ItemStackResponse(ItemStackResponse),
    ContainerOpen(ContainerOpen),
    ContainerClose(ContainerClose),
    Respawn(Respawn),
    ActorEvent(ActorEvent),
    Text(Text),
    CraftingData(CraftingData),
    ContainerSetData(ContainerSetData),
    BlockEvent(BlockEvent),
    BlockActorData(BlockActorData),
});

#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests {
    use super::*;

    fn packet_bytes(p: &ClientPacket) -> Vec<u8> {
        let mut w = Writer::new();
        assert_eq!(p.encode(&mut w), Ok(()));
        w.into_inner()
    }

    #[test]
    fn client_packet_dispatch_round_trip() {
        let packets: Vec<ClientPacket> = vec![
            RequestNetworkSettings {
                client_protocol: PROTOCOL_VERSION,
            }
            .into(),
            ClientToServerHandshake.into(),
            ResourcePacksReadyForValidation.into(),
            SetLocalPlayerAsInitialised {
                entity_runtime_id: 1,
            }
            .into(),
        ];
        for p in packets {
            let bytes = packet_bytes(&p);
            assert_eq!(
                ClientPacket::decode(&bytes),
                Ok((Header::new(p.id()), p.clone()))
            );
        }
    }

    #[test]
    fn unknown_ids_are_rejected() {
        let mut w = Writer::new();
        Header::new(9).encode(&mut w);
        assert_eq!(
            ClientPacket::decode(w.as_slice()),
            Err(DecodeError::UnknownPacket(9))
        );
        assert_eq!(
            ClientPacket::decode_body(StartGame::ID, &[]),
            Err(DecodeError::UnknownPacket(StartGame::ID))
        );
        assert_eq!(
            ServerPacket::decode_body(PlayerAuthInput::ID, &[]),
            Err(DecodeError::UnknownPacket(PlayerAuthInput::ID))
        );
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let mut bytes = packet_bytes(&ClientToServerHandshake.into());
        bytes.push(0);
        assert_eq!(
            ClientPacket::decode(&bytes),
            Err(DecodeError::TrailingBytes(1))
        );
    }

    #[test]
    fn ids_are_unique_per_direction() {
        let client = [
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
        ];
        let server = [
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
            LevelSoundEvent::ID,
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
            CraftingData::ID,
            ContainerSetData::ID,
            BlockEvent::ID,
            BlockActorData::ID,
            Respawn::ID,
            ActorEvent::ID,
            Text::ID,
        ];
        for ids in [client.as_slice(), server.as_slice()] {
            for (i, a) in ids.iter().enumerate() {
                assert!(*a < 1024);
                assert!(!ids.iter().skip(i + 1).any(|b| b == a));
            }
        }
    }

    #[test]
    fn server_packet_round_trip_through_enum() {
        let p: ServerPacket = start_game::tests::flat_world().into();
        let mut w = Writer::new();
        assert_eq!(p.encode(&mut w), Ok(()));
        assert_eq!(
            ServerPacket::decode(w.as_slice()),
            Ok((Header::new(StartGame::ID), p))
        );
    }
}

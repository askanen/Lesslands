use super::common::{
    BlockPos, ChunkPos, read_bytes, read_list, read_list_u32_le, read_optional, write_list,
    write_list_u32_le, write_optional,
};
use super::limits::{MAX_BLOB_HASHES, MAX_CHUNK_PAYLOAD_LEN, MAX_SAVED_CHUNKS, MAX_SUB_CHUNKS};
use crate::io::{DecodeError, EncodeError, Reader, Writer};
use crate::packet::Packet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelChunk {
    pub position: ChunkPos,
    pub dimension: i32,
    pub sub_chunk_count: u32,
    pub sub_chunk_limit: Option<i32>,
    pub cache_enabled: bool,
    pub blob_hashes: Vec<u64>,
    pub raw_payload: Vec<u8>,
    pub client_biome_update: bool,
}

impl Packet for LevelChunk {
    const ID: u32 = 58;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let position = ChunkPos::decode(r)?;
        let dimension = r.var_i32()?;
        let sub_chunk_count = r.var_u32()?;
        if sub_chunk_count > MAX_SUB_CHUNKS {
            return Err(DecodeError::InvalidValue("sub-chunk count"));
        }
        Ok(Self {
            position,
            dimension,
            sub_chunk_count,
            sub_chunk_limit: read_optional(r, |r| r.var_i32())?,
            cache_enabled: r.bool()?,
            blob_hashes: read_list(r, MAX_BLOB_HASHES, 8, |r| r.u64_le())?,
            raw_payload: read_bytes(r, MAX_CHUNK_PAYLOAD_LEN)?,
            client_biome_update: r.bool()?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        self.position.encode(w);
        w.var_i32(self.dimension);
        w.var_u32(self.sub_chunk_count);
        write_optional(w, self.sub_chunk_limit.as_ref(), |w, v| {
            w.var_i32(*v);
            Ok(())
        })?;
        w.bool(self.cache_enabled);
        write_list(w, &self.blob_hashes, |w, h| {
            w.u64_le(*h);
            Ok(())
        })?;
        w.byte_array(&self.raw_payload)?;
        w.bool(self.client_biome_update);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkChunkPublisherUpdate {
    pub position: BlockPos,
    pub radius: u32,
    pub saved_chunks: Vec<ChunkPos>,
}

impl Packet for NetworkChunkPublisherUpdate {
    const ID: u32 = 121;

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            position: BlockPos::decode(r)?,
            radius: r.var_u32()?,
            saved_chunks: read_list_u32_le(r, MAX_SAVED_CHUNKS, 2, ChunkPos::decode)?,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        if self.saved_chunks.len() > MAX_SAVED_CHUNKS {
            return Err(EncodeError::LengthTooLarge(self.saved_chunks.len()));
        }
        self.position.encode(w);
        w.var_u32(self.radius);
        write_list_u32_le(w, &self.saved_chunks, |w, c| {
            c.encode(w);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::decode_body;
    use crate::packets::common::test_util::{encode, round_trip};

    fn chunk() -> LevelChunk {
        LevelChunk {
            position: ChunkPos { x: -1, z: 2 },
            dimension: 0,
            sub_chunk_count: 1,
            sub_chunk_limit: None,
            cache_enabled: false,
            blob_hashes: vec![],
            raw_payload: vec![9, 0, 0xFC],
            client_biome_update: false,
        }
    }

    #[test]
    fn level_chunk_round_trip() {
        round_trip(&chunk());
        round_trip(&LevelChunk {
            sub_chunk_count: 0,
            sub_chunk_limit: Some(4),
            cache_enabled: true,
            blob_hashes: vec![1, 2],
            ..chunk()
        });
    }

    #[test]
    fn level_chunk_bounds() {
        let too_many = encode(&LevelChunk {
            sub_chunk_count: MAX_SUB_CHUNKS + 1,
            ..chunk()
        });
        assert_eq!(
            decode_body::<LevelChunk>(&too_many),
            Err(DecodeError::InvalidValue("sub-chunk count"))
        );
        let hashes = encode(&LevelChunk {
            blob_hashes: vec![0; MAX_BLOB_HASHES + 1],
            ..chunk()
        });
        assert!(matches!(
            decode_body::<LevelChunk>(&hashes),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }

    #[test]
    fn publisher_update_round_trip_and_bound() {
        round_trip(&NetworkChunkPublisherUpdate {
            position: BlockPos { x: 1, y: -59, z: 3 },
            radius: 128,
            saved_chunks: vec![ChunkPos { x: 0, z: 0 }, ChunkPos { x: -4, z: 9 }],
        });
        let over = NetworkChunkPublisherUpdate {
            position: BlockPos::default(),
            radius: 0,
            saved_chunks: vec![ChunkPos::default(); MAX_SAVED_CHUNKS + 1],
        };
        let mut w = Writer::new();
        assert_eq!(
            over.encode(&mut w),
            Err(EncodeError::LengthTooLarge(MAX_SAVED_CHUNKS + 1))
        );
        let mut w = Writer::new();
        BlockPos::default().encode(&mut w);
        w.var_u32(0);
        w.u32_le(MAX_SAVED_CHUNKS as u32 + 1);
        assert!(matches!(
            decode_body::<NetworkChunkPublisherUpdate>(w.as_slice()),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }
}

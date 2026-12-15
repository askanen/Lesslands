use lesslands_types::{BlockPos, ChunkPos};
use lesslands_world::block_entity::{
    BlockEntity, MAX_BLOCK_ENTITIES, MAX_ENTITY_ITEMS, MAX_ENTITY_NAME_LEN, MAX_ENTITY_VALUES,
    NamedStack,
};

use crate::bytes::{Reader, put_i32, put_i64, put_u8, put_u16, put_u32};
use crate::chunk::ChunkError;

const MIN_ENTITY_LEN: usize = 16;

fn put_str(out: &mut Vec<u8>, s: &str) -> Result<(), ChunkError> {
    let len = u16::try_from(s.len())
        .ok()
        .filter(|n| usize::from(*n) <= MAX_ENTITY_NAME_LEN)
        .ok_or(ChunkError::BlockEntity("name too long"))?;
    put_u16(out, len);
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

fn read_str(r: &mut Reader<'_>) -> Result<Box<str>, ChunkError> {
    let len = usize::from(r.u16().ok_or(ChunkError::Truncated("block entity"))?);
    if len > MAX_ENTITY_NAME_LEN {
        return Err(ChunkError::BlockEntity("name too long"));
    }
    let bytes = r.take(len).ok_or(ChunkError::Truncated("block entity"))?;
    std::str::from_utf8(bytes)
        .map(Into::into)
        .map_err(|_| ChunkError::BlockEntity("name is not utf-8"))
}

pub fn encode(entities: &[BlockEntity]) -> Result<Vec<u8>, ChunkError> {
    if entities.len() > MAX_BLOCK_ENTITIES {
        return Err(ChunkError::BlockEntity("too many block entities"));
    }
    let mut out = Vec::with_capacity(4 + entities.len() * 64);
    put_u32(&mut out, u32::try_from(entities.len()).unwrap_or(u32::MAX));
    for e in entities {
        e.validate()
            .map_err(|_| ChunkError::BlockEntity("invalid block entity"))?;
        put_i32(&mut out, e.pos.x);
        put_i32(&mut out, e.pos.y);
        put_i32(&mut out, e.pos.z);
        put_str(&mut out, &e.kind)?;
        put_u8(&mut out, u8::try_from(e.items.len()).unwrap_or(u8::MAX));
        for (slot, stack) in &e.items {
            put_u8(&mut out, *slot);
            put_str(&mut out, &stack.name)?;
            put_u8(&mut out, stack.count);
            put_u16(&mut out, stack.damage);
        }
        put_u8(&mut out, u8::try_from(e.values.len()).unwrap_or(u8::MAX));
        for (key, value) in &e.values {
            put_str(&mut out, key)?;
            put_i64(&mut out, *value);
        }
    }
    Ok(out)
}

pub fn decode(body: &[u8], chunk: ChunkPos) -> Result<Vec<BlockEntity>, ChunkError> {
    let mut r = Reader::new(body);
    let truncated = || ChunkError::Truncated("block entity");
    let count = usize::try_from(r.u32().ok_or_else(truncated)?).unwrap_or(usize::MAX);
    if count > MAX_BLOCK_ENTITIES || count.saturating_mul(MIN_ENTITY_LEN) > r.remaining() {
        return Err(ChunkError::BlockEntity("too many block entities"));
    }
    let mut out: Vec<BlockEntity> = Vec::with_capacity(count);
    for _ in 0..count {
        let x = r.i32().ok_or_else(truncated)?;
        let y = r.i32().ok_or_else(truncated)?;
        let z = r.i32().ok_or_else(truncated)?;
        let pos = BlockPos::new(x, y, z);
        if pos.chunk() != chunk {
            return Err(ChunkError::BlockEntity("block entity outside its chunk"));
        }
        if out.iter().any(|e| e.pos == pos) {
            return Err(ChunkError::BlockEntity(
                "two block entities at one position",
            ));
        }
        let mut entity = BlockEntity::new(pos, &read_str(&mut r)?);
        let items = usize::from(r.u8().ok_or_else(truncated)?);
        if items > MAX_ENTITY_ITEMS {
            return Err(ChunkError::BlockEntity("too many items"));
        }
        for _ in 0..items {
            let slot = r.u8().ok_or_else(truncated)?;
            let name = read_str(&mut r)?;
            let count = r.u8().ok_or_else(truncated)?;
            let damage = r.u16().ok_or_else(truncated)?;
            entity.items.push((
                slot,
                NamedStack {
                    name,
                    count,
                    damage,
                },
            ));
        }
        let values = usize::from(r.u8().ok_or_else(truncated)?);
        if values > MAX_ENTITY_VALUES {
            return Err(ChunkError::BlockEntity("too many values"));
        }
        for _ in 0..values {
            let key = read_str(&mut r)?;
            let value = r.i64().ok_or_else(truncated)?;
            entity.values.push((key, value));
        }
        entity
            .validate()
            .map_err(|_| ChunkError::BlockEntity("invalid block entity"))?;
        out.push(entity);
    }
    if !r.is_empty() {
        return Err(ChunkError::Trailing("block entities"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn furnace(x: i32) -> BlockEntity {
        let mut e = BlockEntity::new(BlockPos::new(x, -60, 31), "minecraft:furnace");
        e.items.push((
            0,
            NamedStack {
                name: "minecraft:raw_iron".into(),
                count: 7,
                damage: 0,
            },
        ));
        e.items.push((
            2,
            NamedStack {
                name: "minecraft:iron_ingot".into(),
                count: 1,
                damage: 0,
            },
        ));
        e.values.push(("burn".into(), 1599));
        e.values.push(("xp".into(), i64::MIN));
        e
    }

    #[test]
    fn records_round_trip() -> Result<(), ChunkError> {
        let chunk = ChunkPos::new(-1, 1);
        let entities = vec![
            furnace(-1),
            furnace(-16),
            BlockEntity::new(BlockPos::new(-8, 0, 16), "x"),
        ];
        let bytes = encode(&entities)?;
        assert_eq!(decode(&bytes, chunk)?, entities);
        assert_eq!(decode(&encode(&[])?, chunk)?, Vec::new());
        Ok(())
    }

    #[test]
    fn hostile_records_are_refused() -> Result<(), ChunkError> {
        let chunk = ChunkPos::new(-1, 1);
        let bytes = encode(&[furnace(-1)])?;
        for n in 0..bytes.len() {
            assert!(decode(bytes.get(..n).unwrap_or_default(), chunk).is_err());
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(decode(&extra, chunk).is_err());
        assert!(decode(&bytes, ChunkPos::new(0, 1)).is_err());
        assert!(decode(&encode(&[furnace(-1), furnace(-1)])?, chunk).is_err());
        assert!(decode(&[0xFF, 0xFF, 0xFF, 0xFF], chunk).is_err());
        let mut empty = furnace(-1);
        if let Some(item) = empty.items.first_mut() {
            item.1.count = 0;
        }
        assert!(encode(&[empty]).is_err());
        Ok(())
    }
}

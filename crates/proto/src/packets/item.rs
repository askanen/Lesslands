use super::common::{read_bytes, read_optional, write_optional};
use super::limits::MAX_ITEM_USER_DATA_LEN;
use crate::io::{DecodeError, EncodeError, Reader, Writer};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemStack {
    pub network_id: i32,
    pub count: u16,
    pub metadata: u32,
    pub block_runtime_id: i32,
    pub user_data: Vec<u8>,
}

impl ItemStack {
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            network_id: r.var_i32()?,
            count: r.u16_le()?,
            metadata: r.var_u32()?,
            block_runtime_id: r.var_i32()?,
            user_data: read_bytes(r, MAX_ITEM_USER_DATA_LEN)?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.var_i32(self.network_id);
        w.u16_le(self.count);
        w.var_u32(self.metadata);
        w.var_i32(self.block_runtime_id);
        w.byte_array(&self.user_data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ItemInstance {
    pub network_id: i16,
    pub count: u16,
    pub metadata: u32,
    pub stack_network_id: Option<i32>,
    pub block_runtime_id: u32,
    pub user_data: Vec<u8>,
}

impl ItemInstance {
    pub const MIN_SIZE: usize = 8;

    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            network_id: r.i16_le()?,
            count: r.u16_le()?,
            metadata: r.var_u32()?,
            stack_network_id: read_optional(r, |r| r.var_i32())?,
            block_runtime_id: r.var_u32()?,
            user_data: read_bytes(r, MAX_ITEM_USER_DATA_LEN)?,
        })
    }

    pub fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        w.i16_le(self.network_id);
        w.u16_le(self.count);
        w.var_u32(self.metadata);
        write_optional(w, self.stack_network_id.as_ref(), |w, id| {
            w.var_i32(*id);
            Ok(())
        })?;
        w.var_u32(self.block_runtime_id);
        w.byte_array(&self.user_data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip_instance(item: &ItemInstance) {
        let mut w = Writer::new();
        assert_eq!(item.encode(&mut w), Ok(()));
        let bytes = w.into_inner();
        let mut r = Reader::new(&bytes);
        assert_eq!(ItemInstance::decode(&mut r).as_ref(), Ok(item));
        assert_eq!(r.expect_end(), Ok(()));
    }

    #[test]
    fn item_instance_round_trip() {
        round_trip_instance(&ItemInstance::default());
        round_trip_instance(&ItemInstance {
            network_id: 3,
            count: 64,
            metadata: 0,
            stack_network_id: Some(12),
            block_runtime_id: 99,
            user_data: vec![0xFF, 0xFF, 1, 10, 0, 0, 0, 0, 0, 0, 0, 0],
        });
        let mut w = Writer::new();
        assert_eq!(ItemInstance::default().encode(&mut w), Ok(()));
        assert_eq!(w.as_slice().len(), ItemInstance::MIN_SIZE);
    }

    #[test]
    fn item_user_data_is_bounded() {
        let mut w = Writer::new();
        w.var_i32(1);
        w.u16_le(1);
        w.var_u32(0);
        w.var_i32(0);
        w.var_u32(MAX_ITEM_USER_DATA_LEN as u32 + 1);
        assert!(matches!(
            ItemStack::decode(&mut Reader::new(w.as_slice())),
            Err(DecodeError::LengthTooLarge { .. })
        ));
    }
}

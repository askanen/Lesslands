#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::borrow::Cow;

use proptest::prelude::*;
use proptest::test_runner::Config;

use crate::batch::{self, BatchLimits};
use crate::compression::{self, ALGORITHM_FLATE, ALGORITHM_NONE};
use crate::io::{DecodeError, Reader, Writer};
use crate::packet::Header;

pub(crate) fn config(cases: u32) -> Config {
    Config {
        cases,
        failure_persistence: None,
        ..Config::default()
    }
}

pub(crate) fn finite_f32() -> impl Strategy<Value = f32> {
    any::<u32>().prop_map(|bits| {
        let v = f32::from_bits(bits);
        if v.is_nan() { 0.0 } else { v }
    })
}

fn encoded(f: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::new();
    f(&mut w);
    w.into_inner()
}

fn varint_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .position(|b| b & 0x80 == 0)
        .map_or(0, |i| i + 1)
}

#[derive(Debug, Clone)]
enum Op {
    U8,
    Bool,
    I8,
    U16Le,
    I16Le,
    U32Le,
    I32Le,
    U64Le,
    I64Le,
    F32Le,
    F64Le,
    U16Be,
    I32Be,
    U64Be,
    VarU32,
    VarU64,
    VarI32,
    VarI64,
    Bytes(usize),
    LenPrefix(usize),
    ByteArray(usize),
    String(usize),
    ListLen(usize, usize),
    ExpectEnd,
}

fn op() -> impl Strategy<Value = Op> {
    let fixed = prop_oneof![
        Just(Op::U8),
        Just(Op::Bool),
        Just(Op::I8),
        Just(Op::U16Le),
        Just(Op::I16Le),
        Just(Op::U32Le),
        Just(Op::I32Le),
        Just(Op::U64Le),
        Just(Op::I64Le),
        Just(Op::F32Le),
        Just(Op::F64Le),
        Just(Op::U16Be),
        Just(Op::I32Be),
        Just(Op::U64Be),
        Just(Op::VarU32),
        Just(Op::VarU64),
        Just(Op::VarI32),
        Just(Op::VarI64),
        Just(Op::ExpectEnd),
    ];
    let sized = prop_oneof![
        any::<usize>().prop_map(Op::Bytes),
        (0usize..=64).prop_map(Op::LenPrefix),
        (0usize..=64).prop_map(Op::ByteArray),
        (0usize..=64).prop_map(Op::String),
        (0usize..=64, 0usize..=64).prop_map(|(a, b)| Op::ListLen(a, b)),
        (0usize..=64, any::<usize>()).prop_map(|(a, b)| Op::ListLen(a, b)),
    ];
    prop_oneof![fixed, sized]
}

fn run(r: &mut Reader<'_>, op: &Op) -> Result<(), DecodeError> {
    match *op {
        Op::U8 => r.u8().map(drop),
        Op::Bool => r.bool().map(drop),
        Op::I8 => r.i8().map(drop),
        Op::U16Le => r.u16_le().map(drop),
        Op::I16Le => r.i16_le().map(drop),
        Op::U32Le => r.u32_le().map(drop),
        Op::I32Le => r.i32_le().map(drop),
        Op::U64Le => r.u64_le().map(drop),
        Op::I64Le => r.i64_le().map(drop),
        Op::F32Le => r.f32_le().map(drop),
        Op::F64Le => r.f64_le().map(drop),
        Op::U16Be => r.u16_be().map(drop),
        Op::I32Be => r.i32_be().map(drop),
        Op::U64Be => r.u64_be().map(drop),
        Op::VarU32 => r.var_u32().map(drop),
        Op::VarU64 => r.var_u64().map(drop),
        Op::VarI32 => r.var_i32().map(drop),
        Op::VarI64 => r.var_i64().map(drop),
        Op::Bytes(n) => r.bytes(n).map(drop),
        Op::LenPrefix(max) => r.len_prefix(max).map(drop),
        Op::ByteArray(max) => r.byte_array(max).map(drop),
        Op::String(max) => r.string(max).map(drop),
        Op::ListLen(max, min_item) => r.list_len(max, min_item).map(drop),
        Op::ExpectEnd => r.expect_end(),
    }
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn reader_programs_never_panic_and_never_grow(
        data in prop::collection::vec(any::<u8>(), 0..96),
        ops in prop::collection::vec(op(), 0..24),
    ) {
        let mut r = Reader::new(&data);
        for op in &ops {
            let before = r.remaining();
            let _ = run(&mut r, op);
            prop_assert!(r.remaining() <= before);
        }
    }

    #[test]
    fn fixed_width_round_trip(
        a in any::<u8>(), b in any::<bool>(), c in any::<i8>(), d in any::<u16>(),
        e in any::<i16>(), f in any::<u32>(), g in any::<i32>(), h in any::<u64>(),
        i in any::<i64>(), j in any::<u32>(), k in any::<u64>(), l in any::<u16>(),
        m in any::<i32>(), n in any::<u64>(),
    ) {
        let bytes = encoded(|w| {
            w.u8(a);
            w.bool(b);
            w.i8(c);
            w.u16_le(d);
            w.i16_le(e);
            w.u32_le(f);
            w.i32_le(g);
            w.u64_le(h);
            w.i64_le(i);
            w.f32_le(f32::from_bits(j));
            w.f64_le(f64::from_bits(k));
            w.u16_be(l);
            w.i32_be(m);
            w.u64_be(n);
        });
        let mut r = Reader::new(&bytes);
        prop_assert_eq!(r.u8(), Ok(a));
        prop_assert_eq!(r.bool(), Ok(b));
        prop_assert_eq!(r.i8(), Ok(c));
        prop_assert_eq!(r.u16_le(), Ok(d));
        prop_assert_eq!(r.i16_le(), Ok(e));
        prop_assert_eq!(r.u32_le(), Ok(f));
        prop_assert_eq!(r.i32_le(), Ok(g));
        prop_assert_eq!(r.u64_le(), Ok(h));
        prop_assert_eq!(r.i64_le(), Ok(i));
        prop_assert_eq!(r.f32_le().map(f32::to_bits), Ok(j));
        prop_assert_eq!(r.f64_le().map(f64::to_bits), Ok(k));
        prop_assert_eq!(r.u16_be(), Ok(l));
        prop_assert_eq!(r.i32_be(), Ok(m));
        prop_assert_eq!(r.u64_be(), Ok(n));
        prop_assert_eq!(r.expect_end(), Ok(()));
    }

    #[test]
    fn varint_round_trip_is_canonical(a in any::<u32>(), b in any::<u64>(), c in any::<i32>(), d in any::<i64>()) {
        for (bytes, max_len) in [
            (encoded(|w| w.var_u32(a)), 5),
            (encoded(|w| w.var_u64(b)), 10),
            (encoded(|w| w.var_i32(c)), 5),
            (encoded(|w| w.var_i64(d)), 10),
        ] {
            prop_assert!(bytes.len() <= max_len);
            prop_assert_eq!(varint_len(&bytes), bytes.len());
        }
        let (b32, b64, s32, s64) = (
            encoded(|w| w.var_u32(a)),
            encoded(|w| w.var_u64(b)),
            encoded(|w| w.var_i32(c)),
            encoded(|w| w.var_i64(d)),
        );
        let mut r = Reader::new(&b32);
        prop_assert_eq!(r.var_u32(), Ok(a));
        prop_assert_eq!(r.remaining(), 0);
        let mut r = Reader::new(&b64);
        prop_assert_eq!(r.var_u64(), Ok(b));
        prop_assert_eq!(r.remaining(), 0);
        let mut r = Reader::new(&s32);
        prop_assert_eq!(r.var_i32(), Ok(c));
        prop_assert_eq!(r.remaining(), 0);
        let mut r = Reader::new(&s64);
        prop_assert_eq!(r.var_i64(), Ok(d));
        prop_assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn varint_decode_of_arbitrary_bytes_is_bounded(data in prop::collection::vec(any::<u8>(), 0..16)) {
        let mut r = Reader::new(&data);
        if let Ok(v) = r.var_u32() {
            let used = data.len() - r.remaining();
            prop_assert!(used <= 5);
            prop_assert!(encoded(|w| w.var_u32(v)).len() <= used);
        }
        let mut r = Reader::new(&data);
        if let Ok(v) = r.var_u64() {
            let used = data.len() - r.remaining();
            prop_assert!(used <= 10);
            prop_assert!(encoded(|w| w.var_u64(v)).len() <= used);
        }
        let mut r = Reader::new(&data);
        if let Ok(v) = r.var_i32() {
            let used = data.len() - r.remaining();
            prop_assert!(encoded(|w| w.var_i32(v)).len() <= used);
        }
        let mut r = Reader::new(&data);
        if let Ok(v) = r.var_i64() {
            let used = data.len() - r.remaining();
            prop_assert!(encoded(|w| w.var_i64(v)).len() <= used);
        }
    }

    #[test]
    fn varint_longer_than_the_type_is_refused(
        mut tail in prop::collection::vec(any::<u8>(), 0..8),
        extra in 0u8..0x80,
    ) {
        let mut over32 = vec![0x80u8; 5];
        over32.push(extra);
        over32.append(&mut tail.clone());
        prop_assert_eq!(Reader::new(&over32).var_u32(), Err(DecodeError::VarIntTooLong));
        let mut over64 = vec![0x80u8; 10];
        over64.push(extra);
        over64.append(&mut tail);
        prop_assert_eq!(Reader::new(&over64).var_u64(), Err(DecodeError::VarIntTooLong));
    }

    #[test]
    fn strings_round_trip_within_their_bound(s in "\\PC{0,64}", slack in 0usize..8) {
        let bytes = encoded(|w| assert_eq!(w.string(&s), Ok(())));
        let mut r = Reader::new(&bytes);
        prop_assert_eq!(r.string(s.len() + slack), Ok(s.as_str()));
        prop_assert_eq!(r.remaining(), 0);
        if !s.is_empty() {
            let too_small = s.len() - 1;
            let refused = matches!(
                Reader::new(&bytes).string(too_small),
                Err(DecodeError::LengthTooLarge { .. })
            );
            prop_assert!(refused);
        }
    }

    #[test]
    fn byte_arrays_round_trip_within_their_bound(data in prop::collection::vec(any::<u8>(), 0..128), max in 0usize..160) {
        let bytes = encoded(|w| assert_eq!(w.byte_array(&data), Ok(())));
        let mut r = Reader::new(&bytes);
        match r.byte_array(max) {
            Ok(got) => {
                prop_assert!(data.len() <= max);
                prop_assert_eq!(got, data.as_slice());
                prop_assert_eq!(r.remaining(), 0);
            }
            Err(e) => {
                prop_assert!(data.len() > max);
                let too_large = matches!(e, DecodeError::LengthTooLarge { .. });
                prop_assert!(too_large);
            }
        }
    }

    #[test]
    fn string_decode_of_arbitrary_bytes_respects_the_bound(
        data in prop::collection::vec(any::<u8>(), 0..96),
        max in 0usize..64,
    ) {
        let mut r = Reader::new(&data);
        if let Ok(s) = r.string(max) {
            prop_assert!(s.len() <= max);
            prop_assert!(std::str::from_utf8(s.as_bytes()).is_ok());
            let used = data.len() - r.remaining();
            let reencoded = encoded(|w| assert_eq!(w.string(s), Ok(())));
            prop_assert!(reencoded.len() <= used);
        }
    }

    #[test]
    fn len_prefix_and_list_len_respect_their_bounds(
        data in prop::collection::vec(any::<u8>(), 0..64),
        max in 0usize..64,
        min_item in 0usize..8,
    ) {
        let mut r = Reader::new(&data);
        if let Ok(n) = r.len_prefix(max) {
            prop_assert!(n <= max);
        }
        let mut r = Reader::new(&data);
        if let Ok(n) = r.list_len(max, min_item) {
            prop_assert!(n <= max);
            prop_assert!(n * min_item <= r.remaining());
        }
    }

    #[test]
    fn list_len_never_overflows(min_item in any::<usize>(), n in any::<u32>()) {
        let bytes = encoded(|w| w.var_u32(n));
        let _ = Reader::new(&bytes).list_len(usize::MAX, min_item);
    }

    #[test]
    fn len_prefix_writer_agrees_with_reader(n in 0usize..1_000_000) {
        let bytes = encoded(|w| assert_eq!(w.len_prefix(n), Ok(())));
        prop_assert_eq!(Reader::new(&bytes).len_prefix(n), Ok(n));
        if n > 0 {
            prop_assert!(Reader::new(&bytes).len_prefix(n - 1).is_err());
        }
    }

    #[test]
    fn header_round_trip(id in 0u32..1024, sender in 0u8..4, target in 0u8..4) {
        let header = Header { id, sender_sub_client: sender, target_sub_client: target };
        let mut w = Writer::new();
        header.encode(&mut w);
        let bytes = w.into_inner();
        let mut r = Reader::new(&bytes);
        prop_assert_eq!(Header::decode(&mut r), Ok(header));
        prop_assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn header_decode_of_arbitrary_bytes_stays_in_range(data in prop::collection::vec(any::<u8>(), 0..8)) {
        let mut r = Reader::new(&data);
        if let Ok(header) = Header::decode(&mut r) {
            prop_assert!(header.id < 1024);
            prop_assert!(header.sender_sub_client < 4);
            prop_assert!(header.target_sub_client < 4);
            let mut w = Writer::new();
            header.encode(&mut w);
            let again = Header::decode(&mut Reader::new(w.as_slice()));
            prop_assert_eq!(again, Ok(header));
        }
    }

    #[test]
    fn header_encode_masks_out_of_range_fields(id in any::<u32>(), sender in any::<u8>(), target in any::<u8>()) {
        let mut w = Writer::new();
        Header { id, sender_sub_client: sender, target_sub_client: target }.encode(&mut w);
        let decoded = Header::decode(&mut Reader::new(w.as_slice()));
        prop_assert_eq!(
            decoded,
            Ok(Header { id: id & 0x3FF, sender_sub_client: sender & 3, target_sub_client: target & 3 })
        );
    }

    #[test]
    fn batch_join_then_split_round_trip(
        packets in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..40), 0..12),
    ) {
        let limits = BatchLimits { max_packets: 12, max_packet_len: 40 };
        let parts: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
        let joined = batch::join(parts.iter().copied()).unwrap();
        prop_assert_eq!(batch::split(&joined, limits), Ok(parts));
    }

    #[test]
    fn batch_split_of_arbitrary_bytes_respects_its_limits(
        data in prop::collection::vec(any::<u8>(), 0..128),
        max_packets in 0usize..10,
        max_packet_len in 0usize..40,
    ) {
        let limits = BatchLimits { max_packets, max_packet_len };
        if let Ok(parts) = batch::split(&data, limits) {
            prop_assert!(parts.len() <= max_packets);
            prop_assert!(parts.iter().all(|p| p.len() <= max_packet_len));
            let rejoined = batch::join(parts.iter().copied()).unwrap();
            prop_assert!(rejoined.len() <= data.len());
            prop_assert_eq!(batch::split(&rejoined, limits), Ok(parts));
        }
    }

    #[test]
    fn batch_split_refuses_one_packet_too_many(extra in 1usize..4, max_packets in 0usize..6) {
        let one: &[u8] = b"x";
        let joined = batch::join(std::iter::repeat_n(one, max_packets + extra)).unwrap();
        let limits = BatchLimits { max_packets, max_packet_len: 8 };
        let refused = matches!(batch::split(&joined, limits), Err(DecodeError::LengthTooLarge { .. }));
        prop_assert!(refused);
    }

    #[test]
    fn compression_round_trip(
        body in prop::collection::vec(any::<u8>(), 0..2048),
        threshold in prop_oneof![Just(0u16), Just(1u16), 0u16..4096],
        level in 0u8..=255,
    ) {
        let message = compression::compress(&body, threshold, level);
        let expect_plain = threshold == 0 || body.len() < usize::from(threshold);
        prop_assert_eq!(
            message.first(),
            Some(&if expect_plain { ALGORITHM_NONE } else { ALGORITHM_FLATE })
        );
        prop_assert_eq!(
            compression::decompress(&message, body.len()).map(Cow::into_owned),
            Ok(body.clone())
        );
        if !body.is_empty() {
            prop_assert!(compression::decompress(&message, body.len() - 1).is_err());
        }
    }

    #[test]
    fn compression_round_trip_of_repetitive_bodies(
        unit in prop::collection::vec(any::<u8>(), 1..8),
        repeat in 1usize..4096,
        level in 0u8..=10,
    ) {
        let body: Vec<u8> = unit.iter().copied().cycle().take(unit.len() * repeat).collect();
        let message = compression::compress(&body, 1, level);
        prop_assert_eq!(
            compression::decompress(&message, body.len()).map(Cow::into_owned),
            Ok(body)
        );
    }

    #[test]
    fn decompress_of_arbitrary_bytes_never_exceeds_the_cap(
        data in prop::collection::vec(any::<u8>(), 0..256),
        algorithm in prop_oneof![Just(ALGORITHM_FLATE), Just(ALGORITHM_NONE), any::<u8>()],
        max_len in 0usize..512,
    ) {
        let mut message = vec![algorithm];
        message.extend_from_slice(&data);
        if let Ok(out) = compression::decompress(&message, max_len) {
            prop_assert!(out.len() <= max_len);
        }
    }
}

proptest! {
    #![proptest_config(config(48))]

    #[test]
    fn decompression_bombs_stop_at_the_cap(
        unit in any::<u8>(),
        size in 1usize..(2 * 1024 * 1024),
        cap_divisor in 2usize..64,
    ) {
        let body = vec![unit; size];
        let message = compression::compress(&body, 1, compression::DEFAULT_LEVEL);
        let cap = size / cap_divisor;
        let refused = compression::decompress(&message, cap);
        if cap < size {
            prop_assert_eq!(
                refused,
                Err(DecodeError::LengthTooLarge { len: cap as u64 + 1, max: cap })
            );
        }
        prop_assert_eq!(
            compression::decompress(&message, size).map(Cow::into_owned),
            Ok(body)
        );
    }

    #[test]
    fn mutated_deflate_streams_never_exceed_the_cap(
        body in prop::collection::vec(any::<u8>(), 1..4096),
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 1..6),
        max_len in 0usize..8192,
    ) {
        let mut message = compression::compress(&body, 1, compression::DEFAULT_LEVEL);
        for (at, mask) in flips {
            let len = message.len();
            message[at % len] ^= mask;
        }
        if let Ok(out) = compression::decompress(&message, max_len) {
            prop_assert!(out.len() <= max_len);
        }
    }
}

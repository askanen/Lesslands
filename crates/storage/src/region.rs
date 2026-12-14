use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write as _};

use lesslands_types::ChunkPos;

use crate::bytes::{Reader, put_i32, put_u16, put_u32, put_u64};
use crate::chunk::{HEADER_LEN, MAX_RECORD};
use crate::crc::crc32;

pub const REGION_SHIFT: u32 = 5;
pub const REGION_SIDE: i32 = 1 << REGION_SHIFT;
pub const ENTRIES: usize = 1024;
pub const SECTOR: u64 = 512;
pub const SLOT_HEADER: usize = 32;
pub const ENTRY_LEN: usize = 12;
pub const SLOT_LEN: usize = SLOT_HEADER + ENTRIES * ENTRY_LEN + 4;
pub const SLOT_SECTORS: u32 = 25;
pub const SLOT_BYTES: u64 = SLOT_SECTORS as u64 * SECTOR;
pub const DATA_START: u32 = 2 * SLOT_SECTORS;
pub const MAX_SECTORS: u32 = 1 << 23;
pub const MAGIC: [u8; 8] = *b"LSREGION";
pub const VERSION: u16 = 1;
pub const EXTENSION: &str = "lsr";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionPos {
    pub x: i32,
    pub z: i32,
}

impl RegionPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    pub const fn of(chunk: ChunkPos) -> Self {
        Self {
            x: chunk.x >> REGION_SHIFT,
            z: chunk.z >> REGION_SHIFT,
        }
    }

    pub const fn index(chunk: ChunkPos) -> usize {
        (((chunk.z & (REGION_SIDE - 1)) << REGION_SHIFT) | (chunk.x & (REGION_SIDE - 1))) as usize
    }

    pub fn chunk(self, index: usize) -> Option<ChunkPos> {
        let index = i32::try_from(index)
            .ok()
            .filter(|&i| i < 1 << (2 * REGION_SHIFT))?;
        Some(ChunkPos::new(
            (self.x << REGION_SHIFT) | (index & (REGION_SIDE - 1)),
            (self.z << REGION_SHIFT) | (index >> REGION_SHIFT),
        ))
    }

    pub fn file_name(self) -> String {
        format!("r.{}.{}.{EXTENSION}", self.x, self.z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Entry {
    pub sector: u32,
    pub len: u32,
    pub version: u32,
}

impl Entry {
    pub const fn is_present(&self) -> bool {
        self.sector != 0
    }

    pub const fn sectors(&self) -> u32 {
        self.len.div_ceil(SECTOR as u32)
    }

    pub const fn end(&self) -> u32 {
        self.sector.saturating_add(self.sectors())
    }

    pub const fn byte_offset(&self) -> u64 {
        self.sector as u64 * SECTOR
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub generation: u64,
    pub entries: Vec<Entry>,
}

impl Table {
    pub fn empty(generation: u64) -> Self {
        Self {
            generation,
            entries: vec![Entry::default(); ENTRIES],
        }
    }

    pub fn present(&self) -> usize {
        self.entries.iter().filter(|e| e.is_present()).count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotError {
    Length(usize),
    Magic,
    Version(u16),
    Reserved,
    WrongRegion(RegionPos),
    Checksum,
    Entry(usize),
    Overlap(usize),
}

impl fmt::Display for SlotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length(n) => write!(f, "table of {n} bytes, expected {SLOT_LEN}"),
            Self::Magic => f.write_str("not a region table"),
            Self::Version(v) => write!(f, "region version {v} is not supported"),
            Self::Reserved => f.write_str("reserved table field is set"),
            Self::WrongRegion(r) => write!(f, "table of region {} {}", r.x, r.z),
            Self::Checksum => f.write_str("table checksum mismatch"),
            Self::Entry(i) => write!(f, "table entry {i} is out of bounds"),
            Self::Overlap(i) => write!(f, "table entry {i} overlaps another record"),
        }
    }
}

impl std::error::Error for SlotError {}

pub fn encode_slot(region: RegionPos, table: &Table) -> Vec<u8> {
    let mut out = Vec::with_capacity(SLOT_LEN);
    out.extend_from_slice(&MAGIC);
    put_u16(&mut out, VERSION);
    put_u16(&mut out, 0);
    put_i32(&mut out, region.x);
    put_i32(&mut out, region.z);
    put_u64(&mut out, table.generation);
    put_u32(&mut out, 0);
    for i in 0..ENTRIES {
        let e = table.entries.get(i).copied().unwrap_or_default();
        put_u32(&mut out, e.sector);
        put_u32(&mut out, e.len);
        put_u32(&mut out, e.version);
    }
    let crc = crc32(&out);
    put_u32(&mut out, crc);
    out
}

pub fn decode_slot(bytes: &[u8], region: RegionPos) -> Result<Table, SlotError> {
    if bytes.len() != SLOT_LEN {
        return Err(SlotError::Length(bytes.len()));
    }
    let (body, tail) = bytes
        .split_at_checked(SLOT_LEN - 4)
        .ok_or(SlotError::Length(bytes.len()))?;
    let stored = <[u8; 4]>::try_from(tail).map_err(|_| SlotError::Length(bytes.len()))?;
    let mut r = Reader::new(body);
    if r.take(MAGIC.len()) != Some(&MAGIC[..]) {
        return Err(SlotError::Magic);
    }
    if crc32(body) != u32::from_le_bytes(stored) {
        return Err(SlotError::Checksum);
    }
    let short = SlotError::Length(bytes.len());
    let version = r.u16().ok_or(short)?;
    if version != VERSION {
        return Err(SlotError::Version(version));
    }
    if r.u16().ok_or(short)? != 0 {
        return Err(SlotError::Reserved);
    }
    let found = RegionPos::new(r.i32().ok_or(short)?, r.i32().ok_or(short)?);
    if found != region {
        return Err(SlotError::WrongRegion(found));
    }
    let generation = r.u64().ok_or(short)?;
    if r.u32().ok_or(short)? != 0 {
        return Err(SlotError::Reserved);
    }
    let mut entries = Vec::with_capacity(ENTRIES);
    let mut extents = Vec::new();
    for i in 0..ENTRIES {
        let e = Entry {
            sector: r.u32().ok_or(short)?,
            len: r.u32().ok_or(short)?,
            version: r.u32().ok_or(short)?,
        };
        if e.is_present() {
            let len = usize::try_from(e.len).unwrap_or(usize::MAX);
            if e.sector < DATA_START
                || !(HEADER_LEN..=MAX_RECORD).contains(&len)
                || e.end() > MAX_SECTORS
            {
                return Err(SlotError::Entry(i));
            }
            extents.push((e.sector, e.end(), i));
        } else if e.len != 0 || e.version != 0 {
            return Err(SlotError::Entry(i));
        }
        entries.push(e);
    }
    extents.sort_unstable();
    for pair in extents.windows(2) {
        if let [(_, end, _), (start, _, i)] = pair
            && start < end
        {
            return Err(SlotError::Overlap(*i));
        }
    }
    Ok(Table {
        generation,
        entries,
    })
}

pub trait Disk {
    fn size(&mut self) -> io::Result<u64>;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()>;
    fn sync(&mut self) -> io::Result<()>;
}

impl Disk for File {
    fn size(&mut self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(buf)
    }

    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.write_all(data)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemDisk {
    pub bytes: Vec<u8>,
    pub writes: usize,
    pub syncs: usize,
    pub crash_at_write: Option<usize>,
    pub torn: usize,
}

impl MemDisk {
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            writes: 0,
            syncs: 0,
            crash_at_write: None,
            torn: 0,
        }
    }
}

fn crashed() -> io::Error {
    io::Error::other("simulated crash")
}

impl Disk for MemDisk {
    fn size(&mut self) -> io::Result<u64> {
        Ok(self.bytes.len() as u64)
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let start = usize::try_from(offset).map_err(|_| io::ErrorKind::UnexpectedEof)?;
        let end = start
            .checked_add(buf.len())
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        let src = self
            .bytes
            .get(start..end)
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(src);
        Ok(())
    }

    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        let crash = self.crash_at_write == Some(self.writes);
        self.writes += 1;
        let data = if crash {
            data.get(..self.torn.min(data.len())).unwrap_or_default()
        } else {
            data
        };
        let start = usize::try_from(offset).map_err(|_| io::Error::other("offset"))?;
        let end = start
            .checked_add(data.len())
            .ok_or_else(|| io::Error::other("offset"))?;
        if self.bytes.len() < end {
            self.bytes.resize(end, 0);
        }
        if let Some(dst) = self.bytes.get_mut(start..end) {
            dst.copy_from_slice(data);
        }
        if crash { Err(crashed()) } else { Ok(()) }
    }

    fn sync(&mut self) -> io::Result<()> {
        if self.crash_at_write.is_some_and(|at| self.writes > at) {
            return Err(crashed());
        }
        self.syncs += 1;
        Ok(())
    }
}

#[derive(Debug)]
pub enum RegionError {
    Io(io::Error),
    NoTable(SlotError),
    Truncated(ChunkPos),
    RecordSize(usize),
    Full,
    OutsideRegion(ChunkPos),
}

impl RegionError {
    pub fn is_corruption(&self) -> bool {
        match self {
            Self::NoTable(_) | Self::Truncated(_) => true,
            Self::Io(e) => e.kind() == io::ErrorKind::UnexpectedEof,
            _ => false,
        }
    }
}

impl fmt::Display for RegionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::NoTable(e) => write!(f, "no valid table: {e}"),
            Self::Truncated(p) => write!(f, "record of chunk {} {} lies past the end", p.x, p.z),
            Self::RecordSize(n) => write!(f, "record of {n} bytes is out of bounds"),
            Self::Full => f.write_str("region file reached its size limit"),
            Self::OutsideRegion(p) => write!(f, "chunk {} {} is not in this region", p.x, p.z),
        }
    }
}

impl std::error::Error for RegionError {}

impl From<io::Error> for RegionError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Write<'a> {
    pub pos: ChunkPos,
    pub record: &'a [u8],
    pub version: u32,
}

#[derive(Debug)]
pub struct RegionFile<D: Disk> {
    disk: D,
    pos: RegionPos,
    active: u64,
    table: Table,
    size: u64,
    lost: usize,
    damaged: bool,
}

fn allocate(used: &[(u32, u32)], need: u32) -> u32 {
    let mut cursor = DATA_START;
    for &(start, end) in used {
        if start >= cursor && start - cursor >= need {
            return cursor;
        }
        cursor = cursor.max(end);
    }
    cursor
}

impl<D: Disk> RegionFile<D> {
    pub fn create(mut disk: D, pos: RegionPos) -> Result<Self, RegionError> {
        let first = Table::empty(1);
        disk.write_at(0, &encode_slot(pos, &first))?;
        disk.write_at(SLOT_BYTES, &encode_slot(pos, &Table::empty(0)))?;
        disk.sync()?;
        let size = disk.size()?;
        Ok(Self {
            disk,
            pos,
            active: 0,
            table: first,
            size,
            lost: 0,
            damaged: false,
        })
    }

    pub fn open(mut disk: D, pos: RegionPos) -> Result<Self, RegionError> {
        let size = disk.size()?;
        let mut slots = [Err(SlotError::Length(0)), Err(SlotError::Length(0))];
        for (i, slot) in (0u64..).zip(slots.iter_mut()) {
            let offset = i * SLOT_BYTES;
            if offset + SLOT_LEN as u64 > size {
                continue;
            }
            let mut buf = vec![0u8; SLOT_LEN];
            disk.read_at(offset, &mut buf)?;
            *slot = decode_slot(&buf, pos);
        }
        let [a, b] = slots;
        let damaged = a.is_err() || b.is_err();
        let (active, mut table) = match (a, b) {
            (Ok(a), Ok(b)) if b.generation > a.generation => (1, b),
            (Ok(a), _) => (0, a),
            (Err(_), Ok(b)) => (1, b),
            (Err(e), Err(_)) => return Err(RegionError::NoTable(e)),
        };
        let mut lost = 0;
        for e in &mut table.entries {
            if e.is_present() && e.byte_offset() + u64::from(e.len) > size {
                *e = Entry::default();
                lost += 1;
            }
        }
        Ok(Self {
            disk,
            pos,
            active,
            table,
            size,
            lost,
            damaged,
        })
    }

    pub fn pos(&self) -> RegionPos {
        self.pos
    }

    pub fn table(&self) -> &Table {
        &self.table
    }

    pub fn lost(&self) -> usize {
        self.lost
    }

    pub fn damaged(&self) -> bool {
        self.damaged
    }

    pub fn disk(&self) -> &D {
        &self.disk
    }

    pub fn into_disk(self) -> D {
        self.disk
    }

    fn slot(&self, chunk: ChunkPos) -> Result<usize, RegionError> {
        if RegionPos::of(chunk) == self.pos {
            Ok(RegionPos::index(chunk))
        } else {
            Err(RegionError::OutsideRegion(chunk))
        }
    }

    pub fn entry(&self, chunk: ChunkPos) -> Option<Entry> {
        let index = self.slot(chunk).ok()?;
        self.table
            .entries
            .get(index)
            .copied()
            .filter(Entry::is_present)
    }

    pub fn read(&mut self, chunk: ChunkPos) -> Result<Option<Vec<u8>>, RegionError> {
        self.slot(chunk)?;
        let Some(entry) = self.entry(chunk) else {
            return Ok(None);
        };
        if entry.byte_offset() + u64::from(entry.len) > self.size {
            return Err(RegionError::Truncated(chunk));
        }
        let len = usize::try_from(entry.len).map_err(|_| RegionError::RecordSize(usize::MAX))?;
        let mut buf = vec![0u8; len];
        self.disk.read_at(entry.byte_offset(), &mut buf)?;
        Ok(Some(buf))
    }

    pub fn commit(&mut self, records: &[Write<'_>]) -> Result<(), RegionError> {
        if records.is_empty() {
            return Ok(());
        }
        let mut used: Vec<(u32, u32)> = self
            .table
            .entries
            .iter()
            .filter(|e| e.is_present())
            .map(|e| (e.sector, e.end()))
            .collect();
        used.sort_unstable();
        let mut next = Table {
            generation: self.table.generation.saturating_add(1),
            entries: self.table.entries.clone(),
        };
        let mut writes = Vec::with_capacity(records.len());
        for &Write {
            pos: chunk,
            record,
            version,
        } in records
        {
            let index = self.slot(chunk)?;
            if !(HEADER_LEN..=MAX_RECORD).contains(&record.len()) {
                return Err(RegionError::RecordSize(record.len()));
            }
            let len =
                u32::try_from(record.len()).map_err(|_| RegionError::RecordSize(record.len()))?;
            let need = len.div_ceil(SECTOR as u32);
            let start = allocate(&used, need);
            let end = start
                .checked_add(need)
                .filter(|&e| e <= MAX_SECTORS)
                .ok_or(RegionError::Full)?;
            let at = used.partition_point(|&(s, _)| s < start);
            used.insert(at, (start, end));
            if let Some(slot) = next.entries.get_mut(index) {
                *slot = Entry {
                    sector: start,
                    len,
                    version,
                };
            }
            writes.push((start, record));
        }
        for (start, record) in writes {
            let offset = u64::from(start) * SECTOR;
            self.disk.write_at(offset, record)?;
            self.size = self.size.max(offset + record.len() as u64);
        }
        self.disk.sync()?;
        let target = 1 - self.active;
        self.disk
            .write_at(target * SLOT_BYTES, &encode_slot(self.pos, &next))?;
        self.size = self.size.max(target * SLOT_BYTES + SLOT_LEN as u64);
        self.disk.sync()?;
        self.table = next;
        self.active = target;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn w(pos: ChunkPos, record: &[u8], version: u32) -> Write<'_> {
        Write {
            pos,
            record,
            version,
        }
    }

    fn record(pos: ChunkPos, len: usize, fill: u8) -> Vec<u8> {
        let mut r = Vec::with_capacity(len);
        r.extend_from_slice(&pos.x.to_le_bytes());
        r.extend_from_slice(&pos.z.to_le_bytes());
        r.resize(len.max(HEADER_LEN), fill);
        r
    }

    #[test]
    fn positions_map_to_regions_and_slots() {
        for (x, z) in [(0, 0), (31, 31), (-1, -1), (-32, 33), (i32::MIN, i32::MAX)] {
            let c = ChunkPos::new(x, z);
            let r = RegionPos::of(c);
            let i = RegionPos::index(c);
            assert!(i < ENTRIES);
            assert_eq!(r.chunk(i), Some(c));
        }
        assert_eq!(RegionPos::of(ChunkPos::new(-1, 32)), RegionPos::new(-1, 1));
        assert_eq!(RegionPos::new(-1, 1).file_name(), "r.-1.1.lsr");
        assert_eq!(RegionPos::new(0, 0).chunk(ENTRIES), None);
        assert_eq!(SLOT_LEN, 12_324);
        assert!(SLOT_LEN as u64 <= SLOT_BYTES);
    }

    #[test]
    fn records_survive_reopen_and_space_is_reused() -> TestResult {
        let region = RegionPos::new(-1, 2);
        let a = ChunkPos::new(-32, 64);
        let b = ChunkPos::new(-1, 95);
        let mut file = RegionFile::create(MemDisk::default(), region)?;
        assert_eq!(file.read(a)?, None);
        file.commit(&[w(a, &record(a, 1000, 1), 4), w(b, &record(b, 600, 2), 5)])?;
        assert_eq!(file.read(a)?, Some(record(a, 1000, 1)));
        assert_eq!(file.entry(b).map(|e| e.version), Some(5));
        let mut file = RegionFile::open(file.into_disk(), region)?;
        assert_eq!(file.read(b)?, Some(record(b, 600, 2)));
        assert_eq!(file.table().generation, 2);
        file.commit(&[w(a, &record(a, 900, 3), 4)])?;
        file.commit(&[w(a, &record(a, 900, 4), 4)])?;
        let size = file.disk().bytes.len();
        for n in 0..20u8 {
            file.commit(&[w(a, &record(a, 900, n), 4)])?;
        }
        assert_eq!(file.disk().bytes.len(), size);
        assert_eq!(file.read(a)?, Some(record(a, 900, 19)));
        assert_eq!(file.read(b)?, Some(record(b, 600, 2)));
        assert!(matches!(
            file.read(ChunkPos::new(0, 0)),
            Err(RegionError::OutsideRegion(_))
        ));
        assert!(matches!(
            file.commit(&[w(a, &[0; 3], 0)]),
            Err(RegionError::RecordSize(3))
        ));
        Ok(())
    }

    #[test]
    fn a_crash_at_any_write_keeps_the_previous_records() -> TestResult {
        let region = RegionPos::new(0, 0);
        let a = ChunkPos::new(1, 1);
        let b = ChunkPos::new(2, 2);
        let mut file = RegionFile::create(MemDisk::default(), region)?;
        file.commit(&[w(a, &record(a, 700, 1), 1)])?;
        let base = file.into_disk();
        for crash in 0..3 {
            for torn in [0, 1, 100, 5000] {
                let mut disk = base.clone();
                disk.writes = 0;
                disk.crash_at_write = Some(crash);
                disk.torn = torn;
                let mut file = RegionFile::open(disk, region)?;
                let result =
                    file.commit(&[w(a, &record(a, 700, 9), 1), w(b, &record(b, 300, 9), 1)]);
                assert!(result.is_err());
                let mut disk = file.into_disk();
                disk.crash_at_write = None;
                let mut again = RegionFile::open(disk, region)?;
                assert_eq!(
                    again.read(a)?,
                    Some(record(a, 700, 1)),
                    "crash {crash} torn {torn}"
                );
                assert_eq!(again.read(b)?, None);
            }
        }
        Ok(())
    }

    #[test]
    fn hostile_tables_are_refused() {
        let region = RegionPos::new(0, 0);
        let mut table = Table::empty(3);
        let good = encode_slot(region, &table);
        assert_eq!(decode_slot(&good, region), Ok(table.clone()));
        assert_eq!(
            decode_slot(&good, RegionPos::new(1, 0)),
            Err(SlotError::WrongRegion(region))
        );
        assert!(decode_slot(good.get(..100).unwrap_or_default(), region).is_err());
        let cases = [
            Entry {
                sector: 1,
                len: 100,
                version: 0,
            },
            Entry {
                sector: DATA_START,
                len: 4,
                version: 0,
            },
            Entry {
                sector: MAX_SECTORS,
                len: 100,
                version: 0,
            },
            Entry {
                sector: 0,
                len: 100,
                version: 0,
            },
        ];
        for bad in cases {
            if let Some(e) = table.entries.get_mut(7) {
                *e = bad;
            }
            assert_eq!(
                decode_slot(&encode_slot(region, &table), region),
                Err(SlotError::Entry(7)),
                "{bad:?}"
            );
        }
        if let Some(e) = table.entries.get_mut(7) {
            *e = Entry {
                sector: DATA_START,
                len: 1024,
                version: 0,
            };
        }
        if let Some(e) = table.entries.get_mut(9) {
            *e = Entry {
                sector: DATA_START + 1,
                len: 100,
                version: 0,
            };
        }
        assert_eq!(
            decode_slot(&encode_slot(region, &table), region),
            Err(SlotError::Overlap(9))
        );
    }

    #[test]
    fn records_past_the_end_are_dropped_on_open() -> TestResult {
        let region = RegionPos::new(0, 0);
        let a = ChunkPos::new(0, 0);
        let b = ChunkPos::new(1, 0);
        let mut file = RegionFile::create(MemDisk::default(), region)?;
        file.commit(&[w(a, &record(a, 500, 1), 1), w(b, &record(b, 500, 2), 1)])?;
        let mut disk = file.into_disk();
        let cut = disk.bytes.len() - 10;
        disk.bytes.truncate(cut);
        let mut file = RegionFile::open(disk, region)?;
        assert_eq!(file.lost(), 1);
        assert_eq!(file.read(a)?, Some(record(a, 500, 1)));
        assert_eq!(file.read(b)?, None);
        Ok(())
    }
}

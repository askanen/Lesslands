use std::fmt;

pub const VOLUME: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalPos(u16);

impl LocalPos {
    pub const fn new(x: u8, y: u8, z: u8) -> Self {
        Self(((x as u16 & 15) << 8) | ((z as u16 & 15) << 4) | (y as u16 & 15))
    }

    pub const fn from_index(index: u16) -> Self {
        Self(index & 0x0FFF)
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn x(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub const fn y(self) -> u8 {
        (self.0 & 15) as u8
    }

    pub const fn z(self) -> u8 {
        ((self.0 >> 4) & 15) as u8
    }

    pub fn all() -> impl Iterator<Item = Self> {
        (0..VOLUME as u16).map(Self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bits {
    B0 = 0,
    B1 = 1,
    B2 = 2,
    B3 = 3,
    B4 = 4,
    B5 = 5,
    B6 = 6,
    B8 = 8,
    B16 = 16,
}

impl Bits {
    const ALL: [Self; 9] = [
        Self::B0,
        Self::B1,
        Self::B2,
        Self::B3,
        Self::B4,
        Self::B5,
        Self::B6,
        Self::B8,
        Self::B16,
    ];

    pub fn from_u8(bits: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.get() == bits)
    }

    pub const fn get(self) -> u8 {
        self as u8
    }

    pub fn for_palette_len(len: usize) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.capacity() >= len)
    }

    pub const fn capacity(self) -> usize {
        match self {
            Self::B16 => VOLUME,
            b => 1 << b.get(),
        }
    }

    pub const fn per_word(self) -> usize {
        match self {
            Self::B0 => 0,
            b => 32 / b.get() as usize,
        }
    }

    pub const fn word_count(self) -> usize {
        match self.per_word() {
            0 => 0,
            n => VOLUME.div_ceil(n),
        }
    }

    const fn mask(self) -> u32 {
        (1u32 << self.get()) - 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorageError {
    WordCount {
        bits: u8,
        expected: usize,
        got: usize,
    },
    EmptyPalette,
    PaletteTooLarge {
        bits: u8,
        len: usize,
    },
    IndexOutOfPalette {
        index: u32,
        len: usize,
    },
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WordCount {
                bits,
                expected,
                got,
            } => write!(f, "{bits} bits per index need {expected} words, got {got}"),
            Self::EmptyPalette => f.write_str("empty palette"),
            Self::PaletteTooLarge { bits, len } => {
                write!(f, "palette of {len} entries does not fit {bits} bits")
            }
            Self::IndexOutOfPalette { index, len } => {
                write!(f, "palette index {index} outside a palette of {len}")
            }
        }
    }
}

impl std::error::Error for StorageError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PalettedStorage<T> {
    bits: Bits,
    words: Vec<u32>,
    palette: Vec<T>,
    fill: T,
}

impl<T: Copy + Eq> PalettedStorage<T> {
    pub fn uniform(value: T) -> Self {
        Self {
            bits: Bits::B0,
            words: Vec::new(),
            palette: vec![value],
            fill: value,
        }
    }

    pub fn from_parts(bits: Bits, words: Vec<u32>, palette: Vec<T>) -> Result<Self, StorageError> {
        let fill = *palette.first().ok_or(StorageError::EmptyPalette)?;
        if words.len() != bits.word_count() {
            return Err(StorageError::WordCount {
                bits: bits.get(),
                expected: bits.word_count(),
                got: words.len(),
            });
        }
        if palette.len() > bits.capacity() {
            return Err(StorageError::PaletteTooLarge {
                bits: bits.get(),
                len: palette.len(),
            });
        }
        let storage = Self {
            bits,
            words,
            palette,
            fill,
        };
        if bits != Bits::B0 {
            for pos in LocalPos::all() {
                let index = storage.palette_index(pos);
                if index as usize >= storage.palette.len() {
                    return Err(StorageError::IndexOutOfPalette {
                        index,
                        len: storage.palette.len(),
                    });
                }
            }
        }
        Ok(storage)
    }

    pub fn bits(&self) -> Bits {
        self.bits
    }

    pub fn words(&self) -> &[u32] {
        &self.words
    }

    pub fn palette(&self) -> &[T] {
        &self.palette
    }

    pub fn is_uniform(&self, value: T) -> bool {
        self.palette.iter().all(|&v| v == value)
    }

    fn slot(&self, pos: LocalPos) -> (usize, u32) {
        let per_word = self.bits.per_word().max(1);
        let word = pos.index() / per_word;
        let shift = (pos.index() % per_word) as u32 * u32::from(self.bits.get());
        (word, shift)
    }

    fn palette_index(&self, pos: LocalPos) -> u32 {
        if self.bits == Bits::B0 {
            return 0;
        }
        let (word, shift) = self.slot(pos);
        self.words
            .get(word)
            .map_or(0, |w| (w >> shift) & self.bits.mask())
    }

    fn set_palette_index(&mut self, pos: LocalPos, index: u32) {
        if self.bits == Bits::B0 {
            return;
        }
        let (word, shift) = self.slot(pos);
        let mask = self.bits.mask();
        if let Some(w) = self.words.get_mut(word) {
            *w = (*w & !(mask << shift)) | ((index & mask) << shift);
        }
    }

    pub fn get(&self, pos: LocalPos) -> T {
        self.palette
            .get(self.palette_index(pos) as usize)
            .copied()
            .unwrap_or(self.fill)
    }

    pub fn set(&mut self, pos: LocalPos, value: T) {
        let index = match self.palette.iter().position(|&v| v == value) {
            Some(i) => i,
            None => {
                if self.palette.len() >= VOLUME {
                    self.compact_without(Some(pos));
                }
                self.palette.push(value);
                let len = self.palette.len();
                if len > self.bits.capacity() {
                    self.grow(len);
                }
                len - 1
            }
        };
        self.set_palette_index(pos, index as u32);
    }

    fn grow(&mut self, len: usize) {
        let Some(bits) = Bits::for_palette_len(len) else {
            return;
        };
        let mut grown = Self {
            bits,
            words: vec![0; bits.word_count()],
            palette: Vec::new(),
            fill: self.fill,
        };
        for pos in LocalPos::all() {
            grown.set_palette_index(pos, self.palette_index(pos));
        }
        self.bits = grown.bits;
        self.words = grown.words;
    }

    pub fn fill_layer(&mut self, y: u8, value: T) {
        for x in 0..16 {
            for z in 0..16 {
                self.set(LocalPos::new(x, y, z), value);
            }
        }
    }

    pub fn compact(&mut self) {
        self.compact_without(None);
    }

    fn compact_without(&mut self, skip: Option<LocalPos>) {
        const UNUSED: u32 = u32::MAX;
        let indices: Vec<u32> = LocalPos::all().map(|p| self.palette_index(p)).collect();
        let mut used = vec![false; self.palette.len()];
        for (pos, &old) in LocalPos::all().zip(&indices) {
            if Some(pos) != skip
                && let Some(u) = used.get_mut(old as usize)
            {
                *u = true;
            }
        }
        let mut remap = vec![UNUSED; self.palette.len()];
        let mut palette = Vec::new();
        for ((slot, &value), &u) in remap.iter_mut().zip(&self.palette).zip(&used) {
            if u {
                *slot = u32::try_from(palette.len()).unwrap_or(0);
                palette.push(value);
            }
        }
        let Some(&first) = palette.first() else {
            return;
        };
        let bits = match palette.len() {
            1 => Bits::B0,
            len => Bits::for_palette_len(len).unwrap_or(Bits::B16),
        };
        let mut out = Self {
            bits,
            words: vec![0; bits.word_count()],
            palette,
            fill: first,
        };
        for (pos, &old) in LocalPos::all().zip(&indices) {
            let new = remap
                .get(old as usize)
                .copied()
                .filter(|&n| n != UNUSED)
                .unwrap_or(0);
            out.set_palette_index(pos, new);
        }
        *self = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_wld01_the_palette_never_exceeds_the_volume() {
        let mut s = PalettedStorage::uniform(0u32);
        for (i, pos) in LocalPos::all().enumerate() {
            s.set(pos, i as u32);
        }
        assert_eq!(s.palette().len(), VOLUME);
        s.set(LocalPos::from_index(0), 99_999);
        assert_eq!(s.palette().len(), VOLUME);
        assert_eq!(s.get(LocalPos::from_index(0)), 99_999);
        for (i, pos) in LocalPos::all().enumerate().skip(1) {
            assert_eq!(s.get(pos), i as u32);
        }
        for k in 0..5000u32 {
            let pos = LocalPos::from_index((k * 37 % 4096) as u16);
            s.set(pos, 1_000_000 + k);
            assert!(s.palette().len() <= VOLUME);
            assert_eq!(s.get(pos), 1_000_000 + k);
        }
    }

    #[test]
    fn audit_wld02_a_new_value_in_a_full_palette_is_cheap() {
        let mut s = PalettedStorage::uniform(0u32);
        for (i, pos) in LocalPos::all().enumerate() {
            s.set(pos, i as u32 + 1);
        }
        let start = std::time::Instant::now();
        let n = 200u32;
        for k in 0..n {
            s.set(LocalPos::from_index((k * 37 % 4096) as u16), 1_000_000 + k);
        }
        let each = start.elapsed() / n;
        eprintln!("new value into a full palette: {each:?} per set");
        assert!(each < std::time::Duration::from_millis(2), "{each:?}");
    }

    #[test]
    fn compaction_keeps_every_value_and_shrinks_the_index() {
        let mut s = PalettedStorage::uniform(0u32);
        for (i, pos) in LocalPos::all().enumerate() {
            s.set(pos, (i % 300) as u32);
        }
        for pos in LocalPos::all() {
            s.set(pos, pos.index() as u32 % 3);
        }
        assert_eq!(s.bits(), Bits::B16);
        let before: Vec<u32> = LocalPos::all().map(|p| s.get(p)).collect();
        s.compact();
        assert_eq!(s.palette().len(), 3);
        assert_eq!(s.bits(), Bits::B2);
        assert_eq!(
            LocalPos::all().map(|p| s.get(p)).collect::<Vec<_>>(),
            before
        );
        for pos in LocalPos::all() {
            s.set(pos, 9);
        }
        s.compact();
        assert_eq!(s.bits(), Bits::B0);
        assert!(s.is_uniform(9));
    }

    #[test]
    fn word_counts_match_protocol() {
        let counts: Vec<(u8, usize)> = Bits::ALL
            .iter()
            .map(|b| (b.get(), b.word_count()))
            .collect();
        assert_eq!(
            counts,
            vec![
                (0, 0),
                (1, 128),
                (2, 256),
                (3, 410),
                (4, 512),
                (5, 683),
                (6, 820),
                (8, 1024),
                (16, 2048)
            ]
        );
        assert_eq!(Bits::from_u8(7), None);
        assert_eq!(Bits::from_u8(16), Some(Bits::B16));
    }

    #[test]
    fn local_pos_layout() {
        let p = LocalPos::new(1, 2, 3);
        assert_eq!(p.index(), (1 << 8) | (3 << 4) | 2);
        assert_eq!((p.x(), p.y(), p.z()), (1, 2, 3));
        assert_eq!(LocalPos::new(255, 255, 255).index(), 4095);
    }

    #[test]
    fn set_get_grows_through_every_size() {
        let mut s = PalettedStorage::uniform(0u32);
        for (i, pos) in LocalPos::all().enumerate() {
            s.set(pos, i as u32);
        }
        assert_eq!(s.bits(), Bits::B16);
        assert_eq!(s.palette().len(), VOLUME);
        for (i, pos) in LocalPos::all().enumerate() {
            assert_eq!(s.get(pos), i as u32);
        }
    }

    #[test]
    fn growth_keeps_values() {
        let mut s = PalettedStorage::uniform(7u32);
        let mut expected = vec![7u32; VOLUME];
        for n in 0..40u32 {
            let pos = LocalPos::from_index((n * 97 % 4096) as u16);
            s.set(pos, 100 + n);
            if let Some(e) = expected.get_mut(pos.index()) {
                *e = 100 + n;
            }
            let all: Vec<u32> = LocalPos::all().map(|p| s.get(p)).collect();
            assert_eq!(all, expected);
        }
        assert_eq!(s.bits(), Bits::B6);
    }

    #[test]
    fn palette_never_exceeds_volume() {
        let mut s = PalettedStorage::uniform(0u32);
        for v in 0..10_000u32 {
            s.set(LocalPos::new(0, 0, 0), v);
            s.set(LocalPos::new(15, 15, 15), v + 1);
        }
        assert!(s.palette().len() <= VOLUME);
        assert_eq!(s.get(LocalPos::new(0, 0, 0)), 9_999);
        assert_eq!(s.get(LocalPos::new(15, 15, 15)), 10_000);
        assert_eq!(s.get(LocalPos::new(3, 3, 3)), 0);
    }

    #[test]
    fn palette_never_exceeds_the_sub_chunk_volume() {
        let mut s = PalettedStorage::uniform(u32::MAX);
        for i in 0..4110u32 {
            s.set(LocalPos::from_index((i % 4096) as u16), i);
            assert!(s.palette().len() <= s.bits().capacity());
        }
        assert_eq!(s.get(LocalPos::from_index(0)), 4096);
        assert_eq!(s.get(LocalPos::from_index(13)), 4109);
        assert_eq!(s.get(LocalPos::from_index(14)), 14);
        assert!(
            PalettedStorage::from_parts(s.bits(), s.words().to_vec(), s.palette().to_vec()).is_ok()
        );
    }

    #[test]
    fn compact_drops_unused_entries() {
        let mut s = PalettedStorage::uniform(1u32);
        s.fill_layer(0, 2);
        s.fill_layer(1, 3);
        s.fill_layer(1, 1);
        assert_eq!(s.palette(), &[1, 2, 3]);
        s.compact();
        assert_eq!(s.palette(), &[1, 2]);
        assert_eq!(s.bits(), Bits::B1);
        assert_eq!(s.get(LocalPos::new(4, 0, 9)), 2);
        assert_eq!(s.get(LocalPos::new(4, 1, 9)), 1);
        s.fill_layer(0, 1);
        s.compact();
        assert_eq!(s, PalettedStorage::uniform(1));
    }

    #[test]
    fn from_parts_validates() {
        assert_eq!(
            PalettedStorage::<u32>::from_parts(Bits::B1, vec![0; 128], vec![]),
            Err(StorageError::EmptyPalette)
        );
        assert!(matches!(
            PalettedStorage::from_parts(Bits::B1, vec![0; 127], vec![1u32]),
            Err(StorageError::WordCount { .. })
        ));
        assert!(matches!(
            PalettedStorage::from_parts(Bits::B1, vec![0; 128], vec![1u32, 2, 3]),
            Err(StorageError::PaletteTooLarge { .. })
        ));
        assert_eq!(
            PalettedStorage::from_parts(Bits::B1, vec![2; 128], vec![1u32]),
            Err(StorageError::IndexOutOfPalette { index: 1, len: 1 })
        );
        let mut words = vec![0xC000_0000u32; 410];
        if let Some(last) = words.last_mut() {
            *last = 0xFFFC_0000;
        }
        assert!(PalettedStorage::from_parts(Bits::B3, words, vec![1u32]).is_ok());
    }
}

//! Numbers in a table, and a limit on how much of it is read.

use std::collections::HashSet;

/// A table from its first byte on. What comes after it in the file can follow. Reading past the end gives nothing.
#[derive(Clone, Copy)]
pub struct Table<'a>(pub &'a [u8]);

impl<'a> Table<'a> {
    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }

    pub fn u16(self, at: usize) -> Option<u16> {
        Some(u16::from_be_bytes(*self.0.get(at..)?.first_chunk()?))
    }

    pub fn u32(self, at: usize) -> Option<u32> {
        Some(u32::from_be_bytes(*self.0.get(at..)?.first_chunk()?))
    }

    /// A number that counts something or says where it is.
    pub fn size(self, at: usize) -> Option<usize> {
        self.u16(at).map(usize::from)
    }

    pub fn long_size(self, at: usize) -> Option<usize> {
        usize::try_from(self.u32(at)?).ok()
    }

    /// Checks that all these numbers from here on name something that exists.
    pub fn all_below(self, at: usize, count: usize, limit: usize) -> Option<()> {
        (0..count).all(|number| self.size(at + 2 * number).is_some_and(|number| number < limit)).then_some(())
    }

    pub fn from(self, at: usize) -> Option<Self> {
        self.0.get(at..).map(Table)
    }
}

/// Tables can point to the same bytes again and again, and each time they are copied. So a small file could ask for
/// gigabytes. Every byte counts here as often as something points to it.
pub struct Budget {
    bytes: usize,
    glyphs: usize,
    /// How many bytes come after the start of each table, which says where it is, and how many are its own.
    tables: HashSet<(usize, usize)>,
    groups: usize,
    packing: usize,
    pub counts: Counts,
}

/// How many changes each part of a store has. A change is named by the number of the part, and its own.
#[derive(Default)]
pub struct Changes(pub Vec<usize>);

impl Changes {
    pub fn has(&self, part: usize, number: usize) -> Option<()> {
        const NONE: (usize, usize) = (0xffff, 0xffff);
        ((part, number) == NONE || self.0.get(part).is_some_and(|count| number < *count)).then_some(())
    }
}

/// How many there are of what the tables name by number.
#[derive(Default)]
pub struct Counts {
    pub glyphs: usize,
    pub lookups: usize,
    pub features: usize,
    pub mark_sets: usize,
    pub changes: Changes,
}

/// Every table needs some memory of its own.
const TABLE: usize = 16;
/// For all large tables together. Nastaliq fonts need up to 67 million. A hostile one takes about ten seconds.
const MAX_PACKING: usize = 80 << 20;

impl Budget {
    /// The hungriest of 325 fonts for all kinds of scripts needs a fifth of the bytes, and two thirds of the glyphs.
    pub fn new(glyphs: usize) -> Self {
        Self {
            bytes: 8 << 20,
            glyphs: 16 << 20,
            tables: HashSet::new(),
            groups: 0,
            packing: MAX_PACKING,
            counts: Counts { glyphs, ..Counts::default() },
        }
    }

    /// The table has this many bytes, and they are paid for.
    pub fn read(&mut self, table: Table, length: usize) -> Option<()> {
        table.0.get(..length)?;
        self.tables.insert((table.0.len(), length));
        self.spend(length + TABLE)
    }

    pub fn spend(&mut self, bytes: usize) -> Option<()> {
        self.bytes = self.bytes.checked_sub(bytes)?;
        Some(())
    }

    /// From here on, tables are counted for one large table.
    pub fn start_packing(&mut self) {
        self.tables.clear();
        self.groups = 0;
    }

    /// Subtables, and whatever has an offset of 32 bits.
    pub fn count_group(&mut self) {
        self.groups += 1;
    }

    /// `write-fonts` can look at all tables again for every group that it moves. It writes a table once, however often it
    /// is used.
    pub fn can_be_packed(&mut self) -> Option<()> {
        self.packing = self.packing.checked_sub(self.tables.len().checked_mul(self.groups)?)?;
        Some(())
    }

    /// A few bytes can stand for all glyphs from one number to another.
    pub fn spend_glyphs(&mut self, count: usize) -> Option<()> {
        self.glyphs = self.glyphs.checked_sub(count)?;
        Some(())
    }
}

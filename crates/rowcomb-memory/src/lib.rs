//! Remembers what a database held, shows what changed since, and rolls it back.
//!
//! A checkpoint is a copy of every table at one moment, in a folder that only the user can read. This crate never decides whether a
//! database may have one. It must never call a roll back done without having read everything again and compared it.
mod compare;
mod roll;
mod store;

pub use compare::{Changes, Made, Row, TableChanges, compare_made};
pub use roll::{Done, What};
pub use store::{Checkpoint, Copy, Kept, Kind, LARGE, Names, News, Store};

/// What went wrong, as a sentence for people.
pub type Result<T> = std::result::Result<T, String>;

/// A sum over rows that doesn't depend on their order. Two tables with the same rows have the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Print {
    pub rows: u64,
    sum: u128,
}
impl Print {
    pub fn add(&mut self, line: &[u8]) {
        self.rows += 1;
        self.sum = self.sum.wrapping_add(u128::from_le_bytes(blake3::hash(line).as_bytes()[..16].try_into().unwrap()));
    }
    fn text(self) -> String {
        format!("{} {:032x}", self.rows, self.sum)
    }
}

/// A short number for a line. Among some million rows, two different ones practically never share it.
fn short(line: &[u8]) -> u64 {
    u64::from_le_bytes(blake3::hash(line).as_bytes()[..8].try_into().unwrap())
}

/// A name for some bytes, for files and marks.
pub fn name_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex()[..24].to_string()
}

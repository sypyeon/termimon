//! Xorshift random numbers: plenty for wandering and games.

use std::time::{SystemTime, UNIX_EPOCH};

pub struct Random(u32);

impl Random {
    pub fn new(seed: u32) -> Self {
        Random(seed.max(1))
    }

    pub fn from_clock() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        Self::new(now.map_or(1, |d| d.subsec_nanos()))
    }

    /// A number from 0 up to, but not including, `limit`.
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % limit
    }
}

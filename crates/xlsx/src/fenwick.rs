//! Fenwick Tree (Binary Indexed Tree) dimension index for O(log N) prefix sums,
//! point updates, and viewport binary-search lookups up to 1,048,576 rows / 16,384 columns.

use std::collections::HashMap;

/// Excel maximum row count (2^20 = 1,048,576).
pub const MAX_EXCEL_ROWS: usize = 1_048_576;
/// Excel maximum column count (2^14 = 16,384).
pub const MAX_EXCEL_COLS: usize = 16_384;

/// Sparse-delta Fenwick Tree over a 0-indexed array of non-negative dimension sizes (pt or px).
///
/// Stores deviations from `default_size` so initialization of 1,048,576 rows only allocates
/// zero-initialized pages and executes in sub-millisecond time while supporting:
/// - `size_of(idx)`: O(1)
/// - `set_size(idx, val)`: O(log N)
/// - `offset_of(idx)`: O(log N)
/// - `index_at_offset(pos)`: O(log N) via Fenwick binary lifting
#[derive(Debug, Clone)]
pub struct DimensionIndex {
    len: usize,
    default_size: f64,
    /// 1-indexed Binary Indexed Tree storing delta = actual_size - default_size.
    tree: Vec<f64>,
    /// Sparse overrides for indices where actual_size != default_size.
    overrides: HashMap<usize, f64>,
}

impl DimensionIndex {
    /// Create a new dimension index of length `len` where every slot starts at `default_size`.
    pub fn new(len: usize, default_size: f64) -> Self {
        let safe_default = if default_size.is_finite() && default_size >= 0.0 {
            default_size
        } else {
            0.0
        };
        Self {
            len,
            default_size: safe_default,
            tree: vec![0.0; len + 1],
            overrides: HashMap::new(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn default_size(&self) -> f64 {
        self.default_size
    }

    /// O(1) lookup of the size of item `idx`. Returns `0.0` if out of bounds.
    #[inline]
    pub fn size_of(&self, idx: usize) -> f64 {
        if idx >= self.len {
            return 0.0;
        }
        self.overrides
            .get(&idx)
            .copied()
            .unwrap_or(self.default_size)
    }

    /// O(log N) point update setting item `idx` to `new_size` (clamped to `>= 0.0`).
    pub fn set_size(&mut self, idx: usize, new_size: f64) {
        if idx >= self.len {
            return;
        }
        let clamped = if new_size.is_finite() && new_size > 0.0 {
            new_size
        } else {
            0.0
        };
        let old = self.size_of(idx);
        let diff = clamped - old;
        if diff.abs() <= 1e-12 {
            return;
        }
        if (clamped - self.default_size).abs() <= 1e-12 {
            self.overrides.remove(&idx);
        } else {
            self.overrides.insert(idx, clamped);
        }
        let mut i = idx + 1;
        while i <= self.len {
            if let Some(slot) = self.tree.get_mut(i) {
                *slot += diff;
            }
            #[allow(clippy::manual_isolate_lowest_one)]
            {
                i += i & i.wrapping_neg();
            }
        }
    }

    /// O(log N) prefix sum of sizes for indices `0..idx`.
    /// When `idx >= len`, returns total size of all items.
    pub fn offset_of(&self, idx: usize) -> f64 {
        let clamped = idx.min(self.len);
        let mut delta_sum = 0.0;
        let mut i = clamped;
        while i > 0 {
            if let Some(&v) = self.tree.get(i) {
                delta_sum += v;
            }
            #[allow(clippy::manual_isolate_lowest_one)]
            {
                i -= i & i.wrapping_neg();
            }
        }
        ((clamped as f64) * self.default_size + delta_sum).max(0.0)
    }

    /// O(log N) total accumulated size across all `len` items.
    #[inline]
    pub fn total_size(&self) -> f64 {
        self.offset_of(self.len)
    }

    /// O(log N) range sum of sizes for `start..end`.
    #[inline]
    pub fn range_size(&self, start: usize, end: usize) -> f64 {
        if end <= start {
            return 0.0;
        }
        (self.offset_of(end) - self.offset_of(start)).max(0.0)
    }

    /// O(log N) binary lifting lookup returning the index covering coordinate `pos`.
    ///
    /// Finds the largest `idx < len` such that `offset_of(idx) <= pos` (skipping leading
    /// hidden/zero-size items at `pos`). Returns `0` if empty or `pos < 0.0`.
    pub fn index_at_offset(&self, pos: f64) -> usize {
        if self.len == 0 || !pos.is_finite() || pos < 0.0 {
            return 0;
        }
        let mut idx: usize = 0;
        let mut acc: f64 = 0.0;
        // Highest power of two <= self.len
        let mut bit = 1usize << (usize::BITS - 1 - self.len.leading_zeros());
        while bit > 0 {
            let next = idx + bit;
            if next <= self.len {
                let delta = self.tree.get(next).copied().unwrap_or(0.0);
                let block_sum = (bit as f64) * self.default_size + delta;
                if acc + block_sum <= pos + 1e-9 {
                    acc += block_sum;
                    idx = next;
                }
            }
            bit >>= 1;
        }
        if idx >= self.len { self.len - 1 } else { idx }
    }

    /// O(log N) viewport culling returning inclusive `(first_idx, last_idx)` intersecting
    /// `[start_pos, end_pos]`.
    pub fn visible_range(&self, start_pos: f64, end_pos: f64) -> Option<(usize, usize)> {
        if self.len == 0 || end_pos < start_pos {
            return None;
        }
        let s = start_pos.max(0.0);
        let e = end_pos.max(s);
        let first = self.index_at_offset(s);
        let last = self.index_at_offset(e);
        Some((first, last.max(first)))
    }
}

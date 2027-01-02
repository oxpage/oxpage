//! Core sparse workbook model, strict 3-representation cell records, styles, theme,
//! conditional formatting, page setup, and drawing anchors for XLSX.

use oxpage_chart::ChartModel;
use oxpage_model::Rgba;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum XlsxError {
    #[error("ZIP archive error: {0}")]
    Zip(String),
    #[error("XML parse error in {part}: {message}")]
    Xml { part: String, message: String },
    #[error("Missing required XLSX part: {0}")]
    MissingPart(String),
    #[error("Invalid workbook structure: {0}")]
    Invalid(String),
}

/// 0-based spreadsheet cell coordinate (`A1` = `CellCoord { row: 0, col: 0 }`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct CellCoord {
    pub row: u32,
    pub col: u32,
}

impl CellCoord {
    pub const fn new(row: u32, col: u32) -> Self {
        Self { row, col }
    }
}

/// Inclusive 0-based rectangular cell range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct CellRange {
    pub start: CellCoord,
    pub end: CellCoord,
}

impl CellRange {
    pub fn new(a: CellCoord, b: CellCoord) -> Self {
        Self {
            start: CellCoord::new(a.row.min(b.row), a.col.min(b.col)),
            end: CellCoord::new(a.row.max(b.row), a.col.max(b.col)),
        }
    }

    #[inline]
    pub fn contains(&self, c: CellCoord) -> bool {
        c.row >= self.start.row
            && c.row <= self.end.row
            && c.col >= self.start.col
            && c.col <= self.end.col
    }

    #[inline]
    pub fn width_cols(&self) -> u32 {
        self.end.col.saturating_sub(self.start.col) + 1
    }

    #[inline]
    pub fn height_rows(&self) -> u32 {
        self.end.row.saturating_sub(self.start.row) + 1
    }
}

/// Convert 0-based column index to Excel letters (`0` -> `"A"`, `25` -> `"Z"`, `26` -> `"AA"`).
pub fn col_to_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    loop {
        let rem = (col % 26) as u8;
        chars.push((b'A' + rem) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.reverse();
    chars.into_iter().collect()
}

/// Parse Excel column letters (`"A"` -> `0`, `"XFD"` -> `16383`).
pub fn letters_to_col(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    let mut acc: u32 = 0;
    for b in s.bytes() {
        let up = b.to_ascii_uppercase();
        if !up.is_ascii_uppercase() {
            return None;
        }
        acc = acc.checked_mul(26)?.checked_add(u32::from(up - b'A') + 1)?;
    }
    acc.checked_sub(1)
}

/// Parse a cell reference like `A1`, `$B$12`, `C$4`, `$D5` into `(coord, col_abs, row_abs)`.
pub fn parse_cell_ref(s: &str) -> Option<(CellCoord, bool, bool)> {
    let bytes = s.trim().as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut i = 0usize;
    let col_abs = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let col_start = i;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    if i == col_start {
        return None;
    }
    let col_str = std::str::from_utf8(&bytes[col_start..i]).ok()?;
    let col = letters_to_col(col_str)?;

    let row_abs = if bytes.get(i) == Some(&b'$') {
        i += 1;
        true
    } else {
        false
    };
    let row_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == row_start || i != bytes.len() {
        return None;
    }
    let row_str = std::str::from_utf8(&bytes[row_start..i]).ok()?;
    let row_1 = row_str.parse::<u32>().ok()?;
    if row_1 == 0 || row_1 > 1_048_576 || col >= 16_384 {
        return None;
    }
    Some((CellCoord::new(row_1 - 1, col), col_abs, row_abs))
}

/// Parse an A1 or A1:B10 range string (strip optional leading sheet prefix `Sheet1!`).
pub fn parse_range_ref(s: &str) -> Option<CellRange> {
    let trimmed = s.trim();
    let body = match trimmed.rsplit_once('!') {
        Some((_, r)) => r,
        None => trimmed,
    };
    if let Some((lhs, rhs)) = body.split_once(':') {
        let (c1, _, _) = parse_cell_ref(lhs)?;
        let (c2, _, _) = parse_cell_ref(rhs)?;
        Some(CellRange::new(c1, c2))
    } else {
        let (c, _, _) = parse_cell_ref(body)?;
        Some(CellRange::new(c, c))
    }
}

/// Format a 0-based coordinate back into an A1 string with optional `$` absolute markers.
pub fn format_cell_ref(coord: CellCoord, col_abs: bool, row_abs: bool) -> String {
    let mut out = String::new();
    if col_abs {
        out.push('$');
    }
    out.push_str(&col_to_letters(coord.col));
    if row_abs {
        out.push('$');
    }
    out.push_str(&(coord.row + 1).to_string());
    out
}

/// Color specification preserving theme + tint, indexed palette, or explicit RGBA.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorSpec {
    pub auto: bool,
    pub indexed: Option<u32>,
    pub rgb: Option<Rgba>,
    pub theme: Option<u32>,
    pub tint: f64,
}

/// Formatted rich-text run inside a shared string or inline string.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RichRun {
    pub text: String,
    pub font_name: Option<String>,
    pub font_size_pt: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub color: Option<ColorSpec>,
}

/// Raw cell value representation (representation #1 of 3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum CellRawValue {
    #[default]
    Empty,
    Number(f64),
    SharedString(usize),
    InlineString(String),
    RichText(Vec<RichRun>),
    Bool(bool),
    Error(String),
}

/// Kind of spreadsheet formula cell.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormulaKind {
    #[default]
    Normal,
    Shared {
        si: u32,
        master_ref: Option<CellRange>,
    },
    Array {
        range: Option<CellRange>,
    },
    DataTable,
}

/// Formula representation (representation #2 of 3).
/// `cached_value` is strictly `Option<CellRawValue>` — missing cache is NEVER defaulted to 0.0!
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FormulaCell {
    pub expr: String,
    pub kind: FormulaKind,
    pub cached_value: Option<CellRawValue>,
    pub evaluated_value: Option<CellRawValue>,
}

/// Sparse cell record separating raw value, formula (+ optional cache/eval), and formatted display text.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CellRecord {
    pub style_id: u32,
    pub raw_value: CellRawValue,
    pub formula: Option<FormulaCell>,
    pub display_text: String,
}

impl CellRecord {
    /// Return the best available resolved value for display or downstream evaluation:
    /// evaluated formula value -> cached formula value -> raw value.
    pub fn effective_value(&self) -> &CellRawValue {
        if let Some(ref f) = self.formula {
            if let Some(ref ev) = f.evaluated_value {
                return ev;
            }
            if let Some(ref cv) = f.cached_value {
                return cv;
            }
            return &CellRawValue::Empty;
        }
        &self.raw_value
    }

    pub fn is_effectively_empty(&self) -> bool {
        self.formula.is_none() && matches!(self.raw_value, CellRawValue::Empty)
    }
}

/// Maximum cells stored in a single SoA columnar chunk (~1.24 MiB per full chunk = ~19 B/cell).
pub const COMPACT_CHUNK_LEN: usize = 65_536;

pub const COMPACT_KIND_EMPTY: u8 = 0;
pub const COMPACT_KIND_NUMBER: u8 = 1;
pub const COMPACT_KIND_SHARED_STRING: u8 = 2;
pub const COMPACT_KIND_BOOL_FALSE: u8 = 3;
pub const COMPACT_KIND_BOOL_TRUE: u8 = 4;
pub const COMPACT_KIND_INLINE_STR: u8 = 5;

#[inline]
pub const fn pack_cell_key(row: u32, col: u16) -> u64 {
    ((row as u64) << 16) | (col as u64)
}

/// Columnar Structure-of-Arrays (SoA) chunk storing plain non-formula cells in ~19 bytes/cell:
/// `row: u32` (4B) + `col: u16` (2B) + `style_id: u32` (4B) + `kind: u8` (1B) + `payload: u64` (8B).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CompactChunk {
    pub rows: Vec<u32>,
    pub cols: Vec<u16>,
    pub style_ids: Vec<u32>,
    pub kinds: Vec<u8>,
    pub payloads: Vec<u64>,
    pub min_row: u32,
    pub max_row: u32,
    pub min_key: u64,
    pub max_key: u64,
}

impl CompactChunk {
    fn with_initial_capacity(cap: usize) -> Self {
        Self {
            rows: Vec::with_capacity(cap),
            cols: Vec::with_capacity(cap),
            style_ids: Vec::with_capacity(cap),
            kinds: Vec::with_capacity(cap),
            payloads: Vec::with_capacity(cap),
            min_row: u32::MAX,
            max_row: 0,
            min_key: u64::MAX,
            max_key: 0,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    #[inline]
    pub fn push(&mut self, row: u32, col: u16, style_id: u32, kind: u8, payload: u64) {
        let key = pack_cell_key(row, col);
        if self.rows.is_empty() {
            self.min_row = row;
            self.max_row = row;
            self.min_key = key;
            self.max_key = key;
        } else {
            if row < self.min_row {
                self.min_row = row;
            }
            if row > self.max_row {
                self.max_row = row;
            }
            if key < self.min_key {
                self.min_key = key;
            }
            if key > self.max_key {
                self.max_key = key;
            }
        }
        self.rows.push(row);
        self.cols.push(col);
        self.style_ids.push(style_id);
        self.kinds.push(kind);
        self.payloads.push(payload);
    }

    #[inline]
    pub fn raw_value_at(&self, idx: usize, inline_arena: &[u8]) -> CellRawValue {
        let kind = self.kinds.get(idx).copied().unwrap_or(COMPACT_KIND_EMPTY);
        let payload = self.payloads.get(idx).copied().unwrap_or(0);
        match kind {
            COMPACT_KIND_NUMBER => CellRawValue::Number(f64::from_bits(payload)),
            COMPACT_KIND_SHARED_STRING => CellRawValue::SharedString(payload as usize),
            COMPACT_KIND_BOOL_FALSE => CellRawValue::Bool(false),
            COMPACT_KIND_BOOL_TRUE => CellRawValue::Bool(true),
            COMPACT_KIND_INLINE_STR => {
                let off = (payload >> 32) as usize;
                let len = (payload & 0xFFFF_FFFF) as usize;
                let s = inline_arena
                    .get(off..off.saturating_add(len))
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .unwrap_or_default()
                    .to_string();
                CellRawValue::InlineString(s)
            }
            _ => CellRawValue::Empty,
        }
    }

    /// Approximate heap bytes allocated by this chunk's backing vectors.
    pub fn approx_heap_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<u32>()
            + self.cols.capacity() * std::mem::size_of::<u16>()
            + self.style_ids.capacity() * std::mem::size_of::<u32>()
            + self.kinds.capacity() * std::mem::size_of::<u8>()
            + self.payloads.capacity() * std::mem::size_of::<u64>()
    }
}

/// Chunked SoA storage for millions of plain non-formula cells (~95 MB for 5M cells)
/// plus a flat UTF-8 byte arena for `inlineStr` cells (zero per-cell `String` heap allocations).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactGrid {
    chunks: Vec<CompactChunk>,
    #[serde(default)]
    inline_arena: Vec<u8>,
    len: usize,
    sorted: bool,
    last_key: u64,
}

impl Default for CompactGrid {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            inline_arena: Vec::new(),
            len: 0,
            sorted: true,
            last_key: 0,
        }
    }
}

impl CompactGrid {
    pub fn push_inline_str(&mut self, row: u32, col: u16, style_id: u32, text: &str) -> bool {
        let off = self.inline_arena.len();
        let len = text.len();
        if off > u32::MAX as usize || len > u32::MAX as usize {
            return false;
        }
        self.inline_arena.extend_from_slice(text.as_bytes());
        let payload = ((off as u64) << 32) | (len as u64);
        self.push(row, col, style_id, COMPACT_KIND_INLINE_STR, payload);
        true
    }

    pub fn push(&mut self, row: u32, col: u16, style_id: u32, kind: u8, payload: u64) {
        let key = pack_cell_key(row, col);
        if self.len > 0 && key < self.last_key {
            self.sorted = false;
        }
        self.last_key = key;

        let need_new = self
            .chunks
            .last()
            .is_none_or(|ch| ch.len() >= COMPACT_CHUNK_LEN);
        if need_new {
            // Avoid large upfront allocation for tiny sheets; once at least one chunk is full,
            // preallocate exact chunk size to eliminate Vec doubling RSS spikes on 1M-row sheets.
            let cap = if self.chunks.is_empty() {
                256
            } else {
                COMPACT_CHUNK_LEN
            };
            self.chunks.push(CompactChunk::with_initial_capacity(cap));
        }
        if let Some(chunk) = self.chunks.last_mut() {
            chunk.push(row, col, style_id, kind, payload);
            self.len += 1;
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
    pub fn chunks(&self) -> &[CompactChunk] {
        &self.chunks
    }

    #[inline]
    pub fn inline_arena(&self) -> &[u8] {
        &self.inline_arena
    }

    pub fn approx_heap_bytes(&self) -> usize {
        self.chunks
            .iter()
            .map(CompactChunk::approx_heap_bytes)
            .sum::<usize>()
            + self.inline_arena.capacity()
    }

    /// Ensure chunks are globally sorted by `(row, col)` for O(log N) binary search lookups.
    pub fn ensure_sorted(&mut self) {
        if self.sorted || self.len <= 1 {
            self.sorted = true;
            return;
        }
        let mut flat: Vec<(u64, u32, u8, u64)> = Vec::with_capacity(self.len);
        for ch in self.chunks.drain(..) {
            for i in 0..ch.len() {
                let key = pack_cell_key(ch.rows[i], ch.cols[i]);
                flat.push((key, ch.style_ids[i], ch.kinds[i], ch.payloads[i]));
            }
        }
        flat.sort_by_key(|&(k, _, _, _)| k);
        self.len = 0;
        self.sorted = true;
        self.last_key = 0;
        for (key, style_id, kind, payload) in flat {
            let row = (key >> 16) as u32;
            let col = (key & 0xFFFF) as u16;
            self.push(row, col, style_id, kind, payload);
        }
    }

    /// O(log N) lookup when sorted (fallback scan if unsorted).
    pub fn get(&self, row: u32, col: u32) -> Option<(u32, CellRawValue)> {
        if self.chunks.is_empty() || col > u32::from(u16::MAX) {
            return None;
        }
        let col16 = col as u16;
        let key = pack_cell_key(row, col16);
        if self.sorted {
            let ch_idx = self.chunks.partition_point(|ch| ch.max_key < key);
            let ch = self.chunks.get(ch_idx)?;
            if key < ch.min_key {
                return None;
            }
            let n = ch.len();
            let mut lo = 0usize;
            let mut hi = n;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let mk = pack_cell_key(ch.rows[mid], ch.cols[mid]);
                if mk < key {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if lo < n && pack_cell_key(ch.rows[lo], ch.cols[lo]) == key {
                // Last write wins if duplicate keys exist
                let mut best = lo;
                while best + 1 < n && pack_cell_key(ch.rows[best + 1], ch.cols[best + 1]) == key {
                    best += 1;
                }
                return Some((
                    ch.style_ids[best],
                    ch.raw_value_at(best, &self.inline_arena),
                ));
            }
            None
        } else {
            for ch in self.chunks.iter().rev() {
                if row < ch.min_row || row > ch.max_row {
                    continue;
                }
                for i in (0..ch.len()).rev() {
                    if ch.rows[i] == row && ch.cols[i] == col16 {
                        return Some((ch.style_ids[i], ch.raw_value_at(i, &self.inline_arena)));
                    }
                }
            }
            None
        }
    }

    pub fn for_each_in_range<F>(&self, r0: u32, r1: u32, c0: u32, c1: u32, mut f: F)
    where
        F: FnMut(CellCoord, u32, CellRawValue),
    {
        if self.chunks.is_empty() || r0 > r1 || c0 > c1 {
            return;
        }
        if self.sorted {
            let mut ch_idx = self.chunks.partition_point(|ch| ch.max_row < r0);
            while let Some(ch) = self.chunks.get(ch_idx) {
                if ch.min_row > r1 {
                    break;
                }
                let start = ch.rows.partition_point(|&r| r < r0);
                for i in start..ch.len() {
                    let r = ch.rows[i];
                    if r > r1 {
                        break;
                    }
                    let c = u32::from(ch.cols[i]);
                    if c >= c0 && c <= c1 {
                        f(
                            CellCoord::new(r, c),
                            ch.style_ids[i],
                            ch.raw_value_at(i, &self.inline_arena),
                        );
                    }
                }
                ch_idx += 1;
            }
        } else {
            for ch in &self.chunks {
                if ch.max_row < r0 || ch.min_row > r1 {
                    continue;
                }
                for i in 0..ch.len() {
                    let r = ch.rows[i];
                    let c = u32::from(ch.cols[i]);
                    if r >= r0 && r <= r1 && c >= c0 && c <= c1 {
                        f(
                            CellCoord::new(r, c),
                            ch.style_ids[i],
                            ch.raw_value_at(i, &self.inline_arena),
                        );
                    }
                }
            }
        }
    }

    pub fn for_each_all<F>(&self, mut f: F)
    where
        F: FnMut(CellCoord, u32, CellRawValue),
    {
        for ch in &self.chunks {
            for i in 0..ch.len() {
                f(
                    CellCoord::new(ch.rows[i], u32::from(ch.cols[i])),
                    ch.style_ids[i],
                    ch.raw_value_at(i, &self.inline_arena),
                );
            }
        }
    }

    fn clear(&mut self) {
        self.chunks.clear();
        self.chunks.shrink_to_fit();
        self.inline_arena.clear();
        self.inline_arena.shrink_to_fit();
        self.len = 0;
        self.sorted = true;
        self.last_key = 0;
    }
}

/// Unified read-only view over either a rich `CellRecord` or a compact SoA cell.
#[derive(Debug, Clone)]
pub enum CellView<'a> {
    Record(&'a CellRecord),
    Compact {
        style_id: u32,
        raw_value: CellRawValue,
    },
}

impl<'a> CellView<'a> {
    #[inline]
    pub fn style_id(&self) -> u32 {
        match self {
            Self::Record(rec) => rec.style_id,
            Self::Compact { style_id, .. } => *style_id,
        }
    }

    #[inline]
    pub fn effective_value(&self) -> &CellRawValue {
        match self {
            Self::Record(rec) => rec.effective_value(),
            Self::Compact { raw_value, .. } => raw_value,
        }
    }

    #[inline]
    pub fn formula(&self) -> Option<&'a FormulaCell> {
        match self {
            Self::Record(rec) => rec.formula.as_ref(),
            Self::Compact { .. } => None,
        }
    }

    #[inline]
    pub fn display_text_cached(&self) -> Option<&'a str> {
        match self {
            Self::Record(rec) if !rec.display_text.is_empty() => Some(rec.display_text.as_str()),
            _ => None,
        }
    }

    #[inline]
    pub fn is_effectively_empty(&self) -> bool {
        match self {
            Self::Record(rec) => rec.is_effectively_empty(),
            Self::Compact { raw_value, .. } => matches!(raw_value, CellRawValue::Empty),
        }
    }
}

/// Hybrid sparse grid combining:
/// 1. Compact columnar SoA chunks (`CompactGrid`, ~19 B/cell) for plain non-formula cells on large sheets;
/// 2. Row-bucketed `BTreeMap` side-table (`rows`) for formula, inline-string, rich-text, and small-sheet cells.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SparseGrid {
    rows: BTreeMap<u32, BTreeMap<u32, CellRecord>>,
    #[serde(default)]
    compact: CompactGrid,
    cell_count: usize,
    max_row_seen: u32,
    max_col_seen: u32,
}

impl SparseGrid {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, row: u32, col: u32, record: CellRecord) {
        let already_in_compact = !self.compact.is_empty() && self.compact.get(row, col).is_some();
        let row_map = self.rows.entry(row).or_default();
        if row_map.insert(col, record).is_none() && !already_in_compact {
            self.cell_count += 1;
        }
        if row > self.max_row_seen {
            self.max_row_seen = row;
        }
        if col > self.max_col_seen {
            self.max_col_seen = col;
        }
    }

    /// Insert a plain non-formula cell directly into columnar SoA storage (~19 bytes/cell,
    /// zero `CellRecord` or `display_text: String` heap allocations).
    /// Non-plain values (`InlineString`, `RichText`, `Error`) automatically fall back to `insert`.
    pub fn insert_compact(&mut self, row: u32, col: u32, style_id: u32, raw: CellRawValue) {
        if col <= u32::from(u16::MAX) {
            let encoded = match raw {
                CellRawValue::Empty => Some((COMPACT_KIND_EMPTY, 0u64)),
                CellRawValue::Number(n) => Some((COMPACT_KIND_NUMBER, n.to_bits())),
                CellRawValue::SharedString(idx) => Some((COMPACT_KIND_SHARED_STRING, idx as u64)),
                CellRawValue::Bool(b) => Some((
                    if b {
                        COMPACT_KIND_BOOL_TRUE
                    } else {
                        COMPACT_KIND_BOOL_FALSE
                    },
                    0u64,
                )),
                CellRawValue::InlineString(s) => {
                    if self.compact.push_inline_str(row, col as u16, style_id, &s) {
                        self.cell_count += 1;
                        if row > self.max_row_seen {
                            self.max_row_seen = row;
                        }
                        if col > self.max_col_seen {
                            self.max_col_seen = col;
                        }
                        return;
                    }
                    self.insert(
                        row,
                        col,
                        CellRecord {
                            style_id,
                            raw_value: CellRawValue::InlineString(s),
                            formula: None,
                            display_text: String::new(),
                        },
                    );
                    return;
                }
                other => {
                    self.insert(
                        row,
                        col,
                        CellRecord {
                            style_id,
                            raw_value: other,
                            formula: None,
                            display_text: String::new(),
                        },
                    );
                    return;
                }
            };
            if let Some((kind, payload)) = encoded {
                self.compact.push(row, col as u16, style_id, kind, payload);
                self.cell_count += 1;
                if row > self.max_row_seen {
                    self.max_row_seen = row;
                }
                if col > self.max_col_seen {
                    self.max_col_seen = col;
                }
                return;
            }
        }
        self.insert(
            row,
            col,
            CellRecord {
                style_id,
                raw_value: raw,
                formula: None,
                display_text: String::new(),
            },
        );
    }

    /// Finalize compact storage ordering after streaming ingestion so lookups are guaranteed O(log N).
    pub fn finalize_compact(&mut self) {
        self.compact.ensure_sorted();
    }

    /// Promote all compact SoA cells into `self.rows` (used for small/medium sheets `<= 50_000` cells
    /// so formula evaluators and legacy `get()` callers see every cell transparently).
    pub fn materialize_compact_to_rows(&mut self) {
        if self.compact.is_empty() {
            return;
        }
        let arena = self.compact.inline_arena();
        for ch in self.compact.chunks() {
            for i in 0..ch.len() {
                let row = ch.rows[i];
                let col = u32::from(ch.cols[i]);
                let style_id = ch.style_ids[i];
                let raw_value = ch.raw_value_at(i, arena);
                let row_map = self.rows.entry(row).or_default();
                row_map.entry(col).or_insert(CellRecord {
                    style_id,
                    raw_value,
                    formula: None,
                    display_text: String::new(),
                });
            }
        }
        self.compact.clear();
        self.cell_count = self.rows.values().map(BTreeMap::len).sum();
    }

    pub fn remove(&mut self, row: u32, col: u32) -> Option<CellRecord> {
        let removed = self.rows.get_mut(&row).and_then(|r| r.remove(&col));
        if removed.is_some() {
            self.cell_count = self.cell_count.saturating_sub(1);
            if self.rows.get(&row).is_some_and(BTreeMap::is_empty) {
                self.rows.remove(&row);
            }
        }
        removed
    }

    #[inline]
    pub fn get(&self, row: u32, col: u32) -> Option<&CellRecord> {
        self.rows.get(&row).and_then(|r| r.get(&col))
    }

    #[inline]
    pub fn get_mut(&mut self, row: u32, col: u32) -> Option<&mut CellRecord> {
        self.rows.get_mut(&row).and_then(|r| r.get_mut(&col))
    }

    /// Fast unified lookup across rich side-table and compact SoA storage.
    #[inline]
    pub fn get_val_fast(&self, row: u32, col: u32) -> Option<CellView<'_>> {
        if let Some(rec) = self.rows.get(&row).and_then(|r| r.get(&col)) {
            return Some(CellView::Record(rec));
        }
        self.compact
            .get(row, col)
            .map(|(style_id, raw_value)| CellView::Compact {
                style_id,
                raw_value,
            })
    }

    /// Fast lookup of a cell's style_id (returns `0` if absent).
    #[inline]
    pub fn get_style_id(&self, row: u32, col: u32) -> u32 {
        if let Some(rec) = self.rows.get(&row).and_then(|r| r.get(&col)) {
            return rec.style_id;
        }
        self.compact.get(row, col).map_or(0, |(sid, _)| sid)
    }

    /// Visit all cells (compact + rich) within inclusive `[r0..=r1, c0..=c1]`.
    pub fn for_each_in_range<F>(&self, r0: u32, r1: u32, c0: u32, c1: u32, mut f: F)
    where
        F: FnMut(CellCoord, CellView<'_>),
    {
        if r0 > r1 || c0 > c1 {
            return;
        }
        if !self.compact.is_empty() {
            self.compact
                .for_each_in_range(r0, r1, c0, c1, |coord, style_id, raw_value| {
                    // Rich side-table overrides compact entry at the same coordinate
                    if self
                        .rows
                        .get(&coord.row)
                        .is_some_and(|m| m.contains_key(&coord.col))
                    {
                        return;
                    }
                    f(
                        coord,
                        CellView::Compact {
                            style_id,
                            raw_value,
                        },
                    );
                });
        }
        for (&r, cols) in self.rows.range(r0..=r1) {
            for (&c, rec) in cols.range(c0..=c1) {
                f(CellCoord::new(r, c), CellView::Record(rec));
            }
        }
    }

    /// Visit every cell across compact SoA chunks and the rich side-table.
    pub fn for_each_all<F>(&self, mut f: F)
    where
        F: FnMut(CellCoord, CellView<'_>),
    {
        if !self.compact.is_empty() {
            self.compact.for_each_all(|coord, style_id, raw_value| {
                if self
                    .rows
                    .get(&coord.row)
                    .is_some_and(|m| m.contains_key(&coord.col))
                {
                    return;
                }
                f(
                    coord,
                    CellView::Compact {
                        style_id,
                        raw_value,
                    },
                );
            });
        }
        for (&r, cols) in &self.rows {
            for (&c, rec) in cols {
                f(CellCoord::new(r, c), CellView::Record(rec));
            }
        }
    }

    #[inline]
    pub fn compact_chunks(&self) -> &[CompactChunk] {
        self.compact.chunks()
    }

    #[inline]
    pub fn compact_len(&self) -> usize {
        self.compact.len()
    }

    pub fn compact_inline_arena(&self) -> &[u8] {
        self.compact.inline_arena()
    }

    #[inline]
    pub fn compact_heap_bytes(&self) -> usize {
        self.compact.approx_heap_bytes()
    }

    #[inline]
    pub fn row(&self, row: u32) -> Option<&BTreeMap<u32, CellRecord>> {
        self.rows.get(&row)
    }

    pub fn rows_range(
        &self,
        r0: u32,
        r1: u32,
    ) -> std::collections::btree_map::Range<'_, u32, BTreeMap<u32, CellRecord>> {
        self.rows.range(r0..=r1)
    }

    pub fn rows_iter(&self) -> impl Iterator<Item = (&u32, &BTreeMap<u32, CellRecord>)> {
        self.rows.iter()
    }

    pub fn rows_iter_mut(
        &mut self,
    ) -> impl Iterator<Item = (&u32, &mut BTreeMap<u32, CellRecord>)> {
        self.rows.iter_mut()
    }

    pub fn iter(&self) -> impl Iterator<Item = (CellCoord, &CellRecord)> {
        self.rows.iter().flat_map(|(&r, cols)| {
            cols.iter()
                .map(move |(&c, rec)| (CellCoord::new(r, c), rec))
        })
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.cell_count
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cell_count == 0
    }

    #[inline]
    pub fn max_row(&self) -> u32 {
        self.max_row_seen
    }

    #[inline]
    pub fn max_col(&self) -> u32 {
        self.max_col_seen
    }
}

/// Shared string table item preserving both plain text and optional rich runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SharedStringItem {
    pub plain: String,
    pub rich: Option<Vec<RichRun>>,
}

/// Theme colors (SpreadsheetML slot order: lt1, dk1, lt2, dk2, accent1..6, hlink, folHlink) + theme fonts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePalette {
    pub colors: Vec<Rgba>,
    pub major_latin: Option<String>,
    pub major_ea: Option<String>,
    pub minor_latin: Option<String>,
    pub minor_ea: Option<String>,
}

impl Default for ThemePalette {
    fn default() -> Self {
        // Default Office 2013+ theme colors
        Self {
            colors: vec![
                Rgba::rgb(0xFF, 0xFF, 0xFF), // 0: lt1
                Rgba::rgb(0x00, 0x00, 0x00), // 1: dk1
                Rgba::rgb(0xE7, 0xE6, 0xE6), // 2: lt2
                Rgba::rgb(0x44, 0x54, 0x6A), // 3: dk2
                Rgba::rgb(0x44, 0x72, 0xC4), // 4: accent1
                Rgba::rgb(0xED, 0x7D, 0x31), // 5: accent2
                Rgba::rgb(0xA5, 0xA5, 0xA5), // 6: accent3
                Rgba::rgb(0xFF, 0xC0, 0x00), // 7: accent4
                Rgba::rgb(0x5B, 0x9B, 0xD5), // 8: accent5
                Rgba::rgb(0x70, 0xAD, 0x47), // 9: accent6
                Rgba::rgb(0x05, 0x63, 0xC1), // 10: hlink
                Rgba::rgb(0x95, 0x4F, 0x72), // 11: folHlink
            ],
            major_latin: Some("Calibri Light".to_string()),
            major_ea: Some("DengXian Light".to_string()),
            minor_latin: Some("Calibri".to_string()),
            minor_ea: Some("DengXian".to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FontDef {
    pub name: String,
    pub size_pt: f64,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Option<ColorSpec>,
    pub scheme: Option<String>,
    pub vert_align: Option<String>,
}

impl Default for FontDef {
    fn default() -> Self {
        Self {
            name: "Calibri".to_string(),
            size_pt: 11.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color: None,
            scheme: None,
            vert_align: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub enum FillDef {
    #[default]
    None,
    Pattern {
        pattern_type: String,
        fg: Option<ColorSpec>,
        bg: Option<ColorSpec>,
    },
    Gradient {
        degree: f64,
        kind: String,
        stops: Vec<(f64, ColorSpec)>,
    },
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum BorderStyleKind {
    #[default]
    None,
    Hair,
    Dotted,
    DashDotDot,
    DashDot,
    Dashed,
    Thin,
    MediumDashDotDot,
    SlantDashDot,
    MediumDashDot,
    MediumDashed,
    Medium,
    Thick,
    Double,
}

impl BorderStyleKind {
    pub fn from_ooxml(s: &str) -> Self {
        match s {
            "hair" => Self::Hair,
            "dotted" => Self::Dotted,
            "dashDotDot" => Self::DashDotDot,
            "dashDot" => Self::DashDot,
            "dashed" => Self::Dashed,
            "thin" => Self::Thin,
            "mediumDashDotDot" => Self::MediumDashDotDot,
            "slantDashDot" => Self::SlantDashDot,
            "mediumDashDot" => Self::MediumDashDot,
            "mediumDashed" => Self::MediumDashed,
            "medium" => Self::Medium,
            "thick" => Self::Thick,
            "double" => Self::Double,
            _ => Self::None,
        }
    }

    /// Strict conflict-resolution precedence rank (`none` lowest -> `double` highest).
    #[inline]
    pub const fn priority(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Hair => 1,
            Self::Dotted => 2,
            Self::DashDotDot => 3,
            Self::DashDot => 4,
            Self::Dashed => 5,
            Self::Thin => 6,
            Self::MediumDashDotDot => 7,
            Self::SlantDashDot => 8,
            Self::MediumDashDot => 9,
            Self::MediumDashed => 10,
            Self::Medium => 11,
            Self::Thick => 12,
            Self::Double => 13,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BorderSide {
    pub style: BorderStyleKind,
    pub color: Option<ColorSpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BorderDef {
    pub left: BorderSide,
    pub right: BorderSide,
    pub top: BorderSide,
    pub bottom: BorderSide,
    pub diagonal: BorderSide,
    pub diagonal_up: bool,
    pub diagonal_down: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HorizontalAlign {
    #[default]
    General,
    Left,
    Center,
    Right,
    Fill,
    Justify,
    CenterContinuous,
    Distributed,
}

impl HorizontalAlign {
    pub fn from_ooxml(s: &str) -> Self {
        match s {
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "fill" => Self::Fill,
            "justify" => Self::Justify,
            "centerContinuous" => Self::CenterContinuous,
            "distributed" => Self::Distributed,
            _ => Self::General,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerticalAlign {
    Top,
    Center,
    #[default]
    Bottom,
    Justify,
    Distributed,
}

impl VerticalAlign {
    pub fn from_ooxml(s: &str) -> Self {
        match s {
            "top" => Self::Top,
            "center" => Self::Center,
            "justify" => Self::Justify,
            "distributed" => Self::Distributed,
            _ => Self::Bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignmentDef {
    pub horizontal: HorizontalAlign,
    pub vertical: VerticalAlign,
    pub wrap_text: bool,
    pub shrink_to_fit: bool,
    pub indent: u32,
    /// OOXML textRotation: 0..=90 (CCW deg), 91..=180 (CW deg = 90 - val -> -1..=-90), 255 (vertical stacked).
    pub text_rotation: i16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CellXf {
    pub num_fmt_id: u32,
    pub font_id: u32,
    pub fill_id: u32,
    pub border_id: u32,
    pub xf_id: Option<u32>,
    pub alignment: Option<AlignmentDef>,
    pub apply_number_format: Option<bool>,
    pub apply_font: Option<bool>,
    pub apply_fill: Option<bool>,
    pub apply_border: Option<bool>,
    pub apply_alignment: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CellStyleNamed {
    pub name: String,
    pub xf_id: u32,
    pub builtin_id: Option<u32>,
}

/// Differential formatting record (`<dxf>`) used by conditional formatting.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DxfRecord {
    pub font: Option<FontDef>,
    pub fill: Option<FillDef>,
    pub border: Option<BorderDef>,
    pub num_fmt: Option<(u32, String)>,
    pub alignment: Option<AlignmentDef>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StyleSheet {
    pub num_fmts: HashMap<u32, String>,
    pub fonts: Vec<FontDef>,
    pub fills: Vec<FillDef>,
    pub borders: Vec<BorderDef>,
    pub cell_style_xfs: Vec<CellXf>,
    pub cell_xfs: Vec<CellXf>,
    pub cell_styles: Vec<CellStyleNamed>,
    pub dxfs: Vec<DxfRecord>,
    pub indexed_colors: Vec<Rgba>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CfvoSpec {
    pub kind: String,
    pub val: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum CfRuleType {
    CellIs {
        operator: String,
        formulas: Vec<String>,
    },
    DuplicateValues,
    UniqueValues,
    Top10 {
        rank: u32,
        percent: bool,
        bottom: bool,
    },
    AboveAverage {
        above: bool,
        equal_average: bool,
        std_dev: Option<i32>,
    },
    DataBar {
        color: Option<ColorSpec>,
        points: Vec<CfvoSpec>,
        show_value: bool,
    },
    ColorScale {
        points: Vec<CfvoSpec>,
        colors: Vec<ColorSpec>,
    },
    IconSet {
        icon_set: String,
        show_value: bool,
        reverse: bool,
        points: Vec<CfvoSpec>,
    },
    Expression {
        formula: String,
    },
    ContainsText {
        text: String,
    },
    ContainsBlanks,
    NotContainsBlanks,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfRule {
    pub rule_type: CfRuleType,
    pub priority: i32,
    pub stop_if_true: bool,
    pub dxf_id: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConditionalFormatting {
    pub sqref: Vec<CellRange>,
    pub rules: Vec<CfRule>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetState {
    #[default]
    Visible,
    Hidden,
    VeryHidden,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneState {
    #[default]
    Split,
    Frozen,
    FrozenSplit,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SheetPane {
    pub x_split: f64,
    pub y_split: f64,
    pub top_left_cell: Option<CellCoord>,
    pub active_pane: Option<String>,
    pub state: PaneState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetView {
    pub show_grid_lines: bool,
    pub show_row_col_headers: bool,
    pub zoom_scale: u32,
    pub pane: Option<SheetPane>,
}

impl Default for SheetView {
    fn default() -> Self {
        Self {
            show_grid_lines: true,
            show_row_col_headers: true,
            zoom_scale: 100,
            pane: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetFormatPr {
    pub default_row_height: f64,
    pub custom_height: bool,
    pub default_col_width: Option<f64>,
    pub base_col_width: u32,
}

impl Default for SheetFormatPr {
    fn default() -> Self {
        Self {
            default_row_height: 15.0,
            custom_height: false,
            default_col_width: None,
            base_col_width: 8,
        }
    }
}

/// 0-based inclusive column definition (`min..=max`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ColDef {
    pub min: u32,
    pub max: u32,
    pub width: Option<f64>,
    pub hidden: bool,
    pub custom_width: bool,
    pub style: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RowMeta {
    pub height_pt: Option<f64>,
    pub custom_height: bool,
    pub hidden: bool,
    pub style: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Hyperlink {
    pub range: CellRange,
    pub target: Option<String>,
    pub location: Option<String>,
    pub display: Option<String>,
}

/// Page margins in inches (OOXML SpreadsheetML §18.3.1.62).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct PageMargins {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub header: f64,
    pub footer: f64,
}

impl Default for PageMargins {
    fn default() -> Self {
        Self {
            left: 0.7,
            right: 0.7,
            top: 0.75,
            bottom: 0.75,
            header: 0.3,
            footer: 0.3,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageOrientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageOrder {
    #[default]
    DownThenOver,
    OverThenDown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSetup {
    pub paper_size: u32,
    pub orientation: PageOrientation,
    pub scale: u32,
    pub fit_to_width: Option<u32>,
    pub fit_to_height: Option<u32>,
    pub fit_to_page: bool,
    pub page_order: PageOrder,
    pub first_page_number: Option<u32>,
    pub use_first_page_number: bool,
}

impl Default for PageSetup {
    fn default() -> Self {
        Self {
            paper_size: 9, // A4 default if unspecified; standard Excel is 1 (Letter) or 9 (A4)
            orientation: PageOrientation::Portrait,
            scale: 100,
            fit_to_width: None,
            fit_to_height: None,
            fit_to_page: false,
            page_order: PageOrder::DownThenOver,
            first_page_number: None,
            use_first_page_number: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PrintOptions {
    pub grid_lines: bool,
    pub headings: bool,
    pub horizontal_centered: bool,
    pub vertical_centered: bool,
}

/// Manual or automatic page break before 0-based row/column index `id`.
/// Note: in OOXML `<brk id="N"/>` breaks *after* 1-based row/col N, which is *before* 0-based index N.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageBreak {
    pub id: u32,
    pub min: u32,
    pub max: u32,
    pub manual: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeaderFooter {
    pub odd_header: Option<String>,
    pub odd_footer: Option<String>,
    pub even_header: Option<String>,
    pub even_footer: Option<String>,
    pub first_header: Option<String>,
    pub first_footer: Option<String>,
    pub different_odd_even: bool,
    pub different_first: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DrawingAnchor {
    TwoCell {
        from_col: u32,
        from_col_off_emu: i64,
        from_row: u32,
        from_row_off_emu: i64,
        to_col: u32,
        to_col_off_emu: i64,
        to_row: u32,
        to_row_off_emu: i64,
    },
    OneCell {
        from_col: u32,
        from_col_off_emu: i64,
        from_row: u32,
        from_row_off_emu: i64,
        cx_emu: i64,
        cy_emu: i64,
    },
    Absolute {
        x_emu: i64,
        y_emu: i64,
        cx_emu: i64,
        cy_emu: i64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DrawingObjectKind {
    Picture {
        media_key: String,
        name: String,
    },
    Chart {
        chart: ChartModel,
        name: String,
    },
    Shape {
        name: String,
        text: Option<String>,
        fill: Option<Rgba>,
        stroke: Option<Rgba>,
        #[serde(default)]
        prst_geom: Option<String>,
        #[serde(default)]
        av_guides: Vec<(String, i64)>,
        #[serde(default)]
        stroke_width_pt: f64,
        #[serde(default)]
        head_end: Option<String>,
        #[serde(default)]
        tail_end: Option<String>,
        #[serde(default)]
        rot_deg: f64,
        #[serde(default)]
        flip_h: bool,
        #[serde(default)]
        flip_v: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DrawingObject {
    pub anchor: DrawingAnchor,
    pub kind: DrawingObjectKind,
}

/// Visual style flags parsed from `<tableStyleInfo>` inside `xl/tables/table*.xml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableStyleInfo {
    pub name: String,
    pub show_first_column: bool,
    pub show_last_column: bool,
    pub show_row_stripes: bool,
    pub show_column_stripes: bool,
}

/// Structured Excel Table metadata parsed from `xl/tables/table*.xml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorksheetTable {
    pub name: String,
    pub display_name: String,
    pub range: CellRange,
    pub header_row_count: u32,
    pub totals_row_count: u32,
    pub columns: Vec<String>,
    /// Optional `<calculatedColumnFormula>` expressions keyed by 0-based column offset within `columns`.
    #[serde(default)]
    pub calculated_column_formulas: HashMap<usize, String>,
    pub style_info: Option<TableStyleInfo>,
}

/// Cached PivotTable visual metadata parsed from `xl/pivotTables/pivotTable*.xml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PivotTableView {
    pub name: String,
    pub location: CellRange,
    pub first_header_row: u32,
    pub first_data_row: u32,
    pub first_data_col: u32,
    pub style_name: String,
    pub show_row_headers: bool,
    pub show_col_headers: bool,
    pub show_row_stripes: bool,
    pub show_col_stripes: bool,
    #[serde(default)]
    pub show_last_column: bool,
    /// 0-based row offsets from `first_data_row` marked as subtotal rows in `<rowItems>`.
    #[serde(default)]
    pub subtotal_row_offsets: Vec<u32>,
    /// 0-based row offsets from `first_data_row` marked as grand total rows (`t="grand"`) in `<rowItems>`.
    #[serde(default)]
    pub grand_total_row_offsets: Vec<u32>,
    /// 0-based col offsets from `first_data_col` marked as subtotal columns in `<colItems>`.
    #[serde(default)]
    pub subtotal_col_offsets: Vec<u32>,
    /// 0-based col offsets from `first_data_col` marked as grand total columns (`t="grand"`) in `<colItems>`.
    #[serde(default)]
    pub grand_total_col_offsets: Vec<u32>,
}

/// Excel Sparkline chart type (`x14:sparklineGroup/@type`, MS-XLSX §2.7.29).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SparklineKind {
    #[default]
    Line,
    Column,
    Stacked,
}

/// How empty cells are displayed in a sparkline (`x14:sparklineGroup/@displayEmptyCellsAs`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SparklineEmptyCells {
    #[default]
    Gap,
    Zero,
    Span,
}

/// Axis min/max scaling mode (`x14:sparklineGroup/@minAxisType` / `@maxAxisType`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SparklineAxisType {
    #[default]
    Individual,
    Group,
    Custom,
}

/// A single sparkline mapping a data range formula (`<xm:f>`) to a target cell (`<xm:sqref>`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SparklineItem {
    pub formula_range: String,
    pub target_cell: CellCoord,
}

/// Group of sparklines sharing visual style & axis settings (`<x14:sparklineGroup>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SparklineGroup {
    pub kind: SparklineKind,
    pub line_weight_pt: f64,
    pub display_empty_cells_as: SparklineEmptyCells,
    pub markers: bool,
    pub high_point: bool,
    pub low_point: bool,
    pub negative_points: bool,
    pub first_point: bool,
    pub last_point: bool,
    pub display_x_axis: bool,
    pub display_hidden: bool,
    pub right_to_left: bool,
    pub min_axis_type: SparklineAxisType,
    pub max_axis_type: SparklineAxisType,
    pub manual_min: Option<f64>,
    pub manual_max: Option<f64>,
    pub color_series: Option<ColorSpec>,
    pub color_negative: Option<ColorSpec>,
    pub color_axis: Option<ColorSpec>,
    pub color_markers: Option<ColorSpec>,
    pub color_first: Option<ColorSpec>,
    pub color_last: Option<ColorSpec>,
    pub color_high: Option<ColorSpec>,
    pub color_low: Option<ColorSpec>,
    pub sparklines: Vec<SparklineItem>,
}

impl Default for SparklineGroup {
    fn default() -> Self {
        Self {
            kind: SparklineKind::Line,
            line_weight_pt: 0.75,
            display_empty_cells_as: SparklineEmptyCells::Gap,
            markers: false,
            high_point: false,
            low_point: false,
            negative_points: false,
            first_point: false,
            last_point: false,
            display_x_axis: false,
            display_hidden: false,
            right_to_left: false,
            min_axis_type: SparklineAxisType::Individual,
            max_axis_type: SparklineAxisType::Individual,
            manual_min: None,
            manual_max: None,
            color_series: None,
            color_negative: None,
            color_axis: None,
            color_markers: None,
            color_first: None,
            color_last: None,
            color_high: None,
            color_low: None,
            sparklines: Vec::new(),
        }
    }
}

/// Thread-safe interior-mutable cache for a worksheet's `SheetGridLayout` (Fenwick Tree
/// `DimensionIndex`), enabling `< 1 ms` repeated scrolling and random jumps on 1M-row sheets
/// even when callers pass `&Workbook`.
#[derive(Default)]
pub struct CachedGridLayout {
    inner: Mutex<Option<Arc<crate::layout::SheetGridLayout>>>,
}

impl std::fmt::Debug for CachedGridLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached = self.inner.lock().ok().is_some_and(|g| g.is_some());
        f.debug_struct("CachedGridLayout")
            .field("populated", &cached)
            .finish()
    }
}

impl Clone for CachedGridLayout {
    fn clone(&self) -> Self {
        let cloned = self.inner.lock().ok().and_then(|g| g.clone());
        Self {
            inner: Mutex::new(cloned),
        }
    }
}

impl CachedGridLayout {
    pub fn get(&self) -> Option<Arc<crate::layout::SheetGridLayout>> {
        self.inner.lock().ok().and_then(|g| g.clone())
    }

    pub fn set(&self, grid: Arc<crate::layout::SheetGridLayout>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = Some(grid);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = None;
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Worksheet {
    pub name: String,
    pub sheet_id: u32,
    pub state: SheetState,
    pub dimension: Option<CellRange>,
    pub view: SheetView,
    pub format_pr: SheetFormatPr,
    pub cols: Vec<ColDef>,
    pub row_meta: BTreeMap<u32, RowMeta>,
    pub cells: SparseGrid,
    pub merge_cells: Vec<CellRange>,
    pub auto_filter: Option<CellRange>,
    pub conditional_formatting: Vec<ConditionalFormatting>,
    pub hyperlinks: Vec<Hyperlink>,
    pub page_margins: PageMargins,
    pub page_setup: PageSetup,
    pub print_options: PrintOptions,
    pub row_breaks: Vec<PageBreak>,
    pub col_breaks: Vec<PageBreak>,
    pub header_footer: HeaderFooter,
    pub drawings: Vec<DrawingObject>,
    pub shared_formulas: HashMap<u32, (CellCoord, String)>,
    #[serde(default)]
    pub tables: Vec<WorksheetTable>,
    #[serde(default)]
    pub pivot_tables: Vec<PivotTableView>,
    #[serde(default)]
    pub sparkline_groups: Vec<SparklineGroup>,
    #[serde(skip)]
    pub comments: HashMap<(u32, u32), String>,
    /// Tracks dynamic-array spill target coordinates owned by each origin formula cell `(row, col)`.
    #[serde(skip)]
    pub spill_owners: HashMap<(u32, u32), Vec<(u32, u32)>>,
    #[serde(skip)]
    pub cached_grid: CachedGridLayout,
}

impl Worksheet {
    /// Clear the cached `SheetGridLayout` (call after mutating row heights, col widths, or cells).
    pub fn invalidate_grid_cache(&self) {
        self.cached_grid.clear();
    }

    /// Return the currently cached `SheetGridLayout` if populated.
    pub fn cached_grid_layout(&self) -> Option<Arc<crate::layout::SheetGridLayout>> {
        self.cached_grid.get()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DefinedName {
    pub name: String,
    pub local_sheet_id: Option<usize>,
    pub expr: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Workbook {
    pub date1904: bool,
    #[serde(default)]
    pub calc_iterate: bool,
    #[serde(default)]
    pub calc_iterate_count: u32,
    #[serde(default)]
    pub calc_iterate_delta: f64,
    pub defined_names: Vec<DefinedName>,
    pub shared_strings: Vec<SharedStringItem>,
    pub styles: StyleSheet,
    pub theme: ThemePalette,
    pub sheets: Vec<Worksheet>,
    #[serde(skip)]
    pub media: HashMap<String, Vec<u8>>,
    /// Office `DISPIMG("ID_...", ...)` lookup table mapping image ID -> media key in `self.media`.
    #[serde(default)]
    pub disp_images: HashMap<String, String>,
}

impl Workbook {
    pub fn sheet_index_by_name(&self, name: &str) -> Option<usize> {
        let target = name.trim().trim_matches('\'').to_ascii_lowercase();
        self.sheets
            .iter()
            .position(|s| s.name.to_ascii_lowercase() == target)
    }

    /// Ensure the Fenwick-Tree `SheetGridLayout` for `sheet_idx` is built and cached.
    pub fn ensure_grid_layout(
        &self,
        sheet_idx: usize,
        cfg: &crate::layout::ColumnWidthConfig,
        fonts: &mut oxpage_font::FontManager,
    ) -> Option<Arc<crate::layout::SheetGridLayout>> {
        if sheet_idx >= self.sheets.len() {
            return None;
        }
        Some(crate::layout::SheetGridLayout::get_or_build(
            self, sheet_idx, cfg, fonts,
        ))
    }
}

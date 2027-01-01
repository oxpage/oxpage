//! Pure-Rust OLE2 / CFBF (Compound File Binary Format, MS-CFB) v3 & v4 reader
//! with strict bounds checking, cyclic FAT/MiniFAT loop rejection, and `SecurityLimits` caps.

use crate::LegacyError;
use oxpage_model::{LimitError, SecurityLimits};
use std::collections::{HashMap, HashSet};

/// 8-byte OLE2 / CFBF header signature (`\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1`).
pub const CFBF_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

pub const MAXREGSECT: u32 = 0xFFFF_FFFA;
pub const DIFSECT: u32 = 0xFFFF_FFFC;
pub const FATSECT: u32 = 0xFFFF_FFFD;
pub const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
pub const FREESECT: u32 = 0xFFFF_FFFF;

const NOSTREAM: u32 = 0xFFFF_FFFF;
const DIR_ENTRY_SIZE: usize = 128;
const DIR_TYPE_EMPTY: u8 = 0;
const DIR_TYPE_STORAGE: u8 = 1;
const DIR_TYPE_STREAM: u8 = 2;
const DIR_TYPE_ROOT: u8 = 5;

#[derive(Debug, Clone)]
struct DirEntry {
    name: String,
    obj_type: u8,
    left_did: u32,
    right_did: u32,
    child_did: u32,
    start_sector: u32,
    stream_size: u64,
}

#[derive(Debug, Clone)]
struct StreamEntry {
    path: String,
    start_sector: u32,
    size: u64,
}

/// Parsed CFBF / OLE2 compound binary archive.
#[derive(Debug, Clone)]
pub struct CfbfArchive<'a> {
    data: &'a [u8],
    major_version: u16,
    sector_size: usize,
    mini_sector_size: usize,
    mini_stream_cutoff: u64,
    total_sectors: usize,
    fat: Vec<u32>,
    mini_fat: Vec<u32>,
    mini_stream: Vec<u8>,
    streams: Vec<StreamEntry>,
    stream_by_exact: HashMap<String, usize>,
    stream_by_lower: HashMap<String, usize>,
    limits: SecurityLimits,
}

impl<'a> CfbfArchive<'a> {
    /// Quick check whether `bytes` begins with the 8-byte OLE2/CFBF magic signature.
    pub fn is_cfbf(bytes: &[u8]) -> bool {
        bytes.len() >= CFBF_MAGIC.len() && bytes[..8] == CFBF_MAGIC
    }

    /// Parse a CFBF v3 (512-byte sectors) or v4 (4096-byte sectors) archive using default `SecurityLimits`.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, LegacyError> {
        Self::parse_with_limits(bytes, &SecurityLimits::default())
    }

    /// Parse a CFBF archive enforcing explicit `SecurityLimits`.
    pub fn parse_with_limits(
        bytes: &'a [u8],
        limits: &SecurityLimits,
    ) -> Result<Self, LegacyError> {
        if bytes.len() < 512 {
            return Err(LegacyError::InvalidCfbf(
                "file too small for 512-byte CFBF header".into(),
            ));
        }
        if bytes[..8] != CFBF_MAGIC {
            return Err(LegacyError::InvalidCfbf("invalid CFBF magic header".into()));
        }
        if (bytes.len() as u64) > limits.max_total_uncompressed_bytes {
            return Err(LegacyError::Limit(LimitError::ArchiveTooLarge {
                total: bytes.len() as u64,
                limit: limits.max_total_uncompressed_bytes,
            }));
        }

        let major_version = read_u16_le(bytes, 0x1A)?;
        let byte_order = read_u16_le(bytes, 0x1C)?;
        if byte_order != 0xFFFE {
            return Err(LegacyError::InvalidCfbf(format!(
                "unsupported CFBF byte order: 0x{byte_order:04X}"
            )));
        }

        let sector_shift = read_u16_le(bytes, 0x1E)?;
        let mini_sector_shift = read_u16_le(bytes, 0x20)?;

        match (major_version, sector_shift) {
            (3, 9) | (4, 12) => {}
            _ => {
                return Err(LegacyError::InvalidCfbf(format!(
                    "unsupported CFBF version/sector_shift: v{major_version} shift={sector_shift}"
                )));
            }
        }
        if mini_sector_shift != 6 {
            return Err(LegacyError::InvalidCfbf(format!(
                "invalid mini-sector shift: {mini_sector_shift} (expected 6)"
            )));
        }

        let sector_size = 1usize << sector_shift;
        let mini_sector_size = 1usize << mini_sector_shift;
        if bytes.len() < sector_size {
            return Err(LegacyError::InvalidCfbf(
                "file smaller than CFBF header sector".into(),
            ));
        }

        let num_fat_sectors = read_u32_le(bytes, 0x2C)? as usize;
        let first_dir_sector = read_u32_le(bytes, 0x30)?;
        let mini_stream_cutoff = u64::from(read_u32_le(bytes, 0x38)?);
        let first_minifat_sector = read_u32_le(bytes, 0x3C)?;
        let num_minifat_sectors = read_u32_le(bytes, 0x40)? as usize;
        let first_difat_sector = read_u32_le(bytes, 0x44)?;
        let num_difat_sectors = read_u32_le(bytes, 0x48)? as usize;

        let total_sectors = (bytes.len() - sector_size).div_ceil(sector_size);
        let entries_per_sector = sector_size / 4;

        // 1. Collect FAT sector IDs from header DIFAT (first 109) + chained DIFAT sectors
        let mut difat: Vec<u32> = Vec::with_capacity(num_fat_sectors.min(4096));
        for i in 0..109usize {
            let sid = read_u32_le(bytes, 0x4C + i * 4)?;
            if sid != FREESECT && sid != ENDOFCHAIN {
                difat.push(sid);
            }
        }

        if num_difat_sectors > 0
            && first_difat_sector != ENDOFCHAIN
            && first_difat_sector != FREESECT
        {
            let mut cur_difat = first_difat_sector;
            let mut visited_difat = HashSet::new();
            for _ in 0..num_difat_sectors {
                if cur_difat == ENDOFCHAIN || cur_difat == FREESECT {
                    break;
                }
                if cur_difat > MAXREGSECT || (cur_difat as usize) >= total_sectors {
                    return Err(LegacyError::InvalidCfbf(format!(
                        "DIFAT sector out of bounds: {cur_difat}"
                    )));
                }
                if !visited_difat.insert(cur_difat) {
                    return Err(LegacyError::InvalidCfbf(
                        "cyclic DIFAT chain detected".into(),
                    ));
                }
                let sec = read_sector_slice(bytes, sector_size, cur_difat)?;
                for i in 0..(entries_per_sector - 1) {
                    let sid = read_u32_le(sec, i * 4)?;
                    if sid != FREESECT && sid != ENDOFCHAIN {
                        difat.push(sid);
                    }
                }
                cur_difat = read_u32_le(sec, (entries_per_sector - 1) * 4)?;
            }
        }

        if num_fat_sectors > 0 && difat.len() > num_fat_sectors {
            difat.truncate(num_fat_sectors);
        }

        // 2. Build FAT table
        let max_fat_entries = total_sectors.saturating_add(entries_per_sector);
        let mut fat: Vec<u32> = Vec::with_capacity(
            difat
                .len()
                .saturating_mul(entries_per_sector)
                .min(max_fat_entries),
        );
        for &fat_sid in &difat {
            if fat_sid > MAXREGSECT || (fat_sid as usize) >= total_sectors {
                return Err(LegacyError::InvalidCfbf(format!(
                    "FAT sector out of bounds: {fat_sid}"
                )));
            }
            let sec = read_sector_slice(bytes, sector_size, fat_sid)?;
            for i in 0..entries_per_sector {
                fat.push(read_u32_le(sec, i * 4)?);
            }
        }

        // 3. Read Directory stream via FAT chain
        let dir_bytes = read_fat_chain(
            bytes,
            &fat,
            sector_size,
            total_sectors,
            first_dir_sector,
            None,
            limits.max_entry_uncompressed_bytes,
            "directory",
        )?;

        let dir_count = dir_bytes.len() / DIR_ENTRY_SIZE;
        if dir_count == 0 {
            return Err(LegacyError::InvalidCfbf("empty CFBF directory".into()));
        }
        if dir_count > limits.max_archive_entries {
            return Err(LegacyError::Limit(LimitError::ArchiveTooManyEntries {
                count: dir_count,
                limit: limits.max_archive_entries,
            }));
        }

        let mut entries = Vec::with_capacity(dir_count);
        for idx in 0..dir_count {
            let chunk = &dir_bytes[idx * DIR_ENTRY_SIZE..(idx + 1) * DIR_ENTRY_SIZE];
            entries.push(parse_dir_entry(chunk, major_version)?);
        }

        let root = entries
            .first()
            .ok_or_else(|| LegacyError::InvalidCfbf("missing root directory entry".into()))?;
        if root.obj_type != DIR_TYPE_ROOT {
            return Err(LegacyError::InvalidCfbf(format!(
                "root directory entry has invalid type {}",
                root.obj_type
            )));
        }

        // 4. Read MiniFAT and MiniStream if present
        let mut mini_fat = Vec::new();
        if num_minifat_sectors > 0
            && first_minifat_sector != ENDOFCHAIN
            && first_minifat_sector != FREESECT
        {
            let mf_bytes = read_fat_chain(
                bytes,
                &fat,
                sector_size,
                total_sectors,
                first_minifat_sector,
                Some((num_minifat_sectors as u64).saturating_mul(sector_size as u64)),
                limits.max_entry_uncompressed_bytes,
                "minifat",
            )?;
            mini_fat.reserve(mf_bytes.len() / 4);
            for chunk in mf_bytes.as_chunks::<4>().0 {
                mini_fat.push(u32::from_le_bytes(*chunk));
            }
        }

        let mini_stream = if root.stream_size > 0
            && root.start_sector != ENDOFCHAIN
            && root.start_sector != FREESECT
        {
            read_fat_chain(
                bytes,
                &fat,
                sector_size,
                total_sectors,
                root.start_sector,
                Some(root.stream_size),
                limits.max_entry_uncompressed_bytes,
                "ministream",
            )?
        } else {
            Vec::new()
        };

        // 5. Walk directory tree to assemble stream paths
        let mut streams = Vec::new();
        let mut visited_dids = HashSet::new();
        visited_dids.insert(0u32);
        if root.child_did != NOSTREAM {
            walk_dir_tree(
                &entries,
                root.child_did,
                "",
                &mut visited_dids,
                &mut streams,
            );
        }

        // Include any unvisited stream entries as fallback (for non-standard sibling pointers)
        for (idx, ent) in entries.iter().enumerate() {
            if let Ok(did) = u32::try_from(idx)
                && !visited_dids.contains(&did)
                && ent.obj_type == DIR_TYPE_STREAM
                && !ent.name.is_empty()
            {
                streams.push(StreamEntry {
                    path: ent.name.clone(),
                    start_sector: ent.start_sector,
                    size: ent.stream_size,
                });
            }
        }

        let mut stream_by_exact = HashMap::with_capacity(streams.len());
        let mut stream_by_lower = HashMap::with_capacity(streams.len());
        for (idx, s) in streams.iter().enumerate() {
            stream_by_exact.entry(s.path.clone()).or_insert(idx);
            stream_by_lower
                .entry(s.path.to_ascii_lowercase())
                .or_insert(idx);
        }

        Ok(Self {
            data: bytes,
            major_version,
            sector_size,
            mini_sector_size,
            mini_stream_cutoff,
            total_sectors,
            fat,
            mini_fat,
            mini_stream,
            streams,
            stream_by_exact,
            stream_by_lower,
            limits: *limits,
        })
    }

    /// CFBF major version (`3` or `4`).
    pub fn major_version(&self) -> u16 {
        self.major_version
    }

    /// List all discovered stream paths in directory order.
    pub fn list_streams(&self) -> Vec<String> {
        self.streams.iter().map(|s| s.path.clone()).collect()
    }

    /// Check whether a stream with exact path `name` exists.
    pub fn has_stream(&self, name: &str) -> bool {
        self.stream_by_exact.contains_key(name)
    }

    /// Check whether a stream matching `name` (ASCII case-insensitive) exists.
    pub fn has_stream_ignore_case(&self, name: &str) -> bool {
        self.stream_by_lower
            .contains_key(&name.to_ascii_lowercase())
    }

    /// Read a stream by exact path.
    pub fn read_stream(&self, name: &str) -> Result<Vec<u8>, LegacyError> {
        let &idx = self
            .stream_by_exact
            .get(name)
            .ok_or_else(|| LegacyError::MissingStream(name.to_string()))?;
        self.read_stream_entry(&self.streams[idx])
    }

    /// Read a stream by ASCII case-insensitive path.
    pub fn read_stream_ignore_case(&self, name: &str) -> Result<Vec<u8>, LegacyError> {
        let &idx = self
            .stream_by_lower
            .get(&name.to_ascii_lowercase())
            .ok_or_else(|| LegacyError::MissingStream(name.to_string()))?;
        self.read_stream_entry(&self.streams[idx])
    }

    fn read_stream_entry(&self, entry: &StreamEntry) -> Result<Vec<u8>, LegacyError> {
        if entry.size > self.limits.max_entry_uncompressed_bytes {
            return Err(LegacyError::Limit(LimitError::EntryTooLarge {
                name: entry.path.clone(),
                size: entry.size,
                limit: self.limits.max_entry_uncompressed_bytes,
            }));
        }
        if entry.size == 0 {
            return Ok(Vec::new());
        }
        if entry.size < self.mini_stream_cutoff {
            self.read_mini_chain(entry)
        } else {
            read_fat_chain(
                self.data,
                &self.fat,
                self.sector_size,
                self.total_sectors,
                entry.start_sector,
                Some(entry.size),
                self.limits.max_entry_uncompressed_bytes,
                &entry.path,
            )
        }
    }

    fn read_mini_chain(&self, entry: &StreamEntry) -> Result<Vec<u8>, LegacyError> {
        let max_mini_sectors = self.mini_stream.len() / self.mini_sector_size;
        let target_len = entry.size as usize;
        let mut out = Vec::with_capacity(target_len);
        let mut visited = HashSet::new();
        let mut cur = entry.start_sector;
        let mut steps = 0usize;

        while cur != ENDOFCHAIN && cur != FREESECT && out.len() < target_len {
            steps += 1;
            if steps > max_mini_sectors || !visited.insert(cur) {
                return Err(LegacyError::InvalidCfbf(format!(
                    "cyclic MiniFAT chain in stream '{}'",
                    entry.path
                )));
            }
            if cur > MAXREGSECT || (cur as usize) >= max_mini_sectors {
                return Err(LegacyError::InvalidCfbf(format!(
                    "MiniFAT sector {cur} out of bounds in stream '{}'",
                    entry.path
                )));
            }
            let off = (cur as usize) * self.mini_sector_size;
            let end = off.saturating_add(self.mini_sector_size);
            let slice = self.mini_stream.get(off..end).ok_or_else(|| {
                LegacyError::InvalidCfbf(format!("truncated MiniStream for '{}'", entry.path))
            })?;
            let remaining = target_len - out.len();
            out.extend_from_slice(&slice[..remaining.min(slice.len())]);

            cur = self
                .mini_fat
                .get(cur as usize)
                .copied()
                .unwrap_or(ENDOFCHAIN);
        }

        Ok(out)
    }
}

fn walk_dir_tree(
    entries: &[DirEntry],
    did: u32,
    prefix: &str,
    visited: &mut HashSet<u32>,
    out: &mut Vec<StreamEntry>,
) {
    // Iterative traversal to prevent stack overflow on pathological unbalanced trees.
    let mut stack: Vec<(u32, String)> = vec![(did, prefix.to_string())];
    while let Some((cur_did, cur_prefix)) = stack.pop() {
        if cur_did == NOSTREAM {
            continue;
        }
        let Some(ent) = entries.get(cur_did as usize) else {
            continue;
        };
        if !visited.insert(cur_did) {
            continue;
        }

        if ent.right_did != NOSTREAM {
            stack.push((ent.right_did, cur_prefix.clone()));
        }
        if ent.left_did != NOSTREAM {
            stack.push((ent.left_did, cur_prefix.clone()));
        }

        let full_path = if cur_prefix.is_empty() {
            ent.name.clone()
        } else {
            format!("{cur_prefix}/{}", ent.name)
        };

        match ent.obj_type {
            DIR_TYPE_STREAM => {
                out.push(StreamEntry {
                    path: full_path,
                    start_sector: ent.start_sector,
                    size: ent.stream_size,
                });
            }
            DIR_TYPE_STORAGE => {
                if ent.child_did != NOSTREAM {
                    stack.push((ent.child_did, full_path));
                }
            }
            DIR_TYPE_EMPTY | DIR_TYPE_ROOT => {}
            _ => {}
        }
    }
}

fn parse_dir_entry(chunk: &[u8], major_version: u16) -> Result<DirEntry, LegacyError> {
    let name_len = read_u16_le(chunk, 0x40)? as usize;
    let obj_type = chunk[0x42];
    let left_did = read_u32_le(chunk, 0x44)?;
    let right_did = read_u32_le(chunk, 0x48)?;
    let child_did = read_u32_le(chunk, 0x4C)?;
    let start_sector = read_u32_le(chunk, 0x74)?;
    let raw_size = read_u64_le(chunk, 0x78)?;
    // MS-CFB §2.6.1: for version 3, the high 32 bits of stream size must be ignored.
    let stream_size = if major_version == 3 {
        raw_size & 0xFFFF_FFFF
    } else {
        raw_size
    };

    let name = if obj_type == DIR_TYPE_EMPTY || name_len < 2 {
        String::new()
    } else {
        let clamped = name_len.min(64) & !1;
        let units: Vec<u16> = chunk[..clamped]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|&u| u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    };

    Ok(DirEntry {
        name,
        obj_type,
        left_did,
        right_did,
        child_did,
        start_sector,
        stream_size,
    })
}

#[allow(clippy::too_many_arguments)]
fn read_fat_chain(
    data: &[u8],
    fat: &[u32],
    sector_size: usize,
    total_sectors: usize,
    start_sector: u32,
    expected_len: Option<u64>,
    max_bytes: u64,
    stream_name: &str,
) -> Result<Vec<u8>, LegacyError> {
    if let Some(len) = expected_len
        && len > max_bytes
    {
        return Err(LegacyError::Limit(LimitError::EntryTooLarge {
            name: stream_name.to_string(),
            size: len,
            limit: max_bytes,
        }));
    }

    let mut out = match expected_len {
        Some(len) => Vec::with_capacity((len as usize).min(1 << 20)),
        None => Vec::new(),
    };
    let mut visited = HashSet::new();
    let mut cur = start_sector;
    let mut steps = 0usize;

    while cur != ENDOFCHAIN && cur != FREESECT {
        steps += 1;
        if steps > total_sectors || !visited.insert(cur) {
            return Err(LegacyError::InvalidCfbf(format!(
                "cyclic FAT chain detected while reading '{stream_name}'"
            )));
        }
        if cur > MAXREGSECT || (cur as usize) >= total_sectors {
            return Err(LegacyError::InvalidCfbf(format!(
                "FAT sector {cur} out of bounds while reading '{stream_name}'"
            )));
        }
        let sec = read_sector_slice(data, sector_size, cur)?;
        let next_len = (out.len() as u64).saturating_add(sec.len() as u64);
        if expected_len.is_none() && next_len > max_bytes {
            return Err(LegacyError::Limit(LimitError::EntryTooLarge {
                name: stream_name.to_string(),
                size: next_len,
                limit: max_bytes,
            }));
        }
        out.extend_from_slice(sec);
        if let Some(exp) = expected_len
            && (out.len() as u64) >= exp
        {
            out.truncate(exp as usize);
            break;
        }
        cur = fat.get(cur as usize).copied().unwrap_or(ENDOFCHAIN);
    }

    if let Some(exp) = expected_len
        && (out.len() as u64) > exp
    {
        out.truncate(exp as usize);
    }

    Ok(out)
}

fn read_sector_slice(data: &[u8], sector_size: usize, sid: u32) -> Result<&[u8], LegacyError> {
    let off = ((sid as usize).checked_add(1))
        .and_then(|s| s.checked_mul(sector_size))
        .ok_or_else(|| LegacyError::InvalidCfbf("sector offset overflow".into()))?;
    if off >= data.len() {
        return Err(LegacyError::InvalidCfbf(format!(
            "sector {sid} starts past EOF"
        )));
    }
    let end = off.saturating_add(sector_size).min(data.len());
    Ok(&data[off..end])
}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> Result<u16, LegacyError> {
    let slice = buf
        .get(off..off + 2)
        .ok_or_else(|| LegacyError::InvalidCfbf("unexpected EOF reading u16".into()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> Result<u32, LegacyError> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| LegacyError::InvalidCfbf("unexpected EOF reading u32".into()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> Result<u64, LegacyError> {
    let slice = buf
        .get(off..off + 8)
        .ok_or_else(|| LegacyError::InvalidCfbf("unexpected EOF reading u64".into()))?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

/// Test-only genuine OLE2 / CFBF v3 & v4 binary writer so all unit tests construct
/// 100% real binary compound files.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod test_writer {
    use super::*;

    /// Build a genuine CFBF v3 (512-byte sector) binary archive containing `streams`.
    /// Small streams (< 4096 bytes) are stored in the MiniStream + MiniFAT, and large
    /// streams (>= 4096 bytes) are stored in regular FAT sectors.
    pub(crate) fn build_cfbf_v3(streams: &[(&str, &[u8])]) -> Vec<u8> {
        build_cfbf_with_version(streams, 3)
    }

    /// Build a genuine CFBF v4 (4096-byte sector) binary archive containing `streams`.
    pub(crate) fn build_cfbf_v4(streams: &[(&str, &[u8])]) -> Vec<u8> {
        build_cfbf_with_version(streams, 4)
    }

    fn build_cfbf_with_version(streams: &[(&str, &[u8])], major_version: u16) -> Vec<u8> {
        let sector_shift: u16 = if major_version == 4 { 12 } else { 9 };
        let sector_size: usize = 1usize << sector_shift;
        let mini_sector_size: usize = 64;
        let mini_cutoff: usize = 4096;

        let mut sectors: Vec<Vec<u8>> = Vec::new();
        let mut fat: Vec<u32> = Vec::new();

        let alloc_chain = |sectors: &mut Vec<Vec<u8>>, fat: &mut Vec<u32>, payload: &[u8]| -> u32 {
            if payload.is_empty() {
                return ENDOFCHAIN;
            }
            let start = sectors.len() as u32;
            let chunks: Vec<&[u8]> = payload.chunks(sector_size).collect();
            for (i, ch) in chunks.iter().enumerate() {
                let mut sec = vec![0u8; sector_size];
                sec[..ch.len()].copy_from_slice(ch);
                sectors.push(sec);
                if i + 1 < chunks.len() {
                    fat.push(sectors.len() as u32);
                } else {
                    fat.push(ENDOFCHAIN);
                }
            }
            start
        };

        let mut mini_stream: Vec<u8> = Vec::new();
        let mut mini_fat: Vec<u32> = Vec::new();

        struct BuiltEntry<'b> {
            name: &'b str,
            start: u32,
            size: u64,
        }
        let mut built_entries = Vec::new();

        for &(name, data) in streams {
            if data.is_empty() {
                built_entries.push(BuiltEntry {
                    name,
                    start: ENDOFCHAIN,
                    size: 0,
                });
            } else if data.len() < mini_cutoff {
                let start_mini = (mini_stream.len() / mini_sector_size) as u32;
                let chunks: Vec<&[u8]> = data.chunks(mini_sector_size).collect();
                for (i, ch) in chunks.iter().enumerate() {
                    let mut msec = vec![0u8; mini_sector_size];
                    msec[..ch.len()].copy_from_slice(ch);
                    mini_stream.extend_from_slice(&msec);
                    if i + 1 < chunks.len() {
                        mini_fat.push((mini_fat.len() + 1) as u32);
                    } else {
                        mini_fat.push(ENDOFCHAIN);
                    }
                }
                built_entries.push(BuiltEntry {
                    name,
                    start: start_mini,
                    size: data.len() as u64,
                });
            } else {
                let start = alloc_chain(&mut sectors, &mut fat, data);
                built_entries.push(BuiltEntry {
                    name,
                    start,
                    size: data.len() as u64,
                });
            }
        }

        // Allocate MiniStream and MiniFAT sectors if needed
        let mini_stream_start = if mini_stream.is_empty() {
            ENDOFCHAIN
        } else {
            alloc_chain(&mut sectors, &mut fat, &mini_stream)
        };
        let (minifat_start, num_minifat_sectors) = if mini_fat.is_empty() {
            (ENDOFCHAIN, 0u32)
        } else {
            let mut mf_bytes = Vec::with_capacity(mini_fat.len() * 4);
            for &entry in &mini_fat {
                mf_bytes.extend_from_slice(&entry.to_le_bytes());
            }
            let start = alloc_chain(&mut sectors, &mut fat, &mf_bytes);
            let count = mf_bytes.len().div_ceil(sector_size) as u32;
            (start, count)
        };

        // Build directory stream: Entry 0 = Root Entry, Entries 1..=N = streams chained via right_did
        let mut dir_bytes = Vec::new();
        let root_child = if built_entries.is_empty() {
            NOSTREAM
        } else {
            1u32
        };
        dir_bytes.extend_from_slice(&encode_dir_entry(
            "Root Entry",
            DIR_TYPE_ROOT,
            NOSTREAM,
            NOSTREAM,
            root_child,
            mini_stream_start,
            mini_stream.len() as u64,
        ));

        for (i, ent) in built_entries.iter().enumerate() {
            let right_did = if i + 1 < built_entries.len() {
                (i + 2) as u32
            } else {
                NOSTREAM
            };
            dir_bytes.extend_from_slice(&encode_dir_entry(
                ent.name,
                DIR_TYPE_STREAM,
                NOSTREAM,
                right_did,
                NOSTREAM,
                ent.start,
                ent.size,
            ));
        }

        // Pad directory stream to a full sector multiple
        let rem = dir_bytes.len() % sector_size;
        if rem != 0 {
            dir_bytes.resize(dir_bytes.len() + (sector_size - rem), 0);
        }
        let num_dir_sectors = (dir_bytes.len() / sector_size) as u32;
        let first_dir_sector = alloc_chain(&mut sectors, &mut fat, &dir_bytes);

        // Allocate FAT sectors (iterative convergence)
        let entries_per_fat_sector = sector_size / 4;
        let mut num_fat_sectors = 1usize;
        loop {
            let total_entries = fat.len() + num_fat_sectors;
            let needed = total_entries.div_ceil(entries_per_fat_sector);
            if needed == num_fat_sectors {
                break;
            }
            num_fat_sectors = needed;
        }

        let mut fat_sector_ids = Vec::with_capacity(num_fat_sectors);
        for _ in 0..num_fat_sectors {
            let sid = sectors.len() as u32;
            fat_sector_ids.push(sid);
            fat.push(FATSECT);
            sectors.push(vec![0u8; sector_size]);
        }

        // Write FAT entries into allocated FAT sectors
        let total_fat_slots = num_fat_sectors * entries_per_fat_sector;
        let mut padded_fat = fat.clone();
        padded_fat.resize(total_fat_slots, FREESECT);
        for (i, &sid) in fat_sector_ids.iter().enumerate() {
            let slice = &padded_fat[i * entries_per_fat_sector..(i + 1) * entries_per_fat_sector];
            let sec = &mut sectors[sid as usize];
            for (j, &val) in slice.iter().enumerate() {
                sec[j * 4..(j + 1) * 4].copy_from_slice(&val.to_le_bytes());
            }
        }

        // Build header (512 bytes, padded to sector_size for v4)
        let mut out = vec![0u8; sector_size];
        out[0..8].copy_from_slice(&CFBF_MAGIC);
        out[0x18..0x1A].copy_from_slice(&0x003Eu16.to_le_bytes());
        out[0x1A..0x1C].copy_from_slice(&major_version.to_le_bytes());
        out[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
        out[0x1E..0x20].copy_from_slice(&sector_shift.to_le_bytes());
        out[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        let header_dir_count = if major_version == 4 {
            num_dir_sectors
        } else {
            0
        };
        out[0x28..0x2C].copy_from_slice(&header_dir_count.to_le_bytes());
        out[0x2C..0x30].copy_from_slice(&(num_fat_sectors as u32).to_le_bytes());
        out[0x30..0x34].copy_from_slice(&first_dir_sector.to_le_bytes());
        out[0x38..0x3C].copy_from_slice(&(mini_cutoff as u32).to_le_bytes());
        out[0x3C..0x40].copy_from_slice(&minifat_start.to_le_bytes());
        out[0x40..0x44].copy_from_slice(&num_minifat_sectors.to_le_bytes());
        out[0x44..0x48].copy_from_slice(&ENDOFCHAIN.to_le_bytes());
        out[0x48..0x4C].copy_from_slice(&0u32.to_le_bytes());

        for i in 0..109usize {
            let val = fat_sector_ids.get(i).copied().unwrap_or(FREESECT);
            out[0x4C + i * 4..0x4C + (i + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }

        for sec in sectors {
            out.extend_from_slice(&sec);
        }
        out
    }

    fn encode_dir_entry(
        name: &str,
        obj_type: u8,
        left_did: u32,
        right_did: u32,
        child_did: u32,
        start_sector: u32,
        size: u64,
    ) -> [u8; DIR_ENTRY_SIZE] {
        let mut entry = [0u8; DIR_ENTRY_SIZE];
        let mut utf16: Vec<u16> = name.encode_utf16().take(31).collect();
        utf16.push(0);
        for (i, &u) in utf16.iter().enumerate() {
            entry[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        let name_len = (utf16.len() * 2) as u16;
        entry[0x40..0x42].copy_from_slice(&name_len.to_le_bytes());
        entry[0x42] = obj_type;
        entry[0x43] = 1; // black
        entry[0x44..0x48].copy_from_slice(&left_did.to_le_bytes());
        entry[0x48..0x4C].copy_from_slice(&right_did.to_le_bytes());
        entry[0x4C..0x50].copy_from_slice(&child_did.to_le_bytes());
        entry[0x74..0x78].copy_from_slice(&start_sector.to_le_bytes());
        entry[0x78..0x80].copy_from_slice(&size.to_le_bytes());
        entry
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub(crate) mod tests {
    use super::test_writer::{build_cfbf_v3, build_cfbf_v4};
    use super::*;

    #[test]
    fn cfbf_v3_and_v4_round_trip_mini_and_regular_streams() {
        let small_data = b"Hello MiniStream OLE2!";
        let large_data: Vec<u8> = (0..10_000usize).map(|i| (i % 251) as u8).collect();

        for (ver, archive_bytes) in [
            (
                3u16,
                build_cfbf_v3(&[("Small", small_data), ("LargeStream", &large_data)]),
            ),
            (
                4u16,
                build_cfbf_v4(&[("Small", small_data), ("LargeStream", &large_data)]),
            ),
        ] {
            assert!(CfbfArchive::is_cfbf(&archive_bytes));
            let archive = CfbfArchive::parse(&archive_bytes).unwrap();
            assert_eq!(archive.major_version(), ver);
            assert!(archive.has_stream("Small"));
            assert!(archive.has_stream("LargeStream"));
            assert!(archive.has_stream_ignore_case("largestream"));
            assert_eq!(archive.list_streams().len(), 2);
            assert_eq!(archive.read_stream("Small").unwrap(), small_data);
            assert_eq!(
                archive.read_stream_ignore_case("largestream").unwrap(),
                large_data
            );
        }
    }

    #[test]
    fn cfbf_rejects_cyclic_fat_chain() {
        let large_data = vec![0xABu8; 5000];
        let mut bytes = build_cfbf_v3(&[("Big", &large_data)]);

        // Locate the FAT sector via DIFAT[0] in header and inject a self-loop on sector 0 -> 0
        let fat_sid = u32::from_le_bytes(bytes[0x4C..0x50].try_into().unwrap()) as usize;
        let fat_off = (fat_sid + 1) * 512;
        bytes[fat_off..fat_off + 4].copy_from_slice(&0u32.to_le_bytes());

        let archive = CfbfArchive::parse(&bytes).unwrap();
        let err = archive.read_stream("Big").unwrap_err();
        assert!(
            matches!(err, LegacyError::InvalidCfbf(ref msg) if msg.contains("cyclic")),
            "expected cyclic FAT error, got {err:?}"
        );
    }

    #[test]
    fn cfbf_enforces_security_limits_on_stream_size() {
        let data = vec![0xCDu8; 6000];
        let bytes = build_cfbf_v3(&[("Payload", &data)]);
        let limits = SecurityLimits {
            max_entry_uncompressed_bytes: 4096,
            ..SecurityLimits::default()
        };
        let archive = CfbfArchive::parse_with_limits(&bytes, &limits).unwrap();
        let err = archive.read_stream("Payload").unwrap_err();
        assert!(matches!(
            err,
            LegacyError::Limit(LimitError::EntryTooLarge { .. })
        ));
    }
}

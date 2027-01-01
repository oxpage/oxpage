//! Pure-Rust Rich Text Format (RTF 1.5–1.9) parser into `oxpage_model::Document`.
//!
//! Supports `\fonttbl`, `\colortbl`, character formatting (`\b`, `\i`, `\ul`, `\strike`, `\fs`,
//! `\cf`, `\f`, `\plain`), paragraph formatting (`\ql`/`\qc`/`\qr`/`\qj`, indents, spacing,
//! `\pard`, `\par`, `\line`, `\tab`, `\page`), Unicode `\uN` + codepage `\'hh` (Windows-1252,
//! GBK/CP936, Big5/CP950, Shift-JIS/CP932, UTF-8), tables (`\trowd`/`\cellx`/`\intbl`/`\cell`/`\row`),
//! page geometry (`\paperw`/`\paperh`/`\marg*`/`\landscape`), and embedded `\pict` (`\pngblip`/`\jpegblip`).

use crate::LegacyError;
use encoding_rs::{BIG5, Encoding, GBK, SHIFT_JIS, UTF_8, WINDOWS_1252};
use oxpage_model::{
    Alignment, Block, BreakKind, Document, Drawing, ParaItem, ParaProps, Paragraph, RelFrom, Run,
    RunContent, RunProps, Section, SectionProps, SecurityLimits, Table, TableCell, TableRow,
    TableWidth, VMerge, WrapMode,
};
use std::collections::HashMap;

/// Quick magic check for RTF files (`{\rtf...` allowing optional leading UTF-8 BOM/whitespace).
pub fn is_rtf_bytes(bytes: &[u8]) -> bool {
    let mut s = bytes;
    if s.starts_with(&[0xEF, 0xBB, 0xBF]) {
        s = &s[3..];
    }
    while let Some(&b) = s.first() {
        if b.is_ascii_whitespace() {
            s = &s[1..];
        } else {
            break;
        }
    }
    s.starts_with(b"{\\rtf")
}

/// Parse an RTF document into `oxpage_model::Document`.
pub fn parse_rtf_bytes(bytes: &[u8]) -> Result<Document, LegacyError> {
    parse_rtf_bytes_with_limits(bytes, &SecurityLimits::default())
}

/// Parse an RTF document enforcing explicit `SecurityLimits`.
pub fn parse_rtf_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Document, LegacyError> {
    if (bytes.len() as u64) > limits.max_entry_uncompressed_bytes {
        return Err(LegacyError::Limit(
            oxpage_model::LimitError::EntryTooLarge {
                name: "document.rtf".into(),
                size: bytes.len() as u64,
                limit: limits.max_entry_uncompressed_bytes,
            },
        ));
    }
    if !is_rtf_bytes(bytes) {
        return Err(LegacyError::InvalidFormat(
            "missing {\\rtf header signature".into(),
        ));
    }

    let mut parser = RtfParser::new(bytes);
    parser.parse()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dest {
    Body,
    Skip,
    FontTbl,
    FontEntry,
    ColorTbl,
    Pict,
}

#[derive(Debug, Clone)]
struct RtfState {
    dest: Dest,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    fs_half_pt: i32,
    font_idx: i32,
    color_idx: i32,
    uc: usize,
}

impl Default for RtfState {
    fn default() -> Self {
        Self {
            dest: Dest::Body,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            fs_half_pt: 22, // 11 pt default
            font_idx: 0,
            color_idx: 0,
            uc: 1,
        }
    }
}

struct RtfParser<'a> {
    data: &'a [u8],
    pos: usize,
    stack: Vec<RtfState>,
    state: RtfState,
    codepage: u32,
    font_table: HashMap<i32, String>,
    cur_font_id: i32,
    cur_font_name: String,
    color_table: Vec<Option<String>>,
    col_r: u8,
    col_g: u8,
    col_b: u8,
    col_has_any: bool,

    // Page setup
    section_props: SectionProps,
    landscape: bool,

    // Current paragraph state
    ppr: ParaProps,
    in_table: bool,
    cur_runs: Vec<ParaItem>,
    raw_hex_buf: Vec<u8>,
    unicode_skip: usize,

    // Table accumulation
    row_cellx: Vec<i32>,
    cur_row_cells: Vec<TableCell>,
    cur_cell_blocks: Vec<Block>,
    pending_table_rows: Vec<(Vec<i32>, Vec<TableCell>)>,

    // Embedded picture state
    pict_ext: Option<&'static str>,
    pict_w_twips: i64,
    pict_h_twips: i64,
    pict_hex: Vec<u8>,
    media: HashMap<String, Vec<u8>>,
    media_seq: usize,

    blocks: Vec<Block>,
}

impl<'a> RtfParser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            stack: Vec::with_capacity(32),
            state: RtfState::default(),
            codepage: 1252,
            font_table: HashMap::new(),
            cur_font_id: 0,
            cur_font_name: String::new(),
            color_table: vec![None], // index 0 = auto color
            col_r: 0,
            col_g: 0,
            col_b: 0,
            col_has_any: false,
            section_props: SectionProps::default(),
            landscape: false,
            ppr: ParaProps::default(),
            in_table: false,
            cur_runs: Vec::new(),
            raw_hex_buf: Vec::new(),
            unicode_skip: 0,
            row_cellx: Vec::new(),
            cur_row_cells: Vec::new(),
            cur_cell_blocks: Vec::new(),
            pending_table_rows: Vec::new(),
            pict_ext: None,
            pict_w_twips: 0,
            pict_h_twips: 0,
            pict_hex: Vec::new(),
            media: HashMap::new(),
            media_seq: 0,
            blocks: Vec::new(),
        }
    }

    fn encoding(&self) -> &'static Encoding {
        match self.codepage {
            936 => GBK,
            950 => BIG5,
            932 => SHIFT_JIS,
            65001 => UTF_8,
            _ => WINDOWS_1252,
        }
    }

    fn current_rpr(&self) -> RunProps {
        let font_name = self.font_table.get(&self.state.font_idx).cloned();
        let color_hex = self
            .color_table
            .get(self.state.color_idx.max(0) as usize)
            .and_then(|c| c.clone());
        RunProps {
            ascii_font: font_name.clone(),
            hansi_font: font_name.clone(),
            east_asia_font: font_name,
            size_half_pt: Some(self.state.fs_half_pt.max(2)),
            bold: if self.state.bold { Some(true) } else { None },
            italic: if self.state.italic { Some(true) } else { None },
            underline: if self.state.underline {
                Some("single".to_string())
            } else {
                None
            },
            strike: if self.state.strike { Some(true) } else { None },
            color: color_hex,
            ..RunProps::default()
        }
    }

    fn flush_hex_bytes(&mut self) {
        if self.raw_hex_buf.is_empty() {
            return;
        }
        let enc = self.encoding();
        let (decoded, _, _) = enc.decode(&self.raw_hex_buf);
        let text = decoded.into_owned();
        self.raw_hex_buf.clear();
        self.push_text_str(&text);
    }

    fn push_text_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        match self.state.dest {
            Dest::Body => {
                let rpr = self.current_rpr();
                if let Some(ParaItem::Run(Run {
                    rpr: last_rpr,
                    content: RunContent::Text(last_txt),
                })) = self.cur_runs.last_mut()
                    && same_run_style(last_rpr, &rpr)
                {
                    last_txt.push_str(s);
                    return;
                }
                self.cur_runs.push(ParaItem::Run(Run {
                    rpr,
                    content: RunContent::Text(s.to_string()),
                }));
            }
            Dest::FontTbl | Dest::FontEntry => {
                for ch in s.chars() {
                    if ch == ';' {
                        let clean = self.cur_font_name.trim().to_string();
                        if !clean.is_empty() {
                            self.font_table.insert(self.cur_font_id, clean);
                        }
                        self.cur_font_name.clear();
                    } else if !ch.is_control() {
                        self.cur_font_name.push(ch);
                    }
                }
            }
            Dest::ColorTbl => {
                for ch in s.chars() {
                    if ch == ';' {
                        if self.col_has_any {
                            self.color_table.push(Some(format!(
                                "{:02X}{:02X}{:02X}",
                                self.col_r, self.col_g, self.col_b
                            )));
                        } else if self.color_table.len() > 1 {
                            self.color_table.push(None);
                        }
                        self.col_r = 0;
                        self.col_g = 0;
                        self.col_b = 0;
                        self.col_has_any = false;
                    }
                }
            }
            Dest::Pict => {
                for b in s.bytes() {
                    if b.is_ascii_hexdigit() && self.pict_hex.len() < 16 * 1024 * 1024 {
                        self.pict_hex.push(b);
                    }
                }
            }
            Dest::Skip => {}
        }
    }

    fn flush_paragraph(&mut self) {
        self.flush_hex_bytes();
        let items = std::mem::take(&mut self.cur_runs);
        let para = Block::Paragraph(Paragraph {
            ppr: self.ppr.clone(),
            rpr_default: RunProps::default(),
            items,
            ..Paragraph::default()
        });
        if self.in_table {
            self.cur_cell_blocks.push(para);
        } else {
            self.flush_pending_table();
            self.blocks.push(para);
        }
    }

    fn flush_cell(&mut self) {
        self.flush_hex_bytes();
        if !self.cur_runs.is_empty() || self.cur_cell_blocks.is_empty() {
            let items = std::mem::take(&mut self.cur_runs);
            self.cur_cell_blocks.push(Block::Paragraph(Paragraph {
                ppr: self.ppr.clone(),
                rpr_default: RunProps::default(),
                items,
                ..Paragraph::default()
            }));
        }
        let blocks = std::mem::take(&mut self.cur_cell_blocks);
        self.cur_row_cells.push(TableCell {
            blocks,
            grid_span: 1,
            vmerge: VMerge::None,
            ..TableCell::default()
        });
    }

    fn flush_row(&mut self) {
        self.flush_hex_bytes();
        if !self.cur_row_cells.is_empty() {
            let cells = std::mem::take(&mut self.cur_row_cells);
            let cellx = self.row_cellx.clone();
            self.pending_table_rows.push((cellx, cells));
        }
        self.cur_cell_blocks.clear();
        self.cur_runs.clear();
    }

    fn flush_pending_table(&mut self) {
        if self.pending_table_rows.is_empty() {
            return;
        }
        let rows_raw = std::mem::take(&mut self.pending_table_rows);
        let ncols = rows_raw
            .iter()
            .map(|(_, c)| c.len())
            .max()
            .unwrap_or(1)
            .max(1);
        let mut col_widths = vec![(9000 / ncols as i32).max(900); ncols];
        if let Some((cellx, _)) = rows_raw.first()
            && !cellx.is_empty()
        {
            let mut prev = 0i32;
            for (i, &cx) in cellx.iter().take(ncols).enumerate() {
                let w = (cx - prev).max(360);
                col_widths[i] = w;
                prev = cx;
            }
        }
        let tbl_rows = rows_raw
            .into_iter()
            .map(|(_, mut cells)| {
                for (ci, cell) in cells.iter_mut().enumerate() {
                    let w = col_widths.get(ci).copied().unwrap_or(1800);
                    cell.width = TableWidth::Dxa(w);
                }
                TableRow {
                    cells,
                    ..TableRow::default()
                }
            })
            .collect();
        self.blocks.push(Block::Table(Table {
            grid_cols_twips: col_widths,
            rows: tbl_rows,
            ..Table::default()
        }));
    }

    fn finish_pict(&mut self) {
        let Some(ext) = self.pict_ext.take() else {
            self.pict_hex.clear();
            return;
        };
        let hex = std::mem::take(&mut self.pict_hex);
        let mut img_bytes = Vec::with_capacity(hex.len() / 2);
        for pair in hex.as_chunks::<2>().0 {
            let hi = hex_nibble(pair[0]);
            let lo = hex_nibble(pair[1]);
            if let (Some(h), Some(l)) = (hi, lo) {
                img_bytes.push((h << 4) | l);
            }
        }
        if img_bytes.is_empty() {
            return;
        }
        self.media_seq += 1;
        let rid = format!("rtf_img_{}.{ext}", self.media_seq);
        self.media.insert(rid.clone(), img_bytes);
        let cx_emu = if self.pict_w_twips > 0 {
            self.pict_w_twips.saturating_mul(635)
        } else {
            2_743_200 // 3 inch default
        };
        let cy_emu = if self.pict_h_twips > 0 {
            self.pict_h_twips.saturating_mul(635)
        } else {
            1_828_800 // 2 inch default
        };
        self.pict_w_twips = 0;
        self.pict_h_twips = 0;
        self.cur_runs.push(ParaItem::Run(Run {
            rpr: RunProps::default(),
            content: RunContent::Drawing(Drawing {
                inline: true,
                cx_emu,
                cy_emu,
                rot_deg: 0.0,
                crop_left: 0.0,
                rid: Some(rid),
                pos_h_emu: 0,
                pos_v_emu: 0,
                rel_h: RelFrom::Column,
                rel_v: RelFrom::Paragraph,
                dist_t_emu: 0,
                dist_b_emu: 0,
                dist_l_emu: 0,
                dist_r_emu: 0,
                wrap: WrapMode::None,
                behind_doc: false,
            }),
        }));
    }

    fn parse(&mut self) -> Result<Document, LegacyError> {
        // Skip optional UTF-8 BOM
        if self.data.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.pos = 3;
        }

        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            match b {
                b'{' => {
                    self.flush_hex_bytes();
                    self.pos += 1;
                    if self.stack.len() < 128 {
                        self.stack.push(self.state.clone());
                    }
                    if self.state.dest == Dest::FontTbl {
                        self.state.dest = Dest::FontEntry;
                        self.cur_font_name.clear();
                    }
                }
                b'}' => {
                    self.flush_hex_bytes();
                    self.pos += 1;
                    let leaving = self.state.dest;
                    if leaving == Dest::Pict {
                        self.finish_pict();
                    } else if leaving == Dest::FontEntry {
                        let clean = self.cur_font_name.trim().to_string();
                        if !clean.is_empty() {
                            self.font_table.insert(self.cur_font_id, clean);
                        }
                        self.cur_font_name.clear();
                    }
                    if let Some(prev) = self.stack.pop() {
                        self.state = prev;
                    }
                }
                b'\\' => {
                    self.pos += 1;
                    self.parse_control();
                }
                b'\r' | b'\n' => {
                    self.pos += 1;
                }
                _ => {
                    if self.unicode_skip > 0 {
                        self.unicode_skip -= 1;
                        self.pos += 1;
                        continue;
                    }
                    if b >= 0x80 {
                        self.raw_hex_buf.push(b);
                        self.pos += 1;
                    } else {
                        self.flush_hex_bytes();
                        let start = self.pos;
                        while self.pos < self.data.len() {
                            let c = self.data[self.pos];
                            if matches!(c, b'{' | b'}' | b'\\' | b'\r' | b'\n') || c >= 0x80 {
                                break;
                            }
                            if self.unicode_skip > 0 {
                                break;
                            }
                            self.pos += 1;
                        }
                        if let Ok(s) = std::str::from_utf8(&self.data[start..self.pos]) {
                            self.push_text_str(s);
                        }
                    }
                }
            }
        }

        self.flush_hex_bytes();
        if !self.cur_runs.is_empty() {
            self.flush_paragraph();
        }
        self.flush_pending_table();

        if self.landscape && self.section_props.height_twips > self.section_props.width_twips {
            std::mem::swap(
                &mut self.section_props.width_twips,
                &mut self.section_props.height_twips,
            );
        }

        let mut doc = Document {
            media: std::mem::take(&mut self.media),
            ..Document::default()
        };
        doc.sections.push(Section {
            props: self.section_props.clone(),
            blocks: std::mem::take(&mut self.blocks),
        });
        Ok(doc)
    }

    fn parse_control(&mut self) {
        if self.pos >= self.data.len() {
            return;
        }
        let b = self.data[self.pos];
        match b {
            b'\\' | b'{' | b'}' => {
                self.flush_hex_bytes();
                self.pos += 1;
                if self.unicode_skip > 0 {
                    self.unicode_skip -= 1;
                } else {
                    self.push_text_str(std::str::from_utf8(&[b]).unwrap_or_default());
                }
            }
            b'~' => {
                self.flush_hex_bytes();
                self.pos += 1;
                self.push_text_str("\u{00A0}");
            }
            b'-' => {
                self.pos += 1; // optional hyphen
            }
            b'_' => {
                self.flush_hex_bytes();
                self.pos += 1;
                self.push_text_str("-");
            }
            b'\r' | b'\n' => {
                self.pos += 1;
                if self.state.dest == Dest::Body {
                    self.flush_paragraph();
                }
            }
            b'*' => {
                self.flush_hex_bytes();
                self.pos += 1;
                // Ignorable destination unless explicitly overridden by next control word
                if self.state.dest == Dest::Body {
                    self.state.dest = Dest::Skip;
                }
            }
            b'\'' => {
                self.pos += 1;
                if self.pos + 2 <= self.data.len()
                    && let (Some(hi), Some(lo)) = (
                        hex_nibble(self.data[self.pos]),
                        hex_nibble(self.data[self.pos + 1]),
                    )
                {
                    self.pos += 2;
                    if self.unicode_skip > 0 {
                        self.unicode_skip -= 1;
                    } else if self.state.dest == Dest::Body {
                        self.raw_hex_buf.push((hi << 4) | lo);
                    }
                }
            }
            c if c.is_ascii_alphabetic() => {
                let start = self.pos;
                while self.pos < self.data.len() && self.data[self.pos].is_ascii_alphabetic() {
                    self.pos += 1;
                }
                let word = std::str::from_utf8(&self.data[start..self.pos]).unwrap_or_default();
                let mut neg = false;
                if self.pos < self.data.len() && self.data[self.pos] == b'-' {
                    neg = true;
                    self.pos += 1;
                }
                let num_start = self.pos;
                while self.pos < self.data.len() && self.data[self.pos].is_ascii_digit() {
                    self.pos += 1;
                }
                let param: Option<i32> = if self.pos > num_start {
                    std::str::from_utf8(&self.data[num_start..self.pos])
                        .ok()
                        .and_then(|s| s.parse::<i32>().ok())
                        .map(|v| if neg { -v } else { v })
                } else {
                    None
                };
                // Single trailing space delimiter is consumed by the control word
                if self.pos < self.data.len() && self.data[self.pos] == b' ' {
                    self.pos += 1;
                }
                self.handle_control_word(word, param);
            }
            _ => {
                self.pos += 1;
            }
        }
    }

    fn handle_control_word(&mut self, word: &str, param: Option<i32>) {
        // Handle non-body destinations first
        match word {
            "fonttbl" => {
                self.state.dest = Dest::FontTbl;
                return;
            }
            "colortbl" => {
                self.state.dest = Dest::ColorTbl;
                return;
            }
            "pict" => {
                if self.state.dest == Dest::Body {
                    self.state.dest = Dest::Pict;
                    self.pict_ext = None;
                    self.pict_w_twips = 0;
                    self.pict_h_twips = 0;
                    self.pict_hex.clear();
                }
                return;
            }
            "stylesheet" | "info" | "header" | "headerl" | "headerr" | "headerf" | "footer"
            | "footerl" | "footerr" | "footerf" | "listtable" | "listoverridetable" | "revtbl"
            | "rsidtbl" | "themedata" | "colorschememapping" | "latentstyles" | "datastore"
            | "xmlnstbl" | "mmathPr" | "fldinst" | "object" | "objdata" | "shppict"
            | "nonshppict" | "bkmkstart" | "bkmkend" | "xe" | "tc" | "rxe" => {
                // Allow shppict to keep looking for nested \pict
                if word != "shppict" {
                    self.state.dest = Dest::Skip;
                }
                return;
            }
            _ => {}
        }

        match self.state.dest {
            Dest::Skip => return,
            Dest::FontTbl | Dest::FontEntry => {
                if word == "f"
                    && let Some(id) = param
                {
                    self.cur_font_id = id;
                }
                return;
            }
            Dest::ColorTbl => {
                match word {
                    "red" => {
                        self.col_r = param.unwrap_or(0).clamp(0, 255) as u8;
                        self.col_has_any = true;
                    }
                    "green" => {
                        self.col_g = param.unwrap_or(0).clamp(0, 255) as u8;
                        self.col_has_any = true;
                    }
                    "blue" => {
                        self.col_b = param.unwrap_or(0).clamp(0, 255) as u8;
                        self.col_has_any = true;
                    }
                    _ => {}
                }
                return;
            }
            Dest::Pict => {
                match word {
                    "pngblip" => self.pict_ext = Some("png"),
                    "jpegblip" => self.pict_ext = Some("jpg"),
                    "picwgoal" => self.pict_w_twips = i64::from(param.unwrap_or(0).max(0)),
                    "pichgoal" => self.pict_h_twips = i64::from(param.unwrap_or(0).max(0)),
                    _ => {}
                }
                return;
            }
            Dest::Body => {}
        }

        // Flush buffered hex bytes before control words that change state or emit breaks
        if word != "u" {
            self.flush_hex_bytes();
        }

        match word {
            "ansicpg" => {
                if let Some(cp) = param
                    && cp > 0
                {
                    self.codepage = cp as u32;
                }
            }
            "uc" => {
                self.state.uc = param.unwrap_or(1).clamp(0, 8) as usize;
            }
            "u" => {
                self.flush_hex_bytes();
                if let Some(v) = param {
                    let u16_val = (v as i16) as u16;
                    if let Some(ch) = char::from_u32(u32::from(u16_val)) {
                        let mut buf = [0u8; 4];
                        self.push_text_str(ch.encode_utf8(&mut buf));
                    }
                    self.unicode_skip = self.state.uc;
                }
            }
            // Character formatting
            "plain" => {
                self.state.bold = false;
                self.state.italic = false;
                self.state.underline = false;
                self.state.strike = false;
                self.state.fs_half_pt = 22;
                self.state.color_idx = 0;
            }
            "b" => self.state.bold = param != Some(0),
            "i" => self.state.italic = param != Some(0),
            "ul" => self.state.underline = param != Some(0),
            "ulnone" => self.state.underline = false,
            "strike" => self.state.strike = param != Some(0),
            "fs" => {
                if let Some(sz) = param
                    && sz > 0
                {
                    self.state.fs_half_pt = sz.clamp(4, 288);
                }
            }
            "f" => {
                if let Some(id) = param {
                    self.state.font_idx = id;
                }
            }
            "cf" => {
                if let Some(id) = param {
                    self.state.color_idx = id.max(0);
                }
            }
            // Paragraph formatting
            "pard" => {
                self.ppr = ParaProps::default();
                self.in_table = false;
            }
            "ql" => self.ppr.jc = Some(Alignment::Left),
            "qc" => self.ppr.jc = Some(Alignment::Center),
            "qr" => self.ppr.jc = Some(Alignment::Right),
            "qj" => self.ppr.jc = Some(Alignment::Both),
            "sb" => self.ppr.space_before_twips = param.map(|v| v.max(0)),
            "sa" => self.ppr.space_after_twips = param.map(|v| v.max(0)),
            "li" => self.ppr.indent_left_twips = param,
            "ri" => self.ppr.indent_right_twips = param,
            "fi" => self.ppr.indent_first_line_twips = param,
            "par" => self.flush_paragraph(),
            "line" => {
                self.cur_runs.push(ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Break(BreakKind::Line),
                }));
            }
            "page" => {
                self.cur_runs.push(ParaItem::Run(Run {
                    rpr: RunProps::default(),
                    content: RunContent::Break(BreakKind::Page),
                }));
            }
            "tab" => {
                self.cur_runs.push(ParaItem::Run(Run {
                    rpr: self.current_rpr(),
                    content: RunContent::Tab,
                }));
            }
            // Special typography characters
            "emdash" => self.push_text_str("—"),
            "endash" => self.push_text_str("–"),
            "lquote" => self.push_text_str("‘"),
            "rquote" => self.push_text_str("’"),
            "ldblquote" => self.push_text_str("“"),
            "rdblquote" => self.push_text_str("”"),
            "bullet" => self.push_text_str("•"),
            // Tables
            "trowd" => {
                self.row_cellx.clear();
            }
            "cellx" => {
                if let Some(cx) = param {
                    self.row_cellx.push(cx);
                }
            }
            "intbl" => {
                self.in_table = true;
            }
            "cell" => {
                self.in_table = true;
                self.flush_cell();
            }
            "row" => {
                self.flush_row();
                self.in_table = false;
            }
            // Page setup
            "paperw" => {
                if let Some(v) = param
                    && v > 1000
                {
                    self.section_props.width_twips = v;
                }
            }
            "paperh" => {
                if let Some(v) = param
                    && v > 1000
                {
                    self.section_props.height_twips = v;
                }
            }
            "margl" => {
                if let Some(v) = param
                    && v >= 0
                {
                    self.section_props.margin_left = v;
                }
            }
            "margr" => {
                if let Some(v) = param
                    && v >= 0
                {
                    self.section_props.margin_right = v;
                }
            }
            "margt" => {
                if let Some(v) = param
                    && v >= 0
                {
                    self.section_props.margin_top = v;
                }
            }
            "margb" => {
                if let Some(v) = param
                    && v >= 0
                {
                    self.section_props.margin_bottom = v;
                }
            }
            "landscape" => self.landscape = true,
            _ => {}
        }
    }
}

fn same_run_style(a: &RunProps, b: &RunProps) -> bool {
    a.ascii_font == b.ascii_font
        && a.size_half_pt == b.size_half_pt
        && a.bold == b.bold
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strike == b.strike
        && a.color == b.color
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn parses_rtf_formatting_unicode_cjk_table_and_png_image() {
        let rtf = br#"{\rtf1\ansi\ansicpg936\deff0
{\fonttbl{\f0 Calibri;}{\f1 SimSun;}}
{\colortbl;\red37\green99\blue235;}
\paperw11906\paperh16838\margl1440\margr1440
\pard\qc\b\fs32\cf1\f0 Quarterly Report \u20013?\u25991?\par
\pard\plain\f1\fs22 GBK: \'d6\'d0\'ce\'c4\par
\trowd\cellx3600\cellx7200
\pard\intbl Metric\cell Value\cell\row
\trowd\cellx3600\cellx7200
\pard\intbl Latency\cell 3.2ms\cell\row
\pard{\pict\pngblip\picwgoal1440\pichgoal720 89504e470d0a1a0a}\par
}"#;

        assert!(is_rtf_bytes(rtf));
        let doc = parse_rtf_bytes(rtf).expect("parse rtf");
        let sec = &doc.sections[0];
        assert_eq!(sec.props.width_twips, 11906);
        assert_eq!(sec.props.height_twips, 16838);

        // Paragraph 0: centered, bold, 16pt (#2563EB), Calibri, with Unicode "中文"
        match &sec.blocks[0] {
            Block::Paragraph(p) => {
                assert_eq!(p.ppr.jc, Some(Alignment::Center));
                match &p.items[0] {
                    ParaItem::Run(Run {
                        rpr,
                        content: RunContent::Text(t),
                    }) => {
                        assert_eq!(t, "Quarterly Report 中文");
                        assert_eq!(rpr.bold, Some(true));
                        assert_eq!(rpr.size_half_pt, Some(32));
                        assert_eq!(rpr.color.as_deref(), Some("2563EB"));
                        assert_eq!(rpr.ascii_font.as_deref(), Some("Calibri"));
                    }
                    other => panic!("unexpected item: {other:?}"),
                }
            }
            other => panic!("expected paragraph, got {other:?}"),
        }

        // Paragraph 1: GBK hex bytes \'d6\'d0\'ce\'c4 -> "中文"
        match &sec.blocks[1] {
            Block::Paragraph(p) => {
                let txt: String = p
                    .items
                    .iter()
                    .filter_map(|i| match i {
                        ParaItem::Run(Run {
                            content: RunContent::Text(t),
                            ..
                        }) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(txt, "GBK: 中文");
            }
            other => panic!("expected paragraph, got {other:?}"),
        }

        // Block 2: 2x2 table with explicit 3600-twip columns
        match &sec.blocks[2] {
            Block::Table(t) => {
                assert_eq!(t.grid_cols_twips, vec![3600, 3600]);
                assert_eq!(t.rows.len(), 2);
                assert_eq!(t.rows[1].cells.len(), 2);
            }
            other => panic!("expected table, got {other:?}"),
        }

        // Embedded PNG extracted into doc.media
        assert_eq!(doc.media.len(), 1);
        let (_, png) = doc.media.iter().next().unwrap();
        assert_eq!(png.as_slice(), b"\x89PNG\r\n\x1a\n");
    }
}

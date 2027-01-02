//! Streaming `quick-xml` XLSX ZIP parser (`workbook`, `sharedStrings`, `styles`, `theme`,
//! `worksheets`, `drawings`, `charts`, and `media`).
//!
//! Never constructs a full XML DOM — streams worksheet rows and shared strings directly
//! from ZIP entries so 1M-row workbooks parse cleanly in low memory.

use crate::formula::{refresh_display_texts, shift_formula_refs};
use crate::model::{
    AlignmentDef, BorderDef, BorderSide, BorderStyleKind, CellCoord, CellRange, CellRawValue,
    CellRecord, CellStyleNamed, CellXf, CfRule, CfRuleType, CfvoSpec, ColDef, ColorSpec,
    ConditionalFormatting, DefinedName, DrawingAnchor, DrawingObject, DrawingObjectKind, DxfRecord,
    FillDef, FontDef, FormulaCell, FormulaKind, HorizontalAlign, Hyperlink, PageBreak, PageMargins,
    PageOrder, PageOrientation, PageSetup, PaneState, PivotTableView, PrintOptions, RichRun,
    RowMeta, SharedStringItem, SheetFormatPr, SheetPane, SheetState, SheetView, SparklineAxisType,
    SparklineEmptyCells, SparklineGroup, SparklineItem, SparklineKind, StyleSheet, TableStyleInfo,
    ThemePalette, VerticalAlign, Workbook, Worksheet, WorksheetTable, XlsxError, parse_cell_ref,
    parse_range_ref,
};
use oxpage_chart::{ChartKind, parse_chart_xml};
use oxpage_model::{
    Rgba, SecurityLimits, safe_read_bounded, validate_archive_entry_path, validate_cell_count,
    validate_zip_entry_budget,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use rayon::prelude::*;
use std::collections::HashMap;
use std::io::{BufReader, Cursor};
use zip::ZipArchive;

/// Workbooks with total cells <= this threshold materialize compact SoA cells into `rows`
/// and eagerly populate `display_text`; larger workbooks stay in compact SoA (~19 B/cell)
/// and format visible cells lazily on demand.
const EAGER_DISPLAY_TEXT_THRESHOLD: usize = 50_000;

/// Parse an `.xlsx` file from raw bytes using streaming XML readers.
pub fn parse_xlsx_bytes(bytes: &[u8]) -> Result<Workbook, XlsxError> {
    // Streaming worksheet XML for 1M-row workbooks can expand past 256 MiB without materializing in RAM.
    let limits = SecurityLimits {
        max_entry_uncompressed_bytes: 1024 << 20,
        max_total_uncompressed_bytes: 2048 << 20,
        ..SecurityLimits::default()
    };
    parse_xlsx_bytes_with_limits(bytes, &limits)
}

/// Parse an `.xlsx` file with explicit security/resource limits.
pub fn parse_xlsx_bytes_with_limits(
    bytes: &[u8],
    limits: &SecurityLimits,
) -> Result<Workbook, XlsxError> {
    let mut archive =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| XlsxError::Zip(e.to_string()))?;
    let mut total_uncompressed = 0u64;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| XlsxError::Zip(e.to_string()))?;
        total_uncompressed = validate_zip_entry_budget(
            entry.name(),
            entry.compressed_size(),
            entry.size(),
            i + 1,
            total_uncompressed,
            limits,
        )
        .map_err(|e| XlsxError::Zip(e.to_string()))?;
    }

    let mut wb = Workbook::default();

    // 1. Parse xl/_rels/workbook.xml.rels
    let wb_rels = read_rels_if_present(&mut archive, "xl/_rels/workbook.xml.rels", limits)?;

    // 2. Parse xl/theme/theme*.xml (if linked or at default path)
    let theme_path = wb_rels
        .values()
        .find(|r| r.rel_type.ends_with("/theme"))
        .map(|r| resolve_zip_path("xl", &r.target))
        .unwrap_or_else(|| "xl/theme/theme1.xml".to_string());
    if let Some(theme_bytes) = read_zip_bytes_opt(&mut archive, &theme_path, limits)? {
        wb.theme = parse_theme_xml(&theme_bytes)?;
    }

    // 3. Parse xl/styles.xml
    let styles_path = wb_rels
        .values()
        .find(|r| r.rel_type.ends_with("/styles"))
        .map(|r| resolve_zip_path("xl", &r.target))
        .unwrap_or_else(|| "xl/styles.xml".to_string());
    if let Some(styles_bytes) = read_zip_bytes_opt(&mut archive, &styles_path, limits)? {
        wb.styles = parse_styles_xml(&styles_bytes)?;
    }

    // 4. Stream xl/sharedStrings.xml directly from ZIP entry (bounded by limits)
    let sst_path = wb_rels
        .values()
        .find(|r| r.rel_type.ends_with("/sharedStrings"))
        .map(|r| resolve_zip_path("xl", &r.target))
        .unwrap_or_else(|| "xl/sharedStrings.xml".to_string());
    if let Some(actual_sst) = resolve_zip_entry_name(&archive, &sst_path) {
        let entry = archive
            .by_name(&actual_sst)
            .map_err(|e| XlsxError::Zip(e.to_string()))?;
        let bounded = BoundedRead::new(entry, limits.max_entry_uncompressed_bytes);
        wb.shared_strings = parse_shared_strings_stream(BufReader::new(bounded))?;
    }

    // 5. Parse xl/workbook.xml
    let wb_bytes = read_zip_bytes_opt(&mut archive, "xl/workbook.xml", limits)?
        .ok_or_else(|| XlsxError::MissingPart("xl/workbook.xml".to_string()))?;
    let wb_meta = parse_workbook_xml(&wb_bytes)?;
    wb.date1904 = wb_meta.date1904;
    wb.calc_iterate = wb_meta.calc_iterate;
    wb.calc_iterate_count = wb_meta.calc_iterate_count;
    wb.calc_iterate_delta = wb_meta.calc_iterate_delta;
    wb.defined_names = wb_meta.defined_names;

    // 5b. Parse Office DISPIMG (`xl/cellimages.xml` + `xl/_rels/cellimages.xml.rels`) if present
    let cellimages_path = wb_rels
        .values()
        .find(|r| r.target.to_ascii_lowercase().ends_with("cellimages.xml"))
        .map(|r| resolve_zip_path("xl", &r.target))
        .unwrap_or_else(|| "xl/cellimages.xml".to_string());
    if let Some(ci_bytes) = read_zip_bytes_opt(&mut archive, &cellimages_path, limits)? {
        let ci_rels = read_rels_if_present(&mut archive, &rels_path_for(&cellimages_path), limits)?;
        let ci_dir = parent_dir(&cellimages_path);
        parse_cellimages_xml(
            &ci_bytes,
            &cellimages_path,
            &ci_dir,
            &ci_rels,
            &mut archive,
            limits,
            &mut wb.disp_images,
            &mut wb.media,
        )?;
    }

    // 6. Stream each worksheet + its rels + drawings + charts + tables + pivotTables + comments.
    // Use `rayon` parallel streaming across worksheets when the workbook has multiple sheets!
    let mut pending_chart_refs: Vec<(usize, usize, Vec<ChartSeriesRefs>)> = Vec::new();
    if wb_meta.sheets.len() > 1 {
        let parsed_results: Vec<ParsedSheetResult> = wb_meta
            .sheets
            .par_iter()
            .map(|sheet_meta| {
                let mut local_arch = ZipArchive::new(Cursor::new(bytes))
                    .map_err(|e| XlsxError::Zip(e.to_string()))?;
                parse_single_sheet_from_archive(&mut local_arch, &wb_rels, sheet_meta, limits)
            })
            .collect();
        for res in parsed_results {
            if let Some((ws, local_media, chart_refs)) = res? {
                let sheet_idx = wb.sheets.len();
                wb.sheets.push(ws);
                for (k, v) in local_media {
                    wb.media.entry(k).or_insert(v);
                }
                for (d_idx, srefs) in chart_refs {
                    pending_chart_refs.push((sheet_idx, d_idx, srefs));
                }
            }
        }
    } else if let Some(sheet_meta) = wb_meta.sheets.first()
        && let Some((ws, local_media, chart_refs)) =
            parse_single_sheet_from_archive(&mut archive, &wb_rels, sheet_meta, limits)?
    {
        let sheet_idx = wb.sheets.len();
        wb.sheets.push(ws);
        for (k, v) in local_media {
            wb.media.entry(k).or_insert(v);
        }
        for (d_idx, srefs) in chart_refs {
            pending_chart_refs.push((sheet_idx, d_idx, srefs));
        }
    }

    // Enforce workbook-wide cell budget across all parsed sheets.
    let total_cells: usize = wb.sheets.iter().map(|s| s.cells.len()).sum();
    validate_cell_count(total_cells, limits).map_err(|e| XlsxError::Zip(e.to_string()))?;
    // Only materialize & eagerly compute display_text when total cell count <= 50,000;
    // large workbooks (> 50,000 cells) stay in compact SoA chunks (~19 B/cell) and format lazily!
    if total_cells <= EAGER_DISPLAY_TEXT_THRESHOLD {
        for ws in &mut wb.sheets {
            ws.cells.materialize_compact_to_rows();
        }
        refresh_display_texts(&mut wb);
    }
    if !pending_chart_refs.is_empty() {
        if total_cells <= EAGER_DISPLAY_TEXT_THRESHOLD {
            crate::formula::evaluate_workbook(&mut wb, false);
        }
        resolve_pending_chart_refs(&mut wb, &pending_chart_refs);
    }
    Ok(wb)
}

#[derive(Debug, Clone, Default)]
struct ChartSeriesRefs {
    tx_f: Option<String>,
    cat_f: Option<String>,
    val_f: Option<String>,
    xval_f: Option<String>,
    yval_f: Option<String>,
}

type SheetChartRefs = Vec<(usize, Vec<ChartSeriesRefs>)>;
type ParsedSheetOutput = (Worksheet, HashMap<String, Vec<u8>>, SheetChartRefs);
type ParsedSheetResult = Result<Option<ParsedSheetOutput>, XlsxError>;

fn parse_single_sheet_from_archive(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    wb_rels: &HashMap<String, RelEntry>,
    sheet_meta: &SheetEntryMeta,
    limits: &SecurityLimits,
) -> ParsedSheetResult {
    let sheet_path = wb_rels
        .get(&sheet_meta.rid)
        .map(|r| resolve_zip_path("xl", &r.target))
        .unwrap_or_else(|| format!("xl/worksheets/sheet{}.xml", sheet_meta.sheet_id));

    let Some(actual_sheet_path) = resolve_zip_entry_name(archive, &sheet_path) else {
        return Ok(None);
    };

    let sheet_rels_path = rels_path_for(&actual_sheet_path);
    let sheet_rels = read_rels_if_present(archive, &sheet_rels_path, limits)?;

    let (mut ws, drawing_rids, table_rids) = {
        let entry = archive
            .by_name(&actual_sheet_path)
            .map_err(|e| XlsxError::Zip(e.to_string()))?;
        let bounded = BoundedRead::new(entry, limits.max_entry_uncompressed_bytes);
        parse_worksheet_stream(
            BufReader::new(bounded),
            &actual_sheet_path,
            sheet_meta,
            &sheet_rels,
            limits,
        )?
    };

    let sheet_dir = parent_dir(&sheet_path);
    let mut local_media: HashMap<String, Vec<u8>> = HashMap::new();
    let mut sheet_chart_refs: SheetChartRefs = Vec::new();

    // Load drawings & charts referenced by this worksheet
    for d_rid in drawing_rids {
        if let Some(rel) = sheet_rels.get(&d_rid) {
            let drawing_path = resolve_zip_path(&sheet_dir, &rel.target);
            if let Some(d_bytes) = read_zip_bytes_opt(archive, &drawing_path, limits)? {
                let drawing_rels =
                    read_rels_if_present(archive, &rels_path_for(&drawing_path), limits)?;
                let drawing_dir = parent_dir(&drawing_path);
                let base_idx = ws.drawings.len();
                let (objs, chart_refs) = parse_drawing_xml(
                    &d_bytes,
                    &drawing_path,
                    &drawing_dir,
                    &drawing_rels,
                    archive,
                    limits,
                    &mut local_media,
                )?;
                ws.drawings.extend(objs);
                for (rel_idx, srefs) in chart_refs {
                    sheet_chart_refs.push((base_idx + rel_idx, srefs));
                }
            }
        }
    }

    // Load structured tables (`xl/tables/table*.xml`)
    for t_rid in table_rids {
        if let Some(rel) = sheet_rels.get(&t_rid) {
            let table_path = resolve_zip_path(&sheet_dir, &rel.target);
            if let Some(t_bytes) = read_zip_bytes_opt(archive, &table_path, limits)?
                && let Some(tbl) = parse_table_xml(&t_bytes, &table_path)?
            {
                ws.tables.push(tbl);
            }
        }
    }

    // Load PivotTable cached view metadata (`xl/pivotTables/pivotTable*.xml`) and cell comments (`xl/comments*.xml`)
    let mut rel_entries: Vec<(&String, &RelEntry)> = sheet_rels.iter().collect();
    rel_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (_, rel) in rel_entries {
        if rel.rel_type.ends_with("/pivotTable") {
            let pt_path = resolve_zip_path(&sheet_dir, &rel.target);
            if let Some(pt_bytes) = read_zip_bytes_opt(archive, &pt_path, limits)?
                && let Some(pt) = parse_pivot_table_xml(&pt_bytes, &pt_path)?
            {
                ws.pivot_tables.push(pt);
            }
        } else if rel.rel_type.ends_with("/comments") {
            let c_path = resolve_zip_path(&sheet_dir, &rel.target);
            if let Some(c_bytes) = read_zip_bytes_opt(archive, &c_path, limits)? {
                parse_comments_xml(&c_bytes, &c_path, &mut ws.comments)?;
            }
        }
    }

    Ok(Some((ws, local_media, sheet_chart_refs)))
}

// ============================================================================
// ZIP & Relationship Helpers
// ============================================================================

#[derive(Debug, Clone)]
struct RelEntry {
    rel_type: String,
    target: String,
}

/// Resolve an OPC ZIP entry name with an O(1) exact lookup fast path and an ECMA-376
/// ASCII case-insensitive fallback (handles Windows/Cognos/WPS archives where e.g.
/// `xl/worksheets/Sheet1.xml` pairs with `xl/worksheets/_rels/sheet1.xml.rels`).
fn resolve_zip_entry_name(archive: &ZipArchive<Cursor<&[u8]>>, path: &str) -> Option<String> {
    let norm = path.trim_start_matches('/');
    if archive.index_for_name(norm).is_some() {
        return Some(norm.to_string());
    }
    for name in archive.file_names() {
        if name.eq_ignore_ascii_case(norm) {
            return Some(name.to_string());
        }
    }
    None
}

/// Streaming byte-budget wrapper so malformed ZIP entries whose real decompressed stream
/// exceeds their header size cannot bypass `SecurityLimits::max_entry_uncompressed_bytes`.
struct BoundedRead<R> {
    inner: R,
    read_bytes: u64,
    max_bytes: u64,
}

impl<R> BoundedRead<R> {
    fn new(inner: R, max_bytes: u64) -> Self {
        Self {
            inner,
            read_bytes: 0,
            max_bytes,
        }
    }
}

impl<R: std::io::Read> std::io::Read for BoundedRead<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read_bytes = self.read_bytes.saturating_add(n as u64);
        if self.read_bytes > self.max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "ZIP entry decompressed size exceeds limit ({} bytes)",
                    self.max_bytes
                ),
            ));
        }
        Ok(n)
    }
}

fn read_zip_bytes_opt(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
    limits: &SecurityLimits,
) -> Result<Option<Vec<u8>>, XlsxError> {
    let norm = path.trim_start_matches('/');
    validate_archive_entry_path(norm).map_err(|e| XlsxError::Zip(e.to_string()))?;
    let Some(actual) = resolve_zip_entry_name(archive, norm) else {
        return Ok(None);
    };
    let file = archive
        .by_name(&actual)
        .map_err(|e| XlsxError::Zip(e.to_string()))?;
    let out = safe_read_bounded(file, limits.max_entry_uncompressed_bytes)
        .map_err(|e| XlsxError::Zip(e.to_string()))?;
    Ok(Some(out))
}

fn parent_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn rels_path_for(part_path: &str) -> String {
    match part_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part_path}.rels"),
    }
}

fn resolve_zip_path(base_dir: &str, target: &str) -> String {
    let raw = if let Some(abs) = target.strip_prefix('/') {
        abs.to_string()
    } else if base_dir.is_empty() {
        target.to_string()
    } else {
        format!("{base_dir}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

#[inline]
fn local_name_bytes(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(pos) => &raw[pos + 1..],
        None => raw,
    }
}

fn local_name(raw: &[u8]) -> String {
    String::from_utf8_lossy(local_name_bytes(raw)).into_owned()
}

fn attr_val(e: &BytesStart<'_>, key: &str) -> Option<String> {
    for a in e.attributes().flatten() {
        let k = local_name(a.key.as_ref());
        if k == key {
            let raw = String::from_utf8_lossy(a.value.as_ref());
            let v = match quick_xml::escape::unescape(&raw) {
                Ok(c) => c.into_owned(),
                Err(_) => raw.into_owned(),
            };
            return Some(v);
        }
    }
    None
}

fn attr_bool(e: &BytesStart<'_>, key: &str) -> Option<bool> {
    attr_val(e, key).map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Decode `quick-xml 0.38` `Event::GeneralRef` (both numeric character references like
/// `&#23435;` / `&#x5B8B;` emitted by `openpyxl` and XML named entities `&amp;`, `&lt;`,
/// `&gt;`, `&quot;`, `&apos;`).
fn decode_general_ref(e: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = e.resolve_char_ref() {
        return ch.to_string();
    }
    if let Ok(raw) = e.decode() {
        if let Some(ent) = quick_xml::escape::resolve_xml_entity(&raw) {
            return ent.to_string();
        }
        return format!("&{raw};");
    }
    String::new()
}

fn read_rels_if_present(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    path: &str,
    limits: &SecurityLimits,
) -> Result<HashMap<String, RelEntry>, XlsxError> {
    let Some(bytes) = read_zip_bytes_opt(archive, path, limits)? else {
        return Ok(HashMap::new());
    };
    let mut reader = Reader::from_reader(bytes.as_slice());
    reader.config_mut().trim_text(true);
    let mut map = HashMap::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == "Relationship"
                    && let (Some(id), Some(target)) = (attr_val(&e, "Id"), attr_val(&e, "Target"))
                {
                    let rel_type = attr_val(&e, "Type").unwrap_or_default();
                    map.insert(id, RelEntry { rel_type, target });
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(map)
}

// ============================================================================
// 1. Workbook Metadata (`xl/workbook.xml`)
// ============================================================================

struct SheetEntryMeta {
    name: String,
    sheet_id: u32,
    rid: String,
    state: SheetState,
}

struct WorkbookMeta {
    date1904: bool,
    calc_iterate: bool,
    calc_iterate_count: u32,
    calc_iterate_delta: f64,
    sheets: Vec<SheetEntryMeta>,
    defined_names: Vec<DefinedName>,
}

fn parse_workbook_xml(bytes: &[u8]) -> Result<WorkbookMeta, XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut meta = WorkbookMeta {
        date1904: false,
        calc_iterate: false,
        calc_iterate_count: 100,
        calc_iterate_delta: 0.001,
        sheets: Vec::new(),
        defined_names: Vec::new(),
    };
    let mut cur_dn: Option<DefinedName> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "workbookPr" => {
                        if attr_bool(&e, "date1904") == Some(true) {
                            meta.date1904 = true;
                        }
                    }
                    "calcPr" => {
                        if attr_bool(&e, "iterate") == Some(true) {
                            meta.calc_iterate = true;
                        }
                        if let Some(cnt) =
                            attr_val(&e, "iterateCount").and_then(|v| v.parse::<u32>().ok())
                        {
                            meta.calc_iterate_count = cnt;
                        }
                        if let Some(d) =
                            attr_val(&e, "iterateDelta").and_then(|v| v.parse::<f64>().ok())
                        {
                            meta.calc_iterate_delta = d;
                        }
                    }
                    "sheet" => {
                        meta.sheets.push(parse_sheet_entry(&e));
                    }
                    "definedName" => {
                        let name = attr_val(&e, "name").unwrap_or_default();
                        let local_sheet_id =
                            attr_val(&e, "localSheetId").and_then(|v| v.parse::<usize>().ok());
                        cur_dn = Some(DefinedName {
                            name,
                            local_sheet_id,
                            expr: String::new(),
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "workbookPr" => {
                        if attr_bool(&e, "date1904") == Some(true) {
                            meta.date1904 = true;
                        }
                    }
                    "calcPr" => {
                        if attr_bool(&e, "iterate") == Some(true) {
                            meta.calc_iterate = true;
                        }
                        if let Some(cnt) =
                            attr_val(&e, "iterateCount").and_then(|v| v.parse::<u32>().ok())
                        {
                            meta.calc_iterate_count = cnt;
                        }
                        if let Some(d) =
                            attr_val(&e, "iterateDelta").and_then(|v| v.parse::<f64>().ok())
                        {
                            meta.calc_iterate_delta = d;
                        }
                    }
                    "sheet" => {
                        meta.sheets.push(parse_sheet_entry(&e));
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                if let Some(ref mut dn) = cur_dn {
                    let t = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    dn.expr.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(ref mut dn) = cur_dn {
                    dn.expr.push_str(&decode_general_ref(&e));
                }
            }
            Ok(Event::End(e)) => {
                if local_name(e.name().as_ref()) == "definedName"
                    && let Some(dn) = cur_dn.take()
                {
                    meta.defined_names.push(dn);
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: "xl/workbook.xml".to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(meta)
}

fn parse_sheet_entry(e: &BytesStart<'_>) -> SheetEntryMeta {
    let name = attr_val(e, "name").unwrap_or_else(|| "Sheet".to_string());
    let sheet_id = attr_val(e, "sheetId")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(1);
    let rid = attr_val(e, "id").unwrap_or_default();
    let state = match attr_val(e, "state").as_deref() {
        Some("hidden") => SheetState::Hidden,
        Some("veryHidden") => SheetState::VeryHidden,
        _ => SheetState::Visible,
    };
    SheetEntryMeta {
        name,
        sheet_id,
        rid,
        state,
    }
}

// ============================================================================
// 2. Theme (`xl/theme/theme*.xml`)
// ============================================================================

fn parse_theme_xml(bytes: &[u8]) -> Result<ThemePalette, XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut theme = ThemePalette::default();
    let mut cur_slot: Option<usize> = None;
    let mut in_major_font = false;
    let mut in_minor_font = false;
    let mut buf = Vec::new();

    // SpreadsheetML theme index order (§18.8.19):
    // 0=lt1, 1=dk1, 2=lt2, 3=dk2, 4..9=accent1..6, 10=hlink, 11=folHlink
    let slot_for_tag = |tag: &str| -> Option<usize> {
        match tag {
            "lt1" => Some(0),
            "dk1" => Some(1),
            "lt2" => Some(2),
            "dk2" => Some(3),
            "accent1" => Some(4),
            "accent2" => Some(5),
            "accent3" => Some(6),
            "accent4" => Some(7),
            "accent5" => Some(8),
            "accent6" => Some(9),
            "hlink" => Some(10),
            "folHlink" => Some(11),
            _ => None,
        }
    };

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                if let Some(slot) = slot_for_tag(&tag) {
                    cur_slot = Some(slot);
                } else if tag == "majorFont" {
                    in_major_font = true;
                } else if tag == "minorFont" {
                    in_minor_font = true;
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = local_name(e.name().as_ref());
                if let Some(slot) = cur_slot {
                    let hex = match tag.as_str() {
                        "srgbClr" => attr_val(&e, "val"),
                        "sysClr" => attr_val(&e, "lastClr").or_else(|| attr_val(&e, "val")),
                        _ => None,
                    };
                    if let Some(h) = hex.and_then(|s| Rgba::from_hex(&s))
                        && slot < theme.colors.len()
                    {
                        theme.colors[slot] = h;
                    }
                } else if in_major_font {
                    if tag == "latin" {
                        if let Some(tf) = attr_val(&e, "typeface").filter(|s| !s.is_empty()) {
                            theme.major_latin = Some(tf);
                        }
                    } else if tag == "ea"
                        && let Some(tf) = attr_val(&e, "typeface").filter(|s| !s.is_empty())
                    {
                        theme.major_ea = Some(tf);
                    }
                } else if in_minor_font {
                    if tag == "latin" {
                        if let Some(tf) = attr_val(&e, "typeface").filter(|s| !s.is_empty()) {
                            theme.minor_latin = Some(tf);
                        }
                    } else if tag == "ea"
                        && let Some(tf) = attr_val(&e, "typeface").filter(|s| !s.is_empty())
                    {
                        theme.minor_ea = Some(tf);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                if slot_for_tag(&tag).is_some() {
                    cur_slot = None;
                } else if tag == "majorFont" {
                    in_major_font = false;
                } else if tag == "minorFont" {
                    in_minor_font = false;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: "xl/theme/theme1.xml".to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(theme)
}

// ============================================================================
// 3. Styles (`xl/styles.xml`)
// ============================================================================

/// Parse a SpreadsheetML RGB/ARGB hex color (`RRGGBB` or `AARRGGBB`).
/// SpreadsheetML/openpyxl emit `00RRGGBB` for opaque colors in fills, borders, fonts, and
/// `indexedColors`; SpreadsheetML cell colors are always opaque (`a = 255`).
fn parse_ooxml_rgb(s: &str) -> Option<Rgba> {
    Rgba::from_hex(s).map(|c| c.with_alpha(255))
}

fn parse_color_spec(e: &BytesStart<'_>) -> ColorSpec {
    ColorSpec {
        auto: attr_bool(e, "auto").unwrap_or(false),
        indexed: attr_val(e, "indexed").and_then(|v| v.parse::<u32>().ok()),
        rgb: attr_val(e, "rgb").and_then(|v| parse_ooxml_rgb(&v)),
        theme: attr_val(e, "theme").and_then(|v| v.parse::<u32>().ok()),
        tint: attr_val(e, "tint")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
    }
}

fn parse_alignment(e: &BytesStart<'_>) -> AlignmentDef {
    let raw_rot = attr_val(e, "textRotation")
        .and_then(|v| v.parse::<i16>().ok())
        .unwrap_or(0);
    let text_rotation = if raw_rot == 255 {
        255
    } else if raw_rot > 90 && raw_rot <= 180 {
        90 - raw_rot // -1 .. -90 CW
    } else {
        raw_rot.clamp(-90, 90)
    };
    AlignmentDef {
        horizontal: attr_val(e, "horizontal")
            .map(|s| HorizontalAlign::from_ooxml(&s))
            .unwrap_or(HorizontalAlign::General),
        vertical: attr_val(e, "vertical")
            .map(|s| VerticalAlign::from_ooxml(&s))
            .unwrap_or(VerticalAlign::Bottom),
        wrap_text: attr_bool(e, "wrapText").unwrap_or(false),
        shrink_to_fit: attr_bool(e, "shrinkToFit").unwrap_or(false),
        indent: attr_val(e, "indent")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        text_rotation,
    }
}

fn parse_xf_start(e: &BytesStart<'_>) -> CellXf {
    CellXf {
        num_fmt_id: attr_val(e, "numFmtId")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        font_id: attr_val(e, "fontId")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        fill_id: attr_val(e, "fillId")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        border_id: attr_val(e, "borderId")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        xf_id: attr_val(e, "xfId").and_then(|v| v.parse::<u32>().ok()),
        alignment: None,
        apply_number_format: attr_bool(e, "applyNumberFormat"),
        apply_font: attr_bool(e, "applyFont"),
        apply_fill: attr_bool(e, "applyFill"),
        apply_border: attr_bool(e, "applyBorder"),
        apply_alignment: attr_bool(e, "applyAlignment"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleSection {
    Root,
    Fonts,
    Fills,
    Borders,
    CellStyleXfs,
    CellXfs,
    Dxfs,
    IndexedColors,
}

fn parse_styles_xml(bytes: &[u8]) -> Result<StyleSheet, XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut ss = StyleSheet::default();

    let mut sec = StyleSection::Root;
    let mut cur_font: Option<FontDef> = None;
    let mut cur_fill: Option<FillDef> = None;
    let mut cur_grad_pos: Option<f64> = None;
    let mut cur_border: Option<BorderDef> = None;
    let mut cur_border_side: Option<String> = None;
    let mut cur_xf: Option<CellXf> = None;
    let mut cur_dxf: Option<DxfRecord> = None;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "fonts" => sec = StyleSection::Fonts,
                    "fills" => sec = StyleSection::Fills,
                    "borders" => sec = StyleSection::Borders,
                    "cellStyleXfs" => sec = StyleSection::CellStyleXfs,
                    "cellXfs" => sec = StyleSection::CellXfs,
                    "dxfs" => sec = StyleSection::Dxfs,
                    "indexedColors" => sec = StyleSection::IndexedColors,
                    "dxf" if sec == StyleSection::Dxfs => {
                        cur_dxf = Some(DxfRecord::default());
                    }
                    "font" if matches!(sec, StyleSection::Fonts | StyleSection::Dxfs) => {
                        let mut f = FontDef::default();
                        if sec == StyleSection::Dxfs {
                            f.name.clear();
                            f.size_pt = 0.0;
                        }
                        cur_font = Some(f);
                    }
                    "fill" if matches!(sec, StyleSection::Fills | StyleSection::Dxfs) => {
                        cur_fill = Some(FillDef::None);
                    }
                    "patternFill" if cur_fill.is_some() => {
                        let pt = attr_val(&e, "patternType").unwrap_or_default();
                        cur_fill = Some(FillDef::Pattern {
                            pattern_type: pt,
                            fg: None,
                            bg: None,
                        });
                    }
                    "gradientFill" if cur_fill.is_some() => {
                        let degree = attr_val(&e, "degree")
                            .and_then(|v| v.parse::<f64>().ok())
                            .unwrap_or(0.0);
                        let kind = attr_val(&e, "type").unwrap_or_else(|| "linear".to_string());
                        cur_fill = Some(FillDef::Gradient {
                            degree,
                            kind,
                            stops: Vec::new(),
                        });
                    }
                    "stop" if matches!(cur_fill, Some(FillDef::Gradient { .. })) => {
                        cur_grad_pos = attr_val(&e, "position").and_then(|v| v.parse::<f64>().ok());
                    }
                    "border" if matches!(sec, StyleSection::Borders | StyleSection::Dxfs) => {
                        let bd = BorderDef {
                            diagonal_up: attr_bool(&e, "diagonalUp").unwrap_or(false),
                            diagonal_down: attr_bool(&e, "diagonalDown").unwrap_or(false),
                            ..BorderDef::default()
                        };
                        cur_border = Some(bd);
                    }
                    "left" | "right" | "top" | "bottom" | "diagonal" if cur_border.is_some() => {
                        let style = attr_val(&e, "style")
                            .map(|s| BorderStyleKind::from_ooxml(&s))
                            .unwrap_or(BorderStyleKind::None);
                        if let Some(ref mut bd) = cur_border {
                            let side = match tag.as_str() {
                                "left" => &mut bd.left,
                                "right" => &mut bd.right,
                                "top" => &mut bd.top,
                                "bottom" => &mut bd.bottom,
                                _ => &mut bd.diagonal,
                            };
                            side.style = style;
                        }
                        cur_border_side = Some(tag);
                    }
                    "xf" if matches!(sec, StyleSection::CellStyleXfs | StyleSection::CellXfs) => {
                        cur_xf = Some(parse_xf_start(&e));
                    }
                    _ => {
                        handle_style_leaf(
                            &tag,
                            &e,
                            sec,
                            &mut ss,
                            &mut cur_font,
                            &mut cur_fill,
                            cur_grad_pos,
                            &mut cur_border,
                            cur_border_side.as_deref(),
                            &mut cur_xf,
                            &mut cur_dxf,
                        );
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "xf" if matches!(sec, StyleSection::CellStyleXfs | StyleSection::CellXfs) => {
                        let xf = parse_xf_start(&e);
                        if sec == StyleSection::CellStyleXfs {
                            ss.cell_style_xfs.push(xf);
                        } else {
                            ss.cell_xfs.push(xf);
                        }
                    }
                    "font" if sec == StyleSection::Fonts => ss.fonts.push(FontDef::default()),
                    "fill" if sec == StyleSection::Fills => ss.fills.push(FillDef::None),
                    "border" if sec == StyleSection::Borders => {
                        ss.borders.push(BorderDef::default())
                    }
                    "dxf" if sec == StyleSection::Dxfs => ss.dxfs.push(DxfRecord::default()),
                    "patternFill" if cur_fill.is_some() => {
                        let pt = attr_val(&e, "patternType").unwrap_or_default();
                        cur_fill = Some(FillDef::Pattern {
                            pattern_type: pt,
                            fg: None,
                            bg: None,
                        });
                    }
                    "left" | "right" | "top" | "bottom" | "diagonal" if cur_border.is_some() => {
                        let style = attr_val(&e, "style")
                            .map(|s| BorderStyleKind::from_ooxml(&s))
                            .unwrap_or(BorderStyleKind::None);
                        if let Some(ref mut bd) = cur_border {
                            let side = match tag.as_str() {
                                "left" => &mut bd.left,
                                "right" => &mut bd.right,
                                "top" => &mut bd.top,
                                "bottom" => &mut bd.bottom,
                                _ => &mut bd.diagonal,
                            };
                            side.style = style;
                        }
                    }
                    _ => {
                        handle_style_leaf(
                            &tag,
                            &e,
                            sec,
                            &mut ss,
                            &mut cur_font,
                            &mut cur_fill,
                            cur_grad_pos,
                            &mut cur_border,
                            cur_border_side.as_deref(),
                            &mut cur_xf,
                            &mut cur_dxf,
                        );
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "fonts" | "fills" | "borders" | "cellStyleXfs" | "cellXfs" | "dxfs"
                    | "indexedColors" => sec = StyleSection::Root,
                    "font" => {
                        if let Some(f) = cur_font.take() {
                            if let Some(ref mut dxf) = cur_dxf {
                                dxf.font = Some(f);
                            } else {
                                ss.fonts.push(f);
                            }
                        }
                    }
                    "fill" => {
                        if let Some(fl) = cur_fill.take() {
                            if let Some(ref mut dxf) = cur_dxf {
                                dxf.fill = Some(fl);
                            } else {
                                ss.fills.push(fl);
                            }
                        }
                    }
                    "stop" => cur_grad_pos = None,
                    "border" => {
                        if let Some(bd) = cur_border.take() {
                            if let Some(ref mut dxf) = cur_dxf {
                                dxf.border = Some(bd);
                            } else {
                                ss.borders.push(bd);
                            }
                        }
                    }
                    "left" | "right" | "top" | "bottom" | "diagonal" => cur_border_side = None,
                    "xf" => {
                        if let Some(xf) = cur_xf.take() {
                            if sec == StyleSection::CellStyleXfs {
                                ss.cell_style_xfs.push(xf);
                            } else {
                                ss.cell_xfs.push(xf);
                            }
                        }
                    }
                    "dxf" => {
                        if let Some(dxf) = cur_dxf.take() {
                            ss.dxfs.push(dxf);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: "xl/styles.xml".to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(ss)
}

#[allow(clippy::too_many_arguments)]
fn handle_style_leaf(
    tag: &str,
    e: &BytesStart<'_>,
    sec: StyleSection,
    ss: &mut StyleSheet,
    cur_font: &mut Option<FontDef>,
    cur_fill: &mut Option<FillDef>,
    cur_grad_pos: Option<f64>,
    cur_border: &mut Option<BorderDef>,
    cur_border_side: Option<&str>,
    cur_xf: &mut Option<CellXf>,
    cur_dxf: &mut Option<DxfRecord>,
) {
    match tag {
        "numFmt" => {
            if let (Some(id), Some(code)) = (
                attr_val(e, "numFmtId").and_then(|v| v.parse::<u32>().ok()),
                attr_val(e, "formatCode"),
            ) {
                if let Some(dxf) = cur_dxf {
                    dxf.num_fmt = Some((id, code));
                } else {
                    ss.num_fmts.insert(id, code);
                }
            }
        }
        "cellStyle" => {
            let name = attr_val(e, "name").unwrap_or_default();
            let xf_id = attr_val(e, "xfId")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let builtin_id = attr_val(e, "builtinId").and_then(|v| v.parse::<u32>().ok());
            ss.cell_styles.push(CellStyleNamed {
                name,
                xf_id,
                builtin_id,
            });
        }
        "rgbColor" if sec == StyleSection::IndexedColors => {
            if let Some(c) = attr_val(e, "rgb").and_then(|s| parse_ooxml_rgb(&s)) {
                ss.indexed_colors.push(c);
            }
        }
        "alignment" => {
            let al = parse_alignment(e);
            if let Some(xf) = cur_xf {
                xf.alignment = Some(al);
            } else if let Some(dxf) = cur_dxf {
                dxf.alignment = Some(al);
            }
        }
        // Font properties
        "name" | "rFont" if cur_font.is_some() => {
            if let (Some(f), Some(v)) = (cur_font, attr_val(e, "val")) {
                f.name = v;
            }
        }
        "sz" if cur_font.is_some() => {
            if let (Some(f), Some(v)) = (
                cur_font,
                attr_val(e, "val").and_then(|s| s.parse::<f64>().ok()),
            ) {
                f.size_pt = v;
            }
        }
        "b" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.bold = attr_bool(e, "val").unwrap_or(true);
            }
        }
        "i" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.italic = attr_bool(e, "val").unwrap_or(true);
            }
        }
        "u" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.underline = attr_val(e, "val").as_deref() != Some("none");
            }
        }
        "strike" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.strike = attr_bool(e, "val").unwrap_or(true);
            }
        }
        "scheme" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.scheme = attr_val(e, "val");
            }
        }
        "vertAlign" if cur_font.is_some() => {
            if let Some(f) = cur_font {
                f.vert_align = attr_val(e, "val");
            }
        }
        // Color tags inside font, border, or gradient stop
        "color" => {
            let cs = parse_color_spec(e);
            if let Some(f) = cur_font {
                f.color = Some(cs);
            } else if let (Some(bd), Some(side_name)) = (cur_border, cur_border_side) {
                let side: &mut BorderSide = match side_name {
                    "left" => &mut bd.left,
                    "right" => &mut bd.right,
                    "top" => &mut bd.top,
                    "bottom" => &mut bd.bottom,
                    _ => &mut bd.diagonal,
                };
                side.color = Some(cs);
            } else if let Some(FillDef::Gradient { stops, .. }) = cur_fill
                && let Some(pos) = cur_grad_pos
            {
                stops.push((pos, cs));
            }
        }
        "fgColor" => {
            if let Some(FillDef::Pattern { fg, .. }) = cur_fill {
                *fg = Some(parse_color_spec(e));
            }
        }
        "bgColor" => {
            if let Some(FillDef::Pattern { bg, .. }) = cur_fill {
                *bg = Some(parse_color_spec(e));
            }
        }
        _ => {}
    }
}

// ============================================================================
// 4. Streaming Shared Strings (`xl/sharedStrings.xml`)
// ============================================================================

fn parse_shared_strings_stream<R: std::io::BufRead>(
    reader_src: R,
) -> Result<Vec<SharedStringItem>, XlsxError> {
    let mut reader = Reader::from_reader(reader_src);
    reader.config_mut().trim_text(false);

    let mut items = Vec::new();
    let mut in_si = false;
    let mut in_r = false;
    let mut in_rpr = false;
    let mut in_t = false;
    let mut in_rph = false;

    let mut plain_buf = String::new();
    let mut runs: Vec<RichRun> = Vec::new();
    let mut cur_run = RichRun::default();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "si" => {
                        in_si = true;
                        plain_buf.clear();
                        runs.clear();
                    }
                    "rPh" => in_rph = true,
                    "r" if in_si && !in_rph => {
                        in_r = true;
                        cur_run = RichRun::default();
                    }
                    "rPr" if in_r => in_rpr = true,
                    "t" if in_si && !in_rph => in_t = true,
                    _ if in_rpr => apply_rich_rpr(&tag, &e, &mut cur_run),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_rpr {
                    let tag = local_name(e.name().as_ref());
                    apply_rich_rpr(&tag, &e, &mut cur_run);
                }
            }
            Ok(Event::Text(e)) if in_t => {
                let txt = e.xml_content().map_or_else(
                    |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                    |c| c.into_owned(),
                );
                plain_buf.push_str(&txt);
                if in_r {
                    cur_run.text.push_str(&txt);
                }
            }
            Ok(Event::GeneralRef(e)) if in_t => {
                let txt = decode_general_ref(&e);
                plain_buf.push_str(&txt);
                if in_r {
                    cur_run.text.push_str(&txt);
                }
            }
            Ok(Event::CData(e)) if in_t => {
                let txt = String::from_utf8_lossy(e.as_ref()).into_owned();
                plain_buf.push_str(&txt);
                if in_r {
                    cur_run.text.push_str(&txt);
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "rPh" => in_rph = false,
                    "t" => in_t = false,
                    "rPr" => in_rpr = false,
                    "r" if in_r => {
                        in_r = false;
                        runs.push(std::mem::take(&mut cur_run));
                    }
                    "si" if in_si => {
                        in_si = false;
                        let rich = if runs.is_empty() {
                            None
                        } else {
                            Some(std::mem::take(&mut runs))
                        };
                        items.push(SharedStringItem {
                            plain: std::mem::take(&mut plain_buf),
                            rich,
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: "xl/sharedStrings.xml".to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(items)
}

fn apply_rich_rpr(tag: &str, e: &BytesStart<'_>, run: &mut RichRun) {
    match tag {
        "rFont" | "name" => run.font_name = attr_val(e, "val"),
        "sz" => run.font_size_pt = attr_val(e, "val").and_then(|v| v.parse::<f64>().ok()),
        "b" => run.bold = Some(attr_bool(e, "val").unwrap_or(true)),
        "i" => run.italic = Some(attr_bool(e, "val").unwrap_or(true)),
        "u" => run.underline = Some(attr_val(e, "val").as_deref() != Some("none")),
        "strike" => run.strike = Some(attr_bool(e, "val").unwrap_or(true)),
        "color" => run.color = Some(parse_color_spec(e)),
        _ => {}
    }
}

// ============================================================================
// 5. Streaming Worksheet (`xl/worksheets/sheet*.xml`)
// ============================================================================

const CELL_TYPE_NUM: u8 = 0;
const CELL_TYPE_SHARED_STRING: u8 = 1;
const CELL_TYPE_FORMULA_STR: u8 = 2;
const CELL_TYPE_INLINE_STR: u8 = 3;
const CELL_TYPE_BOOL: u8 = 4;
const CELL_TYPE_ERROR: u8 = 5;

struct CurCellState {
    coord: CellCoord,
    style_id: u32,
    cell_type: u8,
    formula: Option<FormulaCell>,
    has_v: bool,
    inline_text: String,
    inline_runs: Vec<RichRun>,
}

/// Zero-allocation fast attribute parser for hot `<c r="..." s="..." t="..."/>` elements.
fn parse_cell_start_attrs(
    e: &BytesStart<'_>,
    cur_row_idx: u32,
    next_col_idx: u32,
) -> (CellCoord, u32, u8) {
    let mut coord: Option<CellCoord> = None;
    let mut style_id: u32 = 0;
    let mut cell_type: u8 = CELL_TYPE_NUM;

    for a in e.attributes().flatten() {
        match local_name_bytes(a.key.as_ref()) {
            b"r" => {
                if let Ok(s) = std::str::from_utf8(a.value.as_ref())
                    && let Some((c, _, _)) = parse_cell_ref(s)
                {
                    coord = Some(c);
                }
            }
            b"s" => {
                if let Ok(s) = std::str::from_utf8(a.value.as_ref())
                    && let Ok(v) = s.parse::<u32>()
                {
                    style_id = v;
                }
            }
            b"t" => {
                cell_type = match a.value.as_ref() {
                    b"s" => CELL_TYPE_SHARED_STRING,
                    b"str" => CELL_TYPE_FORMULA_STR,
                    b"inlineStr" => CELL_TYPE_INLINE_STR,
                    b"b" => CELL_TYPE_BOOL,
                    b"e" => CELL_TYPE_ERROR,
                    _ => CELL_TYPE_NUM,
                };
            }
            _ => {}
        }
    }
    (
        coord.unwrap_or_else(|| CellCoord::new(cur_row_idx, next_col_idx)),
        style_id,
        cell_type,
    )
}

/// Zero-allocation fast attribute parser for hot `<row r="..." ht="..." customHeight="..." hidden="..."/>`.
fn parse_row_attrs(
    e: &BytesStart<'_>,
    prev_row_idx: u32,
    has_prev: bool,
) -> (u32, Option<f64>, bool, bool, Option<u32>) {
    let mut r_1: Option<u32> = None;
    let mut ht: Option<f64> = None;
    let mut custom_height = false;
    let mut hidden = false;
    let mut custom_format = false;
    let mut style_raw: Option<u32> = None;

    for a in e.attributes().flatten() {
        let Ok(val) = std::str::from_utf8(a.value.as_ref()) else {
            continue;
        };
        match local_name_bytes(a.key.as_ref()) {
            b"r" => r_1 = val.parse::<u32>().ok(),
            b"ht" => ht = val.parse::<f64>().ok(),
            b"customHeight" => custom_height = val == "1" || val.eq_ignore_ascii_case("true"),
            b"hidden" => hidden = val == "1" || val.eq_ignore_ascii_case("true"),
            b"customFormat" => custom_format = val == "1" || val.eq_ignore_ascii_case("true"),
            b"s" => style_raw = val.parse::<u32>().ok(),
            _ => {}
        }
    }
    let row_idx = match r_1 {
        Some(r) => r.saturating_sub(1),
        None if has_prev => prev_row_idx + 1,
        None => 0,
    };
    let style = if custom_format { style_raw } else { None };
    (row_idx, ht, custom_height, hidden, style)
}

struct CurCfRuleBuilder {
    rule_kind_str: String,
    operator: String,
    priority: i32,
    stop_if_true: bool,
    dxf_id: Option<usize>,
    rank: u32,
    percent: bool,
    bottom: bool,
    above: bool,
    equal_average: bool,
    std_dev: Option<i32>,
    text: String,
    show_value: bool,
    reverse: bool,
    icon_set: String,
    formulas: Vec<String>,
    cfvos: Vec<CfvoSpec>,
    colors: Vec<ColorSpec>,
}

impl CurCfRuleBuilder {
    fn build(self) -> CfRule {
        let rule_type = match self.rule_kind_str.as_str() {
            "cellIs" => CfRuleType::CellIs {
                operator: self.operator,
                formulas: self.formulas,
            },
            "duplicateValues" => CfRuleType::DuplicateValues,
            "uniqueValues" => CfRuleType::UniqueValues,
            "top10" => CfRuleType::Top10 {
                rank: self.rank,
                percent: self.percent,
                bottom: self.bottom,
            },
            "aboveAverage" => CfRuleType::AboveAverage {
                above: self.above,
                equal_average: self.equal_average,
                std_dev: self.std_dev,
            },
            "dataBar" => CfRuleType::DataBar {
                color: self.colors.into_iter().next(),
                points: self.cfvos,
                show_value: self.show_value,
            },
            "colorScale" => CfRuleType::ColorScale {
                points: self.cfvos,
                colors: self.colors,
            },
            "iconSet" => CfRuleType::IconSet {
                icon_set: self.icon_set,
                show_value: self.show_value,
                reverse: self.reverse,
                points: self.cfvos,
            },
            "containsText" => CfRuleType::ContainsText { text: self.text },
            "containsBlanks" => CfRuleType::ContainsBlanks,
            "notContainsBlanks" => CfRuleType::NotContainsBlanks,
            _ => CfRuleType::Expression {
                formula: self.formulas.into_iter().next().unwrap_or_default(),
            },
        };
        CfRule {
            rule_type,
            priority: self.priority,
            stop_if_true: self.stop_if_true,
            dxf_id: self.dxf_id,
        }
    }
}

fn parse_worksheet_stream<R: std::io::BufRead>(
    reader_src: R,
    part_path: &str,
    meta: &SheetEntryMeta,
    sheet_rels: &HashMap<String, RelEntry>,
    limits: &SecurityLimits,
) -> Result<(Worksheet, Vec<String>, Vec<String>), XlsxError> {
    let mut reader = Reader::from_reader(reader_src);
    reader.config_mut().trim_text(false);

    let mut ws = Worksheet {
        name: meta.name.clone(),
        sheet_id: meta.sheet_id,
        state: meta.state,
        ..Worksheet::default()
    };
    let mut drawing_rids: Vec<String> = Vec::new();
    let mut table_rids: Vec<String> = Vec::new();

    let mut cur_row_idx: u32 = 0;
    let mut seen_any_row = false;
    let mut next_col_idx: u32 = 0;
    let mut cur_cell: Option<CurCellState> = None;
    let mut v_buf = String::with_capacity(32);
    let mut in_f = false;
    let mut in_v = false;
    let mut in_is = false;
    let mut in_is_r = false;
    let mut in_is_rpr = false;
    let mut in_t = false;
    let mut cur_is_run = RichRun::default();

    let mut cur_cf: Option<ConditionalFormatting> = None;
    let mut cur_cf_rule: Option<CurCfRuleBuilder> = None;
    let mut in_cf_formula = false;
    let mut cf_formula_buf = String::new();

    let mut in_row_breaks = false;
    let mut in_col_breaks = false;
    let mut cur_hf_tag: Option<String> = None;
    let mut hf_buf = String::new();

    let mut cur_sp_group: Option<SparklineGroup> = None;
    let mut cur_sp_item: Option<(String, String)> = None;
    let mut in_sp_f = false;
    let mut in_sp_sqref = false;

    let mut buf = Vec::with_capacity(512);

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let tag_bytes = local_name_bytes(qname.as_ref());
                match tag_bytes {
                    b"c" => {
                        let (coord, style_id, cell_type) =
                            parse_cell_start_attrs(&e, cur_row_idx, next_col_idx);
                        next_col_idx = coord.col + 1;
                        v_buf.clear();
                        cur_cell = Some(CurCellState {
                            coord,
                            style_id,
                            cell_type,
                            formula: None,
                            has_v: false,
                            inline_text: String::new(),
                            inline_runs: Vec::new(),
                        });
                    }
                    b"v" if cur_cell.is_some() => {
                        in_v = true;
                        v_buf.clear();
                        if let Some(ref mut cell) = cur_cell {
                            cell.has_v = true;
                        }
                    }
                    b"row" => {
                        let (r_idx, ht, custom_height, hidden, style) =
                            parse_row_attrs(&e, cur_row_idx, seen_any_row);
                        cur_row_idx = r_idx;
                        seen_any_row = true;
                        next_col_idx = 0;
                        let is_redundant_default = !custom_height
                            && !hidden
                            && style.is_none()
                            && ht.is_none_or(|h| {
                                ws.format_pr.default_row_height > 0.0
                                    && (h - ws.format_pr.default_row_height).abs() <= 1e-6
                            });
                        if !is_redundant_default {
                            ws.row_meta.insert(
                                cur_row_idx,
                                RowMeta {
                                    height_pt: ht,
                                    custom_height,
                                    hidden,
                                    style,
                                },
                            );
                        }
                    }
                    b"f" if cur_cell.is_some() => {
                        in_f = true;
                        if let Some(ref mut cell) = cur_cell {
                            cell.formula = Some(parse_formula_attrs(&e));
                        }
                    }
                    b"f" if cur_sp_item.is_some() => {
                        in_sp_f = true;
                    }
                    b"sqref" if cur_sp_item.is_some() => {
                        in_sp_sqref = true;
                    }
                    b"sparklineGroup" => {
                        cur_sp_group = Some(parse_sparkline_group_attrs(&e));
                    }
                    b"sparkline" if cur_sp_group.is_some() => {
                        cur_sp_item = Some((String::new(), String::new()));
                    }
                    _ if cur_sp_group.is_some()
                        && cur_sp_group
                            .as_mut()
                            .is_some_and(|g| apply_sparkline_color(tag_bytes, &e, g)) => {}
                    b"is" if cur_cell.is_some() => in_is = true,
                    b"r" if in_is => {
                        in_is_r = true;
                        cur_is_run = RichRun::default();
                    }
                    b"rPr" if in_is_r => in_is_rpr = true,
                    b"t" if in_is => in_t = true,
                    _ if in_is_rpr => {
                        let tag = String::from_utf8_lossy(tag_bytes);
                        apply_rich_rpr(&tag, &e, &mut cur_is_run);
                    }
                    b"pageSetUpPr" => {
                        if attr_bool(&e, "fitToPage") == Some(true) {
                            ws.page_setup.fit_to_page = true;
                        }
                    }
                    b"dimension" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.dimension = Some(r);
                        }
                    }
                    b"sheetView" => {
                        apply_sheet_view_attrs(&e, &mut ws.view);
                    }
                    b"pane" => {
                        ws.view.pane = Some(parse_pane(&e));
                    }
                    b"sheetFormatPr" => {
                        apply_sheet_format_pr(&e, &mut ws.format_pr);
                    }
                    b"col" => {
                        if let Some(cd) = parse_col_def(&e) {
                            ws.cols.push(cd);
                        }
                    }
                    b"mergeCell" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.merge_cells.push(r);
                        }
                    }
                    b"autoFilter" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.auto_filter = Some(r);
                        }
                    }
                    b"conditionalFormatting" => {
                        let sqref: Vec<CellRange> = attr_val(&e, "sqref")
                            .unwrap_or_default()
                            .split_whitespace()
                            .filter_map(parse_range_ref)
                            .collect();
                        cur_cf = Some(ConditionalFormatting {
                            sqref,
                            rules: Vec::new(),
                        });
                    }
                    b"cfRule" if cur_cf.is_some() => {
                        cur_cf_rule = Some(parse_cf_rule_attrs(&e));
                    }
                    b"formula" if cur_cf_rule.is_some() => {
                        in_cf_formula = true;
                        cf_formula_buf.clear();
                    }
                    b"dataBar" => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.show_value = attr_bool(&e, "showValue").unwrap_or(true);
                        }
                    }
                    b"iconSet" => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.icon_set = attr_val(&e, "iconSet")
                                .unwrap_or_else(|| "3TrafficLights1".to_string());
                            r.show_value = attr_bool(&e, "showValue").unwrap_or(true);
                            r.reverse = attr_bool(&e, "reverse").unwrap_or(false);
                        }
                    }
                    b"cfvo" => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.cfvos.push(CfvoSpec {
                                kind: attr_val(&e, "type").unwrap_or_default(),
                                val: attr_val(&e, "val"),
                            });
                        }
                    }
                    b"color" if cur_cf_rule.is_some() => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.colors.push(parse_color_spec(&e));
                        }
                    }
                    b"hyperlink" => {
                        if let Some(hl) = parse_hyperlink(&e, sheet_rels) {
                            ws.hyperlinks.push(hl);
                        }
                    }
                    b"pageMargins" => apply_page_margins(&e, &mut ws.page_margins),
                    b"pageSetup" => apply_page_setup(&e, &mut ws.page_setup),
                    b"printOptions" => apply_print_options(&e, &mut ws.print_options),
                    b"rowBreaks" => in_row_breaks = true,
                    b"colBreaks" => in_col_breaks = true,
                    b"brk" => {
                        let pb = parse_page_break(&e);
                        if in_row_breaks {
                            ws.row_breaks.push(pb);
                        } else if in_col_breaks {
                            ws.col_breaks.push(pb);
                        }
                    }
                    b"headerFooter" => {
                        ws.header_footer.different_odd_even =
                            attr_bool(&e, "differentOddEven").unwrap_or(false);
                        ws.header_footer.different_first =
                            attr_bool(&e, "differentFirst").unwrap_or(false);
                    }
                    b"oddHeader" | b"oddFooter" | b"evenHeader" | b"evenFooter"
                    | b"firstHeader" | b"firstFooter" => {
                        cur_hf_tag = Some(String::from_utf8_lossy(tag_bytes).into_owned());
                        hf_buf.clear();
                    }
                    b"drawing" => {
                        if let Some(rid) = attr_val(&e, "id") {
                            drawing_rids.push(rid);
                        }
                    }
                    b"tablePart" => {
                        if let Some(rid) = attr_val(&e, "id") {
                            table_rids.push(rid);
                        }
                    }
                    _ if cur_sp_group.is_some()
                        && cur_sp_group
                            .as_mut()
                            .is_some_and(|g| apply_sparkline_color(tag_bytes, &e, g)) => {}
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let tag_bytes = local_name_bytes(qname.as_ref());
                match tag_bytes {
                    b"c" => {
                        let (coord, style_id, _) =
                            parse_cell_start_attrs(&e, cur_row_idx, next_col_idx);
                        next_col_idx = coord.col + 1;
                        if style_id != 0 {
                            ws.cells.insert_compact(
                                coord.row,
                                coord.col,
                                style_id,
                                CellRawValue::Empty,
                            );
                            if ws.cells.len() > limits.max_cells {
                                validate_cell_count(ws.cells.len(), limits)
                                    .map_err(|e| XlsxError::Zip(e.to_string()))?;
                            }
                        }
                    }
                    b"row" => {
                        let (r_idx, ht, custom_height, hidden, style) =
                            parse_row_attrs(&e, cur_row_idx, seen_any_row);
                        cur_row_idx = r_idx;
                        seen_any_row = true;
                        let is_redundant_default = !custom_height
                            && !hidden
                            && style.is_none()
                            && ht.is_none_or(|h| {
                                ws.format_pr.default_row_height > 0.0
                                    && (h - ws.format_pr.default_row_height).abs() <= 1e-6
                            });
                        if !is_redundant_default {
                            ws.row_meta.insert(
                                cur_row_idx,
                                RowMeta {
                                    height_pt: ht,
                                    custom_height,
                                    hidden,
                                    style,
                                },
                            );
                        }
                    }
                    b"f" if cur_cell.is_some() => {
                        // Self-closing shared formula slave `<f t="shared" si="0"/>`
                        if let Some(ref mut cell) = cur_cell {
                            cell.formula = Some(parse_formula_attrs(&e));
                        }
                    }
                    _ if in_is_rpr => {
                        let tag = String::from_utf8_lossy(tag_bytes);
                        apply_rich_rpr(&tag, &e, &mut cur_is_run);
                    }
                    b"pageSetUpPr" => {
                        if attr_bool(&e, "fitToPage") == Some(true) {
                            ws.page_setup.fit_to_page = true;
                        }
                    }
                    b"dimension" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.dimension = Some(r);
                        }
                    }
                    b"sheetView" => apply_sheet_view_attrs(&e, &mut ws.view),
                    b"pane" => ws.view.pane = Some(parse_pane(&e)),
                    b"sheetFormatPr" => apply_sheet_format_pr(&e, &mut ws.format_pr),
                    b"col" => {
                        if let Some(cd) = parse_col_def(&e) {
                            ws.cols.push(cd);
                        }
                    }
                    b"mergeCell" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.merge_cells.push(r);
                        }
                    }
                    b"autoFilter" => {
                        if let Some(r) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                            ws.auto_filter = Some(r);
                        }
                    }
                    b"cfRule" if cur_cf.is_some() => {
                        let rule = parse_cf_rule_attrs(&e).build();
                        if let Some(ref mut cf) = cur_cf {
                            cf.rules.push(rule);
                        }
                    }
                    b"cfvo" if cur_cf_rule.is_some() => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.cfvos.push(CfvoSpec {
                                kind: attr_val(&e, "type").unwrap_or_default(),
                                val: attr_val(&e, "val"),
                            });
                        }
                    }
                    b"color" if cur_cf_rule.is_some() => {
                        if let Some(ref mut r) = cur_cf_rule {
                            r.colors.push(parse_color_spec(&e));
                        }
                    }
                    b"hyperlink" => {
                        if let Some(hl) = parse_hyperlink(&e, sheet_rels) {
                            ws.hyperlinks.push(hl);
                        }
                    }
                    b"pageMargins" => apply_page_margins(&e, &mut ws.page_margins),
                    b"pageSetup" => apply_page_setup(&e, &mut ws.page_setup),
                    b"printOptions" => apply_print_options(&e, &mut ws.print_options),
                    b"brk" => {
                        let pb = parse_page_break(&e);
                        if in_row_breaks {
                            ws.row_breaks.push(pb);
                        } else if in_col_breaks {
                            ws.col_breaks.push(pb);
                        }
                    }
                    b"drawing" => {
                        if let Some(rid) = attr_val(&e, "id") {
                            drawing_rids.push(rid);
                        }
                    }
                    b"tablePart" => {
                        if let Some(rid) = attr_val(&e, "id") {
                            table_rids.push(rid);
                        }
                    }
                    _ if cur_sp_group.is_some()
                        && cur_sp_group
                            .as_mut()
                            .is_some_and(|g| apply_sparkline_color(tag_bytes, &e, g)) => {}
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                if in_v {
                    // Fast path for `<v>` numeric/SST text without unnecessary allocation
                    if let Ok(raw_s) = std::str::from_utf8(e.as_ref())
                        && !raw_s.contains('&')
                    {
                        v_buf.push_str(raw_s);
                    } else {
                        let txt = e.xml_content().map_or_else(
                            |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                            |c| c.into_owned(),
                        );
                        v_buf.push_str(&txt);
                    }
                } else if in_f {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    if let Some(ref mut cell) = cur_cell
                        && let Some(ref mut f) = cell.formula
                    {
                        f.expr.push_str(&txt);
                    }
                } else if in_t && in_is {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    if let Some(ref mut cell) = cur_cell {
                        cell.inline_text.push_str(&txt);
                    }
                    if in_is_r {
                        cur_is_run.text.push_str(&txt);
                    }
                } else if in_cf_formula {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    cf_formula_buf.push_str(&txt);
                } else if cur_hf_tag.is_some() {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    hf_buf.push_str(&txt);
                } else if in_sp_f {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    if let Some((ref mut f_buf, _)) = cur_sp_item {
                        f_buf.push_str(&txt);
                    }
                } else if in_sp_sqref {
                    let txt = e.xml_content().map_or_else(
                        |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                        |c| c.into_owned(),
                    );
                    if let Some((_, ref mut sq_buf)) = cur_sp_item {
                        sq_buf.push_str(&txt);
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let txt = decode_general_ref(&e);
                if in_v {
                    v_buf.push_str(&txt);
                } else if in_f {
                    if let Some(ref mut cell) = cur_cell
                        && let Some(ref mut f) = cell.formula
                    {
                        f.expr.push_str(&txt);
                    }
                } else if in_t && in_is {
                    if let Some(ref mut cell) = cur_cell {
                        cell.inline_text.push_str(&txt);
                    }
                    if in_is_r {
                        cur_is_run.text.push_str(&txt);
                    }
                } else if in_cf_formula {
                    cf_formula_buf.push_str(&txt);
                } else if cur_hf_tag.is_some() {
                    hf_buf.push_str(&txt);
                } else if in_sp_f {
                    if let Some((ref mut f_buf, _)) = cur_sp_item {
                        f_buf.push_str(&txt);
                    }
                } else if in_sp_sqref && let Some((_, ref mut sq_buf)) = cur_sp_item {
                    sq_buf.push_str(&txt);
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let tag_bytes = local_name_bytes(qname.as_ref());
                match tag_bytes {
                    b"v" => in_v = false,
                    b"c" => {
                        if let Some(cell) = cur_cell.take() {
                            finalize_cell(cell, &v_buf, &mut ws);
                            if ws.cells.len() > limits.max_cells {
                                validate_cell_count(ws.cells.len(), limits)
                                    .map_err(|e| XlsxError::Zip(e.to_string()))?;
                            }
                        }
                    }
                    b"f" if in_sp_f => in_sp_f = false,
                    b"f" => in_f = false,
                    b"sqref" if in_sp_sqref => in_sp_sqref = false,
                    b"sparkline" => {
                        in_sp_f = false;
                        in_sp_sqref = false;
                        if let (Some((f_buf, sq_buf)), Some(group)) =
                            (cur_sp_item.take(), cur_sp_group.as_mut())
                        {
                            let formula_range = f_buf.trim().to_string();
                            if !formula_range.is_empty()
                                && let Some(range) = parse_range_ref(&sq_buf)
                            {
                                group.sparklines.push(SparklineItem {
                                    formula_range,
                                    target_cell: range.start,
                                });
                            }
                        }
                    }
                    b"sparklineGroup" => {
                        cur_sp_item = None;
                        in_sp_f = false;
                        in_sp_sqref = false;
                        if let Some(group) = cur_sp_group.take()
                            && !group.sparklines.is_empty()
                        {
                            ws.sparkline_groups.push(group);
                        }
                    }
                    b"t" if in_is => in_t = false,
                    b"rPr" if in_is_r => in_is_rpr = false,
                    b"r" if in_is_r => {
                        in_is_r = false;
                        if let Some(ref mut cell) = cur_cell {
                            cell.inline_runs.push(std::mem::take(&mut cur_is_run));
                        }
                    }
                    b"is" => in_is = false,
                    b"formula" if in_cf_formula => {
                        in_cf_formula = false;
                        if let Some(ref mut r) = cur_cf_rule {
                            r.formulas.push(std::mem::take(&mut cf_formula_buf));
                        }
                    }
                    b"cfRule" => {
                        if let (Some(rb), Some(cf)) = (cur_cf_rule.take(), &mut cur_cf) {
                            cf.rules.push(rb.build());
                        }
                    }
                    b"conditionalFormatting" => {
                        if let Some(cf) = cur_cf.take() {
                            ws.conditional_formatting.push(cf);
                        }
                    }
                    b"rowBreaks" => in_row_breaks = false,
                    b"colBreaks" => in_col_breaks = false,
                    b"oddHeader" | b"oddFooter" | b"evenHeader" | b"evenFooter"
                    | b"firstHeader" | b"firstFooter" => {
                        if let Some(hft) = cur_hf_tag.take() {
                            let val = Some(std::mem::take(&mut hf_buf));
                            match hft.as_str() {
                                "oddHeader" => ws.header_footer.odd_header = val,
                                "oddFooter" => ws.header_footer.odd_footer = val,
                                "evenHeader" => ws.header_footer.even_header = val,
                                "evenFooter" => ws.header_footer.even_footer = val,
                                "firstHeader" => ws.header_footer.first_header = val,
                                "firstFooter" => ws.header_footer.first_footer = val,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    ws.cells.finalize_compact();
    Ok((ws, drawing_rids, table_rids))
}

fn parse_sparkline_axis_type(s: &str) -> SparklineAxisType {
    if s.eq_ignore_ascii_case("group") {
        SparklineAxisType::Group
    } else if s.eq_ignore_ascii_case("custom") {
        SparklineAxisType::Custom
    } else {
        SparklineAxisType::Individual
    }
}

fn parse_sparkline_group_attrs(e: &BytesStart<'_>) -> SparklineGroup {
    let kind = match attr_val(e, "type").as_deref() {
        Some(t) if t.eq_ignore_ascii_case("column") => SparklineKind::Column,
        Some(t) if t.eq_ignore_ascii_case("stacked") => SparklineKind::Stacked,
        _ => SparklineKind::Line,
    };
    let line_weight_pt = attr_val(e, "lineWeight")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|w| w.is_finite() && *w > 0.0)
        .map_or(0.75, |w| w.clamp(0.1, 12.0));
    let display_empty_cells_as = match attr_val(e, "displayEmptyCellsAs").as_deref() {
        Some(s) if s.eq_ignore_ascii_case("zero") => SparklineEmptyCells::Zero,
        Some(s) if s.eq_ignore_ascii_case("span") => SparklineEmptyCells::Span,
        _ => SparklineEmptyCells::Gap,
    };
    SparklineGroup {
        kind,
        line_weight_pt,
        display_empty_cells_as,
        markers: attr_bool(e, "markers").unwrap_or(false),
        high_point: attr_bool(e, "high").unwrap_or(false),
        low_point: attr_bool(e, "low").unwrap_or(false),
        negative_points: attr_bool(e, "negative").unwrap_or(false),
        first_point: attr_bool(e, "first").unwrap_or(false),
        last_point: attr_bool(e, "last").unwrap_or(false),
        display_x_axis: attr_bool(e, "displayXAxis").unwrap_or(false),
        display_hidden: attr_bool(e, "displayHidden").unwrap_or(false),
        right_to_left: attr_bool(e, "rightToLeft").unwrap_or(false),
        min_axis_type: attr_val(e, "minAxisType")
            .as_deref()
            .map_or(SparklineAxisType::Individual, parse_sparkline_axis_type),
        max_axis_type: attr_val(e, "maxAxisType")
            .as_deref()
            .map_or(SparklineAxisType::Individual, parse_sparkline_axis_type),
        manual_min: attr_val(e, "manualMin")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite()),
        manual_max: attr_val(e, "manualMax")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite()),
        ..SparklineGroup::default()
    }
}

fn apply_sparkline_color(tag_bytes: &[u8], e: &BytesStart<'_>, group: &mut SparklineGroup) -> bool {
    match tag_bytes {
        b"colorSeries" => group.color_series = Some(parse_color_spec(e)),
        b"colorNegative" => group.color_negative = Some(parse_color_spec(e)),
        b"colorAxis" => group.color_axis = Some(parse_color_spec(e)),
        b"colorMarkers" => group.color_markers = Some(parse_color_spec(e)),
        b"colorFirst" => group.color_first = Some(parse_color_spec(e)),
        b"colorLast" => group.color_last = Some(parse_color_spec(e)),
        b"colorHigh" => group.color_high = Some(parse_color_spec(e)),
        b"colorLow" => group.color_low = Some(parse_color_spec(e)),
        _ => return false,
    }
    true
}

fn finalize_cell(cell: CurCellState, v_buf: &str, ws: &mut Worksheet) {
    let v_opt = if cell.has_v { Some(v_buf) } else { None };
    let parsed_val = parse_typed_value(cell.cell_type, v_opt, &cell.inline_text, &cell.inline_runs);

    if let Some(mut f) = cell.formula {
        // Resolve shared formula master / slave shifting
        if let FormulaKind::Shared { si, .. } = f.kind {
            if !f.expr.is_empty() {
                ws.shared_formulas.insert(si, (cell.coord, f.expr.clone()));
            } else if let Some((master_coord, master_expr)) = ws.shared_formulas.get(&si) {
                let dr = i64::from(cell.coord.row) - i64::from(master_coord.row);
                let dc = i64::from(cell.coord.col) - i64::from(master_coord.col);
                f.expr = shift_formula_refs(master_expr, dr, dc);
            }
        }
        // Strict rule: if `<v>` was absent, `cached_value` MUST stay `None` (NEVER 0.0!)
        f.cached_value = if cell.has_v { Some(parsed_val) } else { None };
        ws.cells.insert(
            cell.coord.row,
            cell.coord.col,
            CellRecord {
                style_id: cell.style_id,
                raw_value: CellRawValue::Empty,
                formula: Some(f),
                display_text: String::new(),
            },
        );
    } else if !matches!(parsed_val, CellRawValue::Empty) || cell.style_id != 0 {
        ws.cells
            .insert_compact(cell.coord.row, cell.coord.col, cell.style_id, parsed_val);
    }
}

fn parse_typed_value(
    cell_type: u8,
    v_text: Option<&str>,
    inline_text: &str,
    inline_runs: &[RichRun],
) -> CellRawValue {
    match cell_type {
        CELL_TYPE_SHARED_STRING => v_text
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map_or(CellRawValue::Empty, CellRawValue::SharedString),
        CELL_TYPE_FORMULA_STR => v_text.map_or(CellRawValue::Empty, |s| {
            CellRawValue::InlineString(s.to_string())
        }),
        CELL_TYPE_INLINE_STR => {
            if !inline_runs.is_empty() {
                CellRawValue::RichText(inline_runs.to_vec())
            } else {
                CellRawValue::InlineString(inline_text.to_string())
            }
        }
        CELL_TYPE_BOOL => v_text.map_or(CellRawValue::Empty, |s| {
            let t = s.trim();
            CellRawValue::Bool(t == "1" || t.eq_ignore_ascii_case("true"))
        }),
        CELL_TYPE_ERROR => v_text.map_or(CellRawValue::Empty, |s| {
            CellRawValue::Error(s.trim().to_string())
        }),
        _ => match v_text {
            Some(s) if !s.trim().is_empty() => match s.trim().parse::<f64>() {
                Ok(n) => CellRawValue::Number(n),
                Err(_) => CellRawValue::InlineString(s.to_string()),
            },
            _ => CellRawValue::Empty,
        },
    }
}

fn parse_formula_attrs(e: &BytesStart<'_>) -> FormulaCell {
    let ftype = attr_val(e, "t").unwrap_or_default();
    let kind = match ftype.as_str() {
        "shared" => FormulaKind::Shared {
            si: attr_val(e, "si")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0),
            master_ref: attr_val(e, "ref").and_then(|s| parse_range_ref(&s)),
        },
        "array" => FormulaKind::Array {
            range: attr_val(e, "ref").and_then(|s| parse_range_ref(&s)),
        },
        "dataTable" => FormulaKind::DataTable,
        _ => FormulaKind::Normal,
    };
    FormulaCell {
        expr: String::new(),
        kind,
        cached_value: None,
        evaluated_value: None,
    }
}

fn apply_sheet_view_attrs(e: &BytesStart<'_>, view: &mut SheetView) {
    if let Some(g) = attr_bool(e, "showGridLines") {
        view.show_grid_lines = g;
    }
    if let Some(h) = attr_bool(e, "showRowColHeaders") {
        view.show_row_col_headers = h;
    }
    if let Some(z) = attr_val(e, "zoomScale").and_then(|v| v.parse::<u32>().ok()) {
        view.zoom_scale = z;
    }
}

fn parse_pane(e: &BytesStart<'_>) -> SheetPane {
    let state = match attr_val(e, "state").as_deref() {
        Some("frozen") => PaneState::Frozen,
        Some("frozenSplit") => PaneState::FrozenSplit,
        _ => PaneState::Split,
    };
    SheetPane {
        x_split: attr_val(e, "xSplit")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        y_split: attr_val(e, "ySplit")
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0),
        top_left_cell: attr_val(e, "topLeftCell")
            .and_then(|s| parse_cell_ref(&s).map(|(c, _, _)| c)),
        active_pane: attr_val(e, "activePane"),
        state,
    }
}

fn apply_sheet_format_pr(e: &BytesStart<'_>, pr: &mut SheetFormatPr) {
    if let Some(h) = attr_val(e, "defaultRowHeight").and_then(|v| v.parse::<f64>().ok()) {
        pr.default_row_height = h;
    }
    if let Some(ch) = attr_bool(e, "customHeight") {
        pr.custom_height = ch;
    }
    if let Some(w) = attr_val(e, "defaultColWidth").and_then(|v| v.parse::<f64>().ok()) {
        pr.default_col_width = Some(w);
    }
    if let Some(bw) = attr_val(e, "baseColWidth").and_then(|v| v.parse::<u32>().ok()) {
        pr.base_col_width = bw;
    }
}

fn parse_col_def(e: &BytesStart<'_>) -> Option<ColDef> {
    let min_1 = attr_val(e, "min")?.parse::<u32>().ok()?;
    let max_1 = attr_val(e, "max")?.parse::<u32>().ok()?;
    if min_1 == 0 || max_1 < min_1 {
        return None;
    }
    Some(ColDef {
        min: min_1 - 1,
        max: max_1 - 1,
        width: attr_val(e, "width").and_then(|v| v.parse::<f64>().ok()),
        hidden: attr_bool(e, "hidden").unwrap_or(false),
        custom_width: attr_bool(e, "customWidth").unwrap_or(false),
        style: attr_val(e, "style").and_then(|v| v.parse::<u32>().ok()),
    })
}

fn parse_cf_rule_attrs(e: &BytesStart<'_>) -> CurCfRuleBuilder {
    CurCfRuleBuilder {
        rule_kind_str: attr_val(e, "type").unwrap_or_default(),
        operator: attr_val(e, "operator").unwrap_or_default(),
        priority: attr_val(e, "priority")
            .and_then(|v| v.parse::<i32>().ok())
            .unwrap_or(1),
        stop_if_true: attr_bool(e, "stopIfTrue").unwrap_or(false),
        dxf_id: attr_val(e, "dxfId").and_then(|v| v.parse::<usize>().ok()),
        rank: attr_val(e, "rank")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(10),
        percent: attr_bool(e, "percent").unwrap_or(false),
        bottom: attr_bool(e, "bottom").unwrap_or(false),
        above: attr_bool(e, "aboveAverage").unwrap_or(true),
        equal_average: attr_bool(e, "equalAverage").unwrap_or(false),
        std_dev: attr_val(e, "stdDev").and_then(|v| v.parse::<i32>().ok()),
        text: attr_val(e, "text").unwrap_or_default(),
        show_value: true,
        reverse: false,
        icon_set: "3TrafficLights1".to_string(),
        formulas: Vec::new(),
        cfvos: Vec::new(),
        colors: Vec::new(),
    }
}

fn parse_hyperlink(e: &BytesStart<'_>, rels: &HashMap<String, RelEntry>) -> Option<Hyperlink> {
    let range = attr_val(e, "ref").and_then(|s| parse_range_ref(&s))?;
    let target = attr_val(e, "id").and_then(|rid| rels.get(&rid).map(|r| r.target.clone()));
    Some(Hyperlink {
        range,
        target,
        location: attr_val(e, "location"),
        display: attr_val(e, "display"),
    })
}

fn apply_page_margins(e: &BytesStart<'_>, m: &mut PageMargins) {
    if let Some(v) = attr_val(e, "left").and_then(|s| s.parse::<f64>().ok()) {
        m.left = v;
    }
    if let Some(v) = attr_val(e, "right").and_then(|s| s.parse::<f64>().ok()) {
        m.right = v;
    }
    if let Some(v) = attr_val(e, "top").and_then(|s| s.parse::<f64>().ok()) {
        m.top = v;
    }
    if let Some(v) = attr_val(e, "bottom").and_then(|s| s.parse::<f64>().ok()) {
        m.bottom = v;
    }
    if let Some(v) = attr_val(e, "header").and_then(|s| s.parse::<f64>().ok()) {
        m.header = v;
    }
    if let Some(v) = attr_val(e, "footer").and_then(|s| s.parse::<f64>().ok()) {
        m.footer = v;
    }
}

fn apply_page_setup(e: &BytesStart<'_>, ps: &mut PageSetup) {
    // OOXML §18.3.1.64: when `<pageSetup>` is present and `paperSize` is omitted,
    // the schema default is `1` (US Letter, 612 x 792 pt).
    if let Some(v) = attr_val(e, "paperSize").and_then(|s| s.parse::<u32>().ok()) {
        ps.paper_size = v;
    } else {
        ps.paper_size = 1;
    }
    if let Some(ori) = attr_val(e, "orientation") {
        ps.orientation = if ori == "landscape" {
            PageOrientation::Landscape
        } else {
            PageOrientation::Portrait
        };
    }
    if let Some(sc) = attr_val(e, "scale").and_then(|s| s.parse::<u32>().ok()) {
        ps.scale = sc.clamp(10, 400);
    }
    if let Some(fw) = attr_val(e, "fitToWidth").and_then(|s| s.parse::<u32>().ok()) {
        ps.fit_to_width = Some(fw);
    }
    if let Some(fh) = attr_val(e, "fitToHeight").and_then(|s| s.parse::<u32>().ok()) {
        ps.fit_to_height = Some(fh);
    }
    if let Some(po) = attr_val(e, "pageOrder") {
        ps.page_order = if po == "overThenDown" {
            PageOrder::OverThenDown
        } else {
            PageOrder::DownThenOver
        };
    }
    if let Some(fpn) = attr_val(e, "firstPageNumber").and_then(|s| s.parse::<u32>().ok()) {
        ps.first_page_number = Some(fpn);
    }
    if let Some(u) = attr_bool(e, "useFirstPageNumber") {
        ps.use_first_page_number = u;
    }
}

fn apply_print_options(e: &BytesStart<'_>, po: &mut PrintOptions) {
    if let Some(v) = attr_bool(e, "gridLines") {
        po.grid_lines = v;
    }
    if let Some(v) = attr_bool(e, "headings") {
        po.headings = v;
    }
    if let Some(v) = attr_bool(e, "horizontalCentered") {
        po.horizontal_centered = v;
    }
    if let Some(v) = attr_bool(e, "verticalCentered") {
        po.vertical_centered = v;
    }
}

fn parse_page_break(e: &BytesStart<'_>) -> PageBreak {
    PageBreak {
        id: attr_val(e, "id")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        min: attr_val(e, "min")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        max: attr_val(e, "max")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0),
        manual: attr_bool(e, "man").unwrap_or(false),
    }
}

// ============================================================================
// 6. Drawings & Embedded Charts (`xl/drawings/drawing*.xml`)
// ============================================================================

#[derive(Default)]
struct AnchorBuilder {
    kind: u8, // 0=none, 1=oneCell, 2=twoCell, 3=absolute
    from_col: u32,
    from_col_off: i64,
    from_row: u32,
    from_row_off: i64,
    to_col: u32,
    to_col_off: i64,
    to_row: u32,
    to_row_off: i64,
    abs_x: i64,
    abs_y: i64,
    cx: i64,
    cy: i64,
    obj_name: String,
    pic_rid: Option<String>,
    chart_rid: Option<String>,
    is_shape: bool,
    shape_text: String,
    shape_fill: Option<Rgba>,
    shape_stroke: Option<Rgba>,
    shape_prst: Option<String>,
    shape_av_guides: Vec<(String, i64)>,
    shape_stroke_width_pt: f64,
    shape_head_end: Option<String>,
    shape_tail_end: Option<String>,
    shape_rot_deg: f64,
    shape_flip_h: bool,
    shape_flip_v: bool,
}

fn parse_drawing_xml(
    bytes: &[u8],
    part_path: &str,
    drawing_dir: &str,
    drawing_rels: &HashMap<String, RelEntry>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &SecurityLimits,
    media_out: &mut HashMap<String, Vec<u8>>,
) -> Result<(Vec<DrawingObject>, SheetChartRefs), XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);

    let mut objects = Vec::new();
    let mut chart_refs: SheetChartRefs = Vec::new();
    let mut cur: Option<AnchorBuilder> = None;
    let mut in_from = false;
    let mut in_to = false;
    let mut in_ln = false;
    let mut in_solid_fill = false;
    let mut cur_leaf_tag = String::new();
    let mut alt_choice_produced: Vec<bool> = Vec::new();
    let mut alt_choice_start_len: Vec<usize> = Vec::new();
    let mut skip_fallback_depth: usize = 0;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                if skip_fallback_depth > 0 {
                    skip_fallback_depth += 1;
                    buf.clear();
                    continue;
                }
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "AlternateContent" => {
                        alt_choice_produced.push(false);
                    }
                    "Choice" if !alt_choice_produced.is_empty() => {
                        alt_choice_start_len.push(objects.len());
                    }
                    "Fallback" if alt_choice_produced.last().copied().unwrap_or(false) => {
                        skip_fallback_depth = 1;
                    }
                    "twoCellAnchor" => {
                        cur = Some(AnchorBuilder {
                            kind: 2,
                            ..AnchorBuilder::default()
                        });
                    }
                    "oneCellAnchor" => {
                        cur = Some(AnchorBuilder {
                            kind: 1,
                            ..AnchorBuilder::default()
                        });
                    }
                    "absoluteAnchor" => {
                        cur = Some(AnchorBuilder {
                            kind: 3,
                            ..AnchorBuilder::default()
                        });
                    }
                    "from" => in_from = true,
                    "to" => in_to = true,
                    "sp" | "cxnSp" => {
                        if let Some(ref mut a) = cur {
                            a.is_shape = true;
                        }
                    }
                    "ln" => {
                        in_ln = true;
                        if let Some(ref mut a) = cur
                            && let Some(w) = attr_val(&e, "w").and_then(|v| v.parse::<i64>().ok())
                        {
                            a.shape_stroke_width_pt = (w as f64) / 12700.0;
                        }
                    }
                    "solidFill" => in_solid_fill = true,
                    "xfrm" => {
                        if let Some(ref mut a) = cur {
                            if let Some(rot) =
                                attr_val(&e, "rot").and_then(|v| v.parse::<i64>().ok())
                            {
                                a.shape_rot_deg = (rot as f64) / 60000.0;
                            }
                            if attr_val(&e, "flipH").is_some_and(|v| v == "1" || v == "true") {
                                a.shape_flip_h = true;
                            }
                            if attr_val(&e, "flipV").is_some_and(|v| v == "1" || v == "true") {
                                a.shape_flip_v = true;
                            }
                        }
                    }
                    "cNvPr" => {
                        if let Some(ref mut a) = cur
                            && let Some(n) = attr_val(&e, "name")
                        {
                            a.obj_name = n;
                        }
                    }
                    "ext" => {
                        if let Some(ref mut a) = cur
                            && a.cx == 0
                        {
                            a.cx = attr_val(&e, "cx")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                            a.cy = attr_val(&e, "cy")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                        }
                    }
                    "pos" => {
                        if let Some(ref mut a) = cur {
                            a.abs_x = attr_val(&e, "x")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                            a.abs_y = attr_val(&e, "y")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                        }
                    }
                    "blip" => {
                        if let Some(ref mut a) = cur {
                            a.pic_rid = attr_val(&e, "embed");
                        }
                    }
                    "chart" => {
                        if let Some(ref mut a) = cur {
                            a.chart_rid = attr_val(&e, "id");
                        }
                    }
                    "prstGeom" => {
                        if let Some(ref mut a) = cur
                            && let Some(p) = attr_val(&e, "prst")
                        {
                            a.shape_prst = Some(p);
                        }
                    }
                    "gd" => {
                        if let Some(ref mut a) = cur
                            && let (Some(name), Some(fmla)) =
                                (attr_val(&e, "name"), attr_val(&e, "fmla"))
                            && let Ok(val) = fmla
                                .trim()
                                .strip_prefix("val ")
                                .unwrap_or(fmla.trim())
                                .trim()
                                .parse::<i64>()
                        {
                            a.shape_av_guides.push((name, val));
                        }
                    }
                    "headEnd" if in_ln => {
                        if let Some(ref mut a) = cur {
                            a.shape_head_end = attr_val(&e, "type").filter(|t| t != "none");
                        }
                    }
                    "tailEnd" if in_ln => {
                        if let Some(ref mut a) = cur {
                            a.shape_tail_end = attr_val(&e, "type").filter(|t| t != "none");
                        }
                    }
                    "srgbClr" => {
                        if let (Some(a), Some(c)) = (
                            &mut cur,
                            attr_val(&e, "val").and_then(|h| Rgba::from_hex(&h)),
                        ) {
                            if in_ln {
                                a.shape_stroke = Some(c);
                            } else if in_solid_fill {
                                a.shape_fill = Some(c);
                            }
                        }
                    }
                    "schemeClr" => {
                        if let (Some(a), Some(val)) = (&mut cur, attr_val(&e, "val"))
                            && let Some(c) = match val.as_str() {
                                "accent1" => Rgba::from_hex("4472C4"),
                                "accent2" => Rgba::from_hex("ED7D31"),
                                "accent3" => Rgba::from_hex("A5A5A5"),
                                "accent4" => Rgba::from_hex("FFC000"),
                                "accent5" => Rgba::from_hex("5B9BD5"),
                                "accent6" => Rgba::from_hex("70AD47"),
                                "dk1" | "tx1" => Rgba::from_hex("1E293B"),
                                "lt1" | "bg1" => Rgba::from_hex("FFFFFF"),
                                _ => None,
                            }
                        {
                            if in_ln {
                                a.shape_stroke = Some(c);
                            } else if in_solid_fill {
                                a.shape_fill = Some(c);
                            }
                        }
                    }
                    "col" | "colOff" | "row" | "rowOff" => {
                        cur_leaf_tag = tag;
                    }
                    "t" => {
                        if let Some(ref mut a) = cur
                            && a.is_shape
                            && !a.shape_text.is_empty()
                        {
                            a.shape_text.push(' ');
                        }
                        cur_leaf_tag = tag;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if skip_fallback_depth > 0 {
                    buf.clear();
                    continue;
                }
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "cNvPr" => {
                        if let Some(ref mut a) = cur
                            && let Some(n) = attr_val(&e, "name")
                        {
                            a.obj_name = n;
                        }
                    }
                    "ext" => {
                        if let Some(ref mut a) = cur
                            && a.cx == 0
                        {
                            a.cx = attr_val(&e, "cx")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                            a.cy = attr_val(&e, "cy")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                        }
                    }
                    "pos" => {
                        if let Some(ref mut a) = cur {
                            a.abs_x = attr_val(&e, "x")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                            a.abs_y = attr_val(&e, "y")
                                .and_then(|v| v.parse::<i64>().ok())
                                .unwrap_or(0);
                        }
                    }
                    "blip" => {
                        if let Some(ref mut a) = cur {
                            a.pic_rid = attr_val(&e, "embed");
                        }
                    }
                    "chart" => {
                        if let Some(ref mut a) = cur {
                            a.chart_rid = attr_val(&e, "id");
                        }
                    }
                    "prstGeom" => {
                        if let Some(ref mut a) = cur
                            && let Some(p) = attr_val(&e, "prst")
                        {
                            a.shape_prst = Some(p);
                        }
                    }
                    "gd" => {
                        if let Some(ref mut a) = cur
                            && let (Some(name), Some(fmla)) =
                                (attr_val(&e, "name"), attr_val(&e, "fmla"))
                            && let Ok(val) = fmla
                                .trim()
                                .strip_prefix("val ")
                                .unwrap_or(fmla.trim())
                                .trim()
                                .parse::<i64>()
                        {
                            a.shape_av_guides.push((name, val));
                        }
                    }
                    "headEnd" if in_ln => {
                        if let Some(ref mut a) = cur {
                            a.shape_head_end = attr_val(&e, "type").filter(|t| t != "none");
                        }
                    }
                    "tailEnd" if in_ln => {
                        if let Some(ref mut a) = cur {
                            a.shape_tail_end = attr_val(&e, "type").filter(|t| t != "none");
                        }
                    }
                    "srgbClr" => {
                        if let (Some(a), Some(c)) = (
                            &mut cur,
                            attr_val(&e, "val").and_then(|h| Rgba::from_hex(&h)),
                        ) {
                            if in_ln {
                                a.shape_stroke = Some(c);
                            } else if in_solid_fill {
                                a.shape_fill = Some(c);
                            }
                        }
                    }
                    "schemeClr" => {
                        if let (Some(a), Some(val)) = (&mut cur, attr_val(&e, "val"))
                            && let Some(c) = match val.as_str() {
                                "accent1" => Rgba::from_hex("4472C4"),
                                "accent2" => Rgba::from_hex("ED7D31"),
                                "accent3" => Rgba::from_hex("A5A5A5"),
                                "accent4" => Rgba::from_hex("FFC000"),
                                "accent5" => Rgba::from_hex("5B9BD5"),
                                "accent6" => Rgba::from_hex("70AD47"),
                                "dk1" | "tx1" => Rgba::from_hex("1E293B"),
                                "lt1" | "bg1" => Rgba::from_hex("FFFFFF"),
                                _ => None,
                            }
                        {
                            if in_ln {
                                a.shape_stroke = Some(c);
                            } else if in_solid_fill {
                                a.shape_fill = Some(c);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                if skip_fallback_depth > 0 {
                    buf.clear();
                    continue;
                }
                let txt = e.xml_content().map_or_else(
                    |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                    |c| c.into_owned(),
                );
                if let Some(ref mut a) = cur {
                    match cur_leaf_tag.as_str() {
                        "col" => {
                            if let Ok(v) = txt.trim().parse::<u32>() {
                                if in_from {
                                    a.from_col = v;
                                } else if in_to {
                                    a.to_col = v;
                                }
                            }
                        }
                        "colOff" => {
                            if let Ok(v) = txt.trim().parse::<i64>() {
                                if in_from {
                                    a.from_col_off = v;
                                } else if in_to {
                                    a.to_col_off = v;
                                }
                            }
                        }
                        "row" => {
                            if let Ok(v) = txt.trim().parse::<u32>() {
                                if in_from {
                                    a.from_row = v;
                                } else if in_to {
                                    a.to_row = v;
                                }
                            }
                        }
                        "rowOff" => {
                            if let Ok(v) = txt.trim().parse::<i64>() {
                                if in_from {
                                    a.from_row_off = v;
                                } else if in_to {
                                    a.to_row_off = v;
                                }
                            }
                        }
                        "t" if a.is_shape => {
                            a.shape_text.push_str(&txt);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(ref mut a) = cur
                    && cur_leaf_tag == "t"
                    && a.is_shape
                {
                    a.shape_text.push_str(&decode_general_ref(&e));
                }
            }
            Ok(Event::End(e)) => {
                if skip_fallback_depth > 0 {
                    skip_fallback_depth -= 1;
                    buf.clear();
                    continue;
                }
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "Choice" if !alt_choice_start_len.is_empty() => {
                        if let Some(start_len) = alt_choice_start_len.pop()
                            && objects.len() > start_len
                            && let Some(flag) = alt_choice_produced.last_mut()
                        {
                            *flag = true;
                        }
                    }
                    "AlternateContent" => {
                        alt_choice_produced.pop();
                    }
                    "from" => in_from = false,
                    "to" => in_to = false,
                    "ln" => in_ln = false,
                    "solidFill" => in_solid_fill = false,
                    "col" | "colOff" | "row" | "rowOff" | "t" => cur_leaf_tag.clear(),
                    "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor" => {
                        if let Some(ab) = cur.take()
                            && let Some((obj, srefs)) = finalize_drawing_object(
                                ab,
                                drawing_dir,
                                drawing_rels,
                                archive,
                                limits,
                                media_out,
                            )?
                        {
                            let idx = objects.len();
                            objects.push(obj);
                            if let Some(sr) = srefs {
                                chart_refs.push((idx, sr));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    Ok((objects, chart_refs))
}

type FinalizedDrawing = (DrawingObject, Option<Vec<ChartSeriesRefs>>);

fn finalize_drawing_object(
    ab: AnchorBuilder,
    drawing_dir: &str,
    drawing_rels: &HashMap<String, RelEntry>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &SecurityLimits,
    media_out: &mut HashMap<String, Vec<u8>>,
) -> Result<Option<FinalizedDrawing>, XlsxError> {
    let anchor = match ab.kind {
        2 => DrawingAnchor::TwoCell {
            from_col: ab.from_col,
            from_col_off_emu: ab.from_col_off,
            from_row: ab.from_row,
            from_row_off_emu: ab.from_row_off,
            to_col: ab.to_col,
            to_col_off_emu: ab.to_col_off,
            to_row: ab.to_row,
            to_row_off_emu: ab.to_row_off,
        },
        1 => DrawingAnchor::OneCell {
            from_col: ab.from_col,
            from_col_off_emu: ab.from_col_off,
            from_row: ab.from_row,
            from_row_off_emu: ab.from_row_off,
            cx_emu: ab.cx,
            cy_emu: ab.cy,
        },
        3 => DrawingAnchor::Absolute {
            x_emu: ab.abs_x,
            y_emu: ab.abs_y,
            cx_emu: ab.cx,
            cy_emu: ab.cy,
        },
        _ => return Ok(None),
    };

    if let Some(chart_rid) = ab.chart_rid
        && let Some(rel) = drawing_rels.get(&chart_rid)
    {
        let chart_path = resolve_zip_path(drawing_dir, &rel.target);
        if let Some(chart_bytes) = read_zip_bytes_opt(archive, &chart_path, limits)?
            && let Ok(mut chart) = parse_chart_xml(&chart_bytes)
        {
            // OOXML §21.2.2.162: When `<scatterChart>` omits `<scatterStyle>` (e.g. openpyxl),
            // Excel / SpreadsheetML defaults to smooth connecting lines when markers are `none` and
            // series strokes are enabled (not `<noFill/>`).
            if chart.primary_kind == ChartKind::Scatter {
                let xml_text = String::from_utf8_lossy(&chart_bytes);
                if !xml_text.contains("scatterStyle")
                    && !chart.scatter_lines
                    && !chart.series.is_empty()
                    && chart
                        .series
                        .iter()
                        .all(|s| s.show_markers == Some(false) && !s.no_line)
                {
                    chart.scatter_lines = true;
                    chart.scatter_smooth = true;
                    chart.scatter_markers = false;
                }
                // In OOXML `<scatterChart>`, the first `<valAx>` is the horizontal X-axis even
                // when writers emit `axPos val="l"` on both value axes.
                let val_ax_indices: Vec<usize> = chart
                    .axes
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.is_value && !a.deleted)
                    .map(|(i, _)| i)
                    .collect();
                if val_ax_indices.len() >= 2
                    && val_ax_indices.iter().all(|&idx| chart.axes[idx].pos == "l")
                {
                    chart.axes[val_ax_indices[0]].pos = "b".to_string();
                }
            }
            let srefs = extract_chart_series_refs(&chart_bytes);
            let srefs_opt = if srefs.is_empty() { None } else { Some(srefs) };
            return Ok(Some((
                DrawingObject {
                    anchor,
                    kind: DrawingObjectKind::Chart {
                        chart,
                        name: ab.obj_name,
                    },
                },
                srefs_opt,
            )));
        }
    }

    if let Some(pic_rid) = ab.pic_rid
        && let Some(rel) = drawing_rels.get(&pic_rid)
    {
        let media_path = resolve_zip_path(drawing_dir, &rel.target);
        if !media_out.contains_key(&media_path)
            && let Some(img_bytes) = read_zip_bytes_opt(archive, &media_path, limits)?
        {
            media_out.insert(media_path.clone(), img_bytes);
        }
        return Ok(Some((
            DrawingObject {
                anchor,
                kind: DrawingObjectKind::Picture {
                    media_key: media_path,
                    name: ab.obj_name,
                },
            },
            None,
        )));
    }

    if ab.is_shape {
        return Ok(Some((
            DrawingObject {
                anchor,
                kind: DrawingObjectKind::Shape {
                    name: ab.obj_name,
                    text: if ab.shape_text.is_empty() {
                        None
                    } else {
                        Some(ab.shape_text)
                    },
                    fill: ab.shape_fill,
                    stroke: ab.shape_stroke,
                    prst_geom: ab.shape_prst,
                    av_guides: ab.shape_av_guides,
                    stroke_width_pt: ab.shape_stroke_width_pt,
                    head_end: ab.shape_head_end,
                    tail_end: ab.shape_tail_end,
                    rot_deg: ab.shape_rot_deg,
                    flip_h: ab.shape_flip_h,
                    flip_v: ab.shape_flip_v,
                },
            },
            None,
        )));
    }

    Ok(None)
}

/// Extract per-series formula references (`tx`, `cat`, `val`, `xVal`, `yVal`) from either a
/// classic DrawingML `<c:chartSpace>` (`<c:f>`) or an Office 2016+ ChartEx `<cx:chartSpace>`
/// (`<cx:f>`) XML payload so charts authored without cached `<c:numCache>` / `<cx:lvl>` points
/// can resolve live values directly from the workbook's worksheets.
fn extract_chart_series_refs(bytes: &[u8]) -> Vec<ChartSeriesRefs> {
    let head_len = bytes.len().min(4096);
    let head = String::from_utf8_lossy(&bytes[..head_len]);
    if head.contains("schemas.microsoft.com/office/drawing/2014/chartex")
        || head.contains("<cx:chartSpace")
        || head.contains("<cx:chartData")
        || head.contains("layoutId=\"waterfall\"")
        || head.contains("layoutId=\"funnel\"")
        || head.contains("layoutId=\"treemap\"")
        || head.contains("layoutId=\"sunburst\"")
        || head.contains("layoutId=\"boxWhisker\"")
    {
        return extract_chartex_series_refs(bytes);
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SerSec {
        None,
        Tx,
        Cat,
        Val,
        XVal,
        YVal,
    }
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut out = Vec::new();
    let mut cur: Option<ChartSeriesRefs> = None;
    let mut sec = SerSec::None;
    let mut in_f = false;
    let mut f_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "ser" => {
                        cur = Some(ChartSeriesRefs::default());
                        sec = SerSec::None;
                    }
                    "tx" if cur.is_some() => sec = SerSec::Tx,
                    "cat" if cur.is_some() => sec = SerSec::Cat,
                    "val" if cur.is_some() => sec = SerSec::Val,
                    "xVal" if cur.is_some() => sec = SerSec::XVal,
                    "yVal" if cur.is_some() => sec = SerSec::YVal,
                    "f" if cur.is_some() && sec != SerSec::None => {
                        in_f = true;
                        f_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if in_f => {
                if let Ok(txt) = e.decode() {
                    f_buf.push_str(&txt);
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "ser" => {
                        if let Some(sr) = cur.take() {
                            out.push(sr);
                        }
                        sec = SerSec::None;
                        in_f = false;
                        f_buf.clear();
                    }
                    "tx" | "cat" | "val" | "xVal" | "yVal" => {
                        sec = SerSec::None;
                        in_f = false;
                        f_buf.clear();
                    }
                    "f" => {
                        if in_f && let Some(sr) = cur.as_mut() {
                            let formula = f_buf.trim().to_string();
                            if !formula.is_empty() {
                                match sec {
                                    SerSec::Tx => sr.tx_f = Some(formula),
                                    SerSec::Cat => sr.cat_f = Some(formula),
                                    SerSec::Val => sr.val_f = Some(formula),
                                    SerSec::XVal => sr.xval_f = Some(formula),
                                    SerSec::YVal => sr.yval_f = Some(formula),
                                    SerSec::None => {}
                                }
                            }
                        }
                        in_f = false;
                        f_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// Extract per-series `<cx:f>` formula references from an Office 2016+ ChartEx `<cx:chartSpace>`
/// XML payload by resolving `<cx:chartData><cx:data id="..."><cx:strDim>/<cx:numDim><cx:f>` and
/// binding each `<cx:series>` via its `<cx:dataId val="..."/>` and optional `<cx:tx><cx:txData><cx:f>`.
fn extract_chartex_series_refs(bytes: &[u8]) -> Vec<ChartSeriesRefs> {
    #[derive(Clone, Default)]
    struct CxDataRefs {
        cat_f: Option<String>,
        val_f: Option<String>,
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum CxDim {
        None,
        Cat,
        Val,
    }

    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();

    let mut data_map: HashMap<String, CxDataRefs> = HashMap::new();
    let mut cur_data_id: Option<String> = None;
    let mut cur_data = CxDataRefs::default();
    let mut cur_dim = CxDim::None;

    let mut in_series = false;
    let mut in_series_tx = false;
    let mut cur_series_tx_f: Option<String> = None;
    let mut cur_series_data_id: Option<String> = None;
    let mut series_list: Vec<(Option<String>, Option<String>)> = Vec::new();

    let mut in_f = false;
    let mut f_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "data" => {
                        cur_data_id = attr_val(e, "id");
                        cur_data = CxDataRefs::default();
                        cur_dim = CxDim::None;
                    }
                    "strDim" if cur_data_id.is_some() => {
                        let dim_type = attr_val(e, "type").unwrap_or_default();
                        if dim_type.is_empty() || dim_type == "cat" {
                            cur_dim = CxDim::Cat;
                        }
                    }
                    "numDim" if cur_data_id.is_some() => {
                        let dim_type = attr_val(e, "type").unwrap_or_default();
                        if dim_type.is_empty() || dim_type == "val" || dim_type == "size" {
                            cur_dim = CxDim::Val;
                        }
                    }
                    "series" => {
                        in_series = true;
                        in_series_tx = false;
                        cur_series_tx_f = None;
                        cur_series_data_id = None;
                    }
                    "tx" if in_series => {
                        in_series_tx = true;
                    }
                    "dataId" if in_series => {
                        if let Some(v) = attr_val(e, "val") {
                            cur_series_data_id = Some(v);
                        }
                    }
                    "f" if (cur_data_id.is_some() && cur_dim != CxDim::None) || in_series_tx => {
                        in_f = true;
                        f_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let tag = local_name(e.name().as_ref());
                if tag == "dataId"
                    && in_series
                    && let Some(v) = attr_val(e, "val")
                {
                    cur_series_data_id = Some(v);
                }
            }
            Ok(Event::Text(ref e)) if in_f => {
                if let Ok(txt) = e.decode() {
                    f_buf.push_str(&txt);
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = local_name(e.name().as_ref());
                match tag.as_str() {
                    "f" => {
                        if in_f {
                            let formula = f_buf.trim().to_string();
                            if !formula.is_empty() {
                                if in_series_tx {
                                    cur_series_tx_f = Some(formula);
                                } else if cur_data_id.is_some() {
                                    match cur_dim {
                                        CxDim::Cat => cur_data.cat_f = Some(formula),
                                        CxDim::Val => cur_data.val_f = Some(formula),
                                        CxDim::None => {}
                                    }
                                }
                            }
                        }
                        in_f = false;
                        f_buf.clear();
                    }
                    "strDim" | "numDim" => {
                        cur_dim = CxDim::None;
                    }
                    "data" => {
                        if let Some(id) = cur_data_id.take() {
                            data_map.insert(id, std::mem::take(&mut cur_data));
                        }
                        cur_dim = CxDim::None;
                    }
                    "tx" if in_series => {
                        in_series_tx = false;
                    }
                    "series" => {
                        series_list.push((cur_series_tx_f.take(), cur_series_data_id.take()));
                        in_series = false;
                        in_series_tx = false;
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    series_list
        .into_iter()
        .map(|(tx_f, data_id)| {
            let mut sr = ChartSeriesRefs {
                tx_f,
                ..ChartSeriesRefs::default()
            };
            if let Some(id) = data_id
                && let Some(d) = data_map.get(&id)
            {
                sr.cat_f = d.cat_f.clone();
                sr.val_f = d.val_f.clone();
            }
            sr
        })
        .collect()
}

fn parse_sheet_qualified_range(
    wb: &Workbook,
    default_sheet_idx: usize,
    formula: &str,
) -> Option<(usize, CellRange)> {
    let trimmed = formula.trim().trim_start_matches('=');
    let (sheet_idx, range_part) = if let Some((lhs, rhs)) = trimmed.rsplit_once('!') {
        let raw_name = lhs.trim();
        let unquoted = raw_name
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(|s| s.replace("''", "'"))
            .unwrap_or_else(|| raw_name.to_string());
        let idx = wb
            .sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(&unquoted))?;
        (idx, rhs.trim())
    } else {
        (default_sheet_idx, trimmed)
    };
    let range = parse_range_ref(range_part)?;
    Some((sheet_idx, range))
}

fn read_cell_string(wb: &Workbook, ws: &Worksheet, r: u32, c: u32) -> String {
    ws.cells
        .get_val_fast(r, c)
        .map(|v| {
            if let Some(d) = v.display_text_cached()
                && !d.is_empty()
            {
                return d.to_string();
            }
            match v.effective_value() {
                CellRawValue::SharedString(idx) => wb
                    .shared_strings
                    .get(*idx)
                    .map(|it| it.plain.clone())
                    .unwrap_or_default(),
                CellRawValue::InlineString(s) => s.clone(),
                CellRawValue::RichText(runs) => runs.iter().map(|rr| rr.text.as_str()).collect(),
                CellRawValue::Number(n) => {
                    if (n - n.round()).abs() < 1e-9 {
                        format!("{}", n.round() as i64)
                    } else {
                        format!("{n}")
                    }
                }
                CellRawValue::Bool(b) => {
                    if *b {
                        "TRUE".to_string()
                    } else {
                        "FALSE".to_string()
                    }
                }
                CellRawValue::Error(e) => e.clone(),
                CellRawValue::Empty => String::new(),
            }
        })
        .unwrap_or_default()
}

fn read_range_strings(wb: &Workbook, sheet_idx: usize, range: CellRange) -> Vec<String> {
    let Some(ws) = wb.sheets.get(sheet_idx) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in range.start.row..=range.end.row {
        for c in range.start.col..=range.end.col {
            out.push(read_cell_string(wb, ws, r, c));
        }
    }
    out
}

/// Read a multi-column vertical category range (e.g. `Sheet1!$A$2:$B$6` for hierarchical
/// Treemap/Sunburst ChartEx charts) into `(leaf_categories, parent_categories)`, carrying forward
/// blank cells in parent/leaf columns just like Excel's sparse multi-level category layout.
fn read_hierarchical_categories(
    wb: &Workbook,
    sheet_idx: usize,
    range: CellRange,
) -> (Vec<String>, Option<Vec<String>>) {
    let Some(ws) = wb.sheets.get(sheet_idx) else {
        return (Vec::new(), None);
    };
    let ncols = (range.end.col - range.start.col + 1) as usize;
    let nrows = (range.end.row - range.start.row + 1) as usize;
    let mut last_seen = vec![String::new(); ncols];
    let mut leaves = Vec::with_capacity(nrows);
    let mut parents = Vec::with_capacity(nrows);

    for r in range.start.row..=range.end.row {
        for (ci, c) in (range.start.col..=range.end.col).enumerate() {
            let val = read_cell_string(wb, ws, r, c);
            if !val.is_empty() {
                last_seen[ci] = val;
            }
        }
        let parent_label = last_seen[..ncols - 1]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" / ");
        parents.push(parent_label);
        leaves.push(last_seen[ncols - 1].clone());
    }

    let parent_opt = if parents.iter().any(|p| !p.is_empty()) {
        Some(parents)
    } else {
        None
    };
    (leaves, parent_opt)
}

fn read_range_numbers(wb: &Workbook, sheet_idx: usize, range: CellRange) -> Vec<f64> {
    let Some(ws) = wb.sheets.get(sheet_idx) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for r in range.start.row..=range.end.row {
        for c in range.start.col..=range.end.col {
            let n = ws
                .cells
                .get_val_fast(r, c)
                .and_then(|v| match v.effective_value() {
                    CellRawValue::Number(x) => Some(*x),
                    CellRawValue::SharedString(idx) => wb
                        .shared_strings
                        .get(*idx)
                        .and_then(|it| it.plain.trim().parse::<f64>().ok()),
                    CellRawValue::InlineString(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                })
                .unwrap_or(0.0);
            out.push(n);
        }
    }
    out
}

fn resolve_pending_chart_refs(wb: &mut Workbook, pending: &[(usize, usize, Vec<ChartSeriesRefs>)]) {
    type ResolvedSeries = (
        Option<String>,
        Option<Vec<String>>,
        Option<Vec<String>>,
        Option<Vec<f64>>,
        Option<Vec<f64>>,
    );
    let mut resolved_all: Vec<(usize, usize, Vec<ResolvedSeries>)> =
        Vec::with_capacity(pending.len());
    for (sheet_idx, d_idx, srefs) in pending {
        let mut r_list = Vec::with_capacity(srefs.len());
        for sr in srefs {
            let name = sr.tx_f.as_deref().and_then(|f| {
                let (si, rng) = parse_sheet_qualified_range(wb, *sheet_idx, f)?;
                let strs = read_range_strings(wb, si, rng);
                let joined = strs
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if joined.is_empty() {
                    None
                } else {
                    Some(joined)
                }
            });
            let (cats, parent_cats) = match sr
                .cat_f
                .as_deref()
                .and_then(|f| parse_sheet_qualified_range(wb, *sheet_idx, f))
            {
                Some((si, rng)) if rng.end.col > rng.start.col && rng.end.row > rng.start.row => {
                    let (leaves, parents) = read_hierarchical_categories(wb, si, rng);
                    (Some(leaves), parents)
                }
                Some((si, rng)) => (Some(read_range_strings(wb, si, rng)), None),
                None => (None, None),
            };
            let vals = sr.val_f.as_deref().or(sr.yval_f.as_deref()).and_then(|f| {
                let (si, rng) = parse_sheet_qualified_range(wb, *sheet_idx, f)?;
                Some(read_range_numbers(wb, si, rng))
            });
            let xvals = sr.xval_f.as_deref().and_then(|f| {
                let (si, rng) = parse_sheet_qualified_range(wb, *sheet_idx, f)?;
                Some(read_range_numbers(wb, si, rng))
            });
            r_list.push((name, cats, parent_cats, vals, xvals));
        }
        resolved_all.push((*sheet_idx, *d_idx, r_list));
    }

    for (sheet_idx, d_idx, r_list) in resolved_all {
        if let Some(ws) = wb.sheets.get_mut(sheet_idx)
            && let Some(obj) = ws.drawings.get_mut(d_idx)
            && let DrawingObjectKind::Chart { ref mut chart, .. } = obj.kind
        {
            for (si, (name, cats, parent_cats, vals, xvals)) in r_list.into_iter().enumerate() {
                if let Some(ser) = chart.series.get_mut(si) {
                    if let Some(n) = name
                        && (ser.name.is_empty() || ser.name.starts_with("Series "))
                    {
                        ser.name = n;
                    }
                    if ser.categories.is_empty()
                        && let Some(c) = cats
                    {
                        ser.categories = c;
                    }
                    if ser.parent_categories.is_empty()
                        && let Some(pc) = parent_cats
                    {
                        ser.parent_categories = pc;
                    }
                    if ser.values.is_empty()
                        && let Some(v) = vals
                    {
                        ser.values = v;
                    }
                    if ser.x_values.is_empty()
                        && let Some(xv) = xvals
                    {
                        ser.x_values = xv;
                    }
                }
            }
        }
    }
}

// ============================================================================
// 7. Office DISPIMG (`xl/cellimages.xml`), Tables, PivotTables & Cell Comments
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn parse_cellimages_xml(
    bytes: &[u8],
    part_path: &str,
    ci_dir: &str,
    ci_rels: &HashMap<String, RelEntry>,
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &SecurityLimits,
    disp_out: &mut HashMap<String, String>,
    media_out: &mut HashMap<String, Vec<u8>>,
) -> Result<(), XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_item = false;
    let mut cur_name: Option<String> = None;
    let mut cur_rid: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name_bytes(e.name().as_ref()) {
                b"cellImage" => {
                    in_item = true;
                    cur_name = None;
                    cur_rid = None;
                }
                b"pic" if !in_item => {
                    in_item = true;
                    cur_name = None;
                    cur_rid = None;
                }
                b"cNvPr" if in_item => {
                    if let Some(n) = attr_val(&e, "name") {
                        cur_name = Some(n);
                    }
                }
                b"blip" if in_item => {
                    if let Some(r) = attr_val(&e, "embed") {
                        cur_rid = Some(r);
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match local_name_bytes(e.name().as_ref()) {
                b"cNvPr" if in_item => {
                    if let Some(n) = attr_val(&e, "name") {
                        cur_name = Some(n);
                    }
                }
                b"blip" if in_item => {
                    if let Some(r) = attr_val(&e, "embed") {
                        cur_rid = Some(r);
                    }
                }
                _ => {}
            },
            Ok(Event::End(e)) => match local_name_bytes(e.name().as_ref()) {
                b"cellImage" | b"pic" => {
                    if let (Some(img_id), Some(rid)) = (cur_name.take(), cur_rid.take())
                        && let Some(rel) = ci_rels.get(&rid)
                    {
                        let media_path = resolve_zip_path(ci_dir, &rel.target);
                        if !media_out.contains_key(&media_path)
                            && let Some(img_bytes) =
                                read_zip_bytes_opt(archive, &media_path, limits)?
                        {
                            media_out.insert(media_path.clone(), img_bytes);
                        }
                        disp_out.insert(img_id, media_path);
                    }
                    in_item = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

fn parse_table_xml(bytes: &[u8], part_path: &str) -> Result<Option<WorksheetTable>, XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut tbl: Option<WorksheetTable> = None;
    let mut cur_col_idx: Option<usize> = None;
    let mut in_calc_formula = false;
    let mut calc_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name_bytes(e.name().as_ref()) {
                b"table" => {
                    if let Some(range) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                        let name = attr_val(&e, "name").unwrap_or_default();
                        let display_name =
                            attr_val(&e, "displayName").unwrap_or_else(|| name.clone());
                        let header_row_count = attr_val(&e, "headerRowCount")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        let totals_row_count = attr_val(&e, "totalsRowCount")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(0);
                        tbl = Some(WorksheetTable {
                            name,
                            display_name,
                            range,
                            header_row_count,
                            totals_row_count,
                            columns: Vec::new(),
                            calculated_column_formulas: HashMap::new(),
                            style_info: None,
                        });
                    }
                }
                b"tableColumn" => {
                    if let Some(ref mut t) = tbl
                        && let Some(col_name) = attr_val(&e, "name")
                    {
                        cur_col_idx = Some(t.columns.len());
                        t.columns.push(col_name);
                    }
                }
                b"calculatedColumnFormula" => {
                    in_calc_formula = true;
                    calc_buf.clear();
                }
                b"tableStyleInfo" => {
                    if let Some(ref mut t) = tbl {
                        t.style_info = Some(TableStyleInfo {
                            name: attr_val(&e, "name").unwrap_or_default(),
                            show_first_column: attr_bool(&e, "showFirstColumn").unwrap_or(false),
                            show_last_column: attr_bool(&e, "showLastColumn").unwrap_or(false),
                            show_row_stripes: attr_bool(&e, "showRowStripes").unwrap_or(false),
                            show_column_stripes: attr_bool(&e, "showColumnStripes")
                                .unwrap_or(false),
                        });
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match local_name_bytes(e.name().as_ref()) {
                b"tableColumn" => {
                    if let Some(ref mut t) = tbl
                        && let Some(col_name) = attr_val(&e, "name")
                    {
                        t.columns.push(col_name);
                    }
                }
                b"tableStyleInfo" => {
                    if let Some(ref mut t) = tbl {
                        t.style_info = Some(TableStyleInfo {
                            name: attr_val(&e, "name").unwrap_or_default(),
                            show_first_column: attr_bool(&e, "showFirstColumn").unwrap_or(false),
                            show_last_column: attr_bool(&e, "showLastColumn").unwrap_or(false),
                            show_row_stripes: attr_bool(&e, "showRowStripes").unwrap_or(false),
                            show_column_stripes: attr_bool(&e, "showColumnStripes")
                                .unwrap_or(false),
                        });
                    }
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_calc_formula => {
                if let Ok(t) = e.decode() {
                    calc_buf.push_str(&t);
                }
            }
            Ok(Event::GeneralRef(e)) if in_calc_formula => {
                calc_buf.push_str(&decode_general_ref(&e));
            }
            Ok(Event::End(e)) => match local_name_bytes(e.name().as_ref()) {
                b"calculatedColumnFormula" => {
                    in_calc_formula = false;
                    let expr = calc_buf.trim();
                    if !expr.is_empty()
                        && let (Some(t), Some(ci)) = (&mut tbl, cur_col_idx)
                    {
                        t.calculated_column_formulas.insert(ci, expr.to_string());
                    }
                    calc_buf.clear();
                }
                b"tableColumn" => {
                    cur_col_idx = None;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(tbl)
}

fn is_pivot_subtotal_type(t: &str) -> bool {
    matches!(
        t,
        "default"
            | "sum"
            | "countA"
            | "avg"
            | "max"
            | "min"
            | "product"
            | "count"
            | "stdDev"
            | "stdDevP"
            | "var"
            | "varP"
    )
}

fn parse_pivot_table_xml(
    bytes: &[u8],
    part_path: &str,
) -> Result<Option<PivotTableView>, XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut pt = PivotTableView::default();
    let mut has_location = false;
    let mut in_row_items = false;
    let mut in_col_items = false;
    let mut row_item_idx: u32 = 0;
    let mut col_item_idx: u32 = 0;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name_bytes(e.name().as_ref()) {
                b"pivotTableDefinition" => {
                    if let Some(name) = attr_val(&e, "name") {
                        pt.name = name;
                    }
                }
                b"location" => {
                    if let Some(loc) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                        pt.location = loc;
                        pt.first_header_row = attr_val(&e, "firstHeaderRow")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(0);
                        pt.first_data_row = attr_val(&e, "firstDataRow")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        pt.first_data_col = attr_val(&e, "firstDataCol")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        has_location = true;
                    }
                }
                b"pivotTableStyleInfo" => {
                    pt.style_name = attr_val(&e, "name").unwrap_or_default();
                    pt.show_row_headers = attr_bool(&e, "showRowHeaders").unwrap_or(true);
                    pt.show_col_headers = attr_bool(&e, "showColHeaders").unwrap_or(true);
                    pt.show_row_stripes = attr_bool(&e, "showRowStripes").unwrap_or(false);
                    pt.show_col_stripes = attr_bool(&e, "showColStripes").unwrap_or(false);
                    pt.show_last_column = attr_bool(&e, "showLastColumn").unwrap_or(false);
                }
                b"rowItems" => {
                    in_row_items = true;
                    row_item_idx = 0;
                }
                b"colItems" => {
                    in_col_items = true;
                    col_item_idx = 0;
                }
                b"i" if in_row_items => {
                    if let Some(t) = attr_val(&e, "t") {
                        if t == "grand" {
                            pt.grand_total_row_offsets.push(row_item_idx);
                        } else if is_pivot_subtotal_type(&t) {
                            pt.subtotal_row_offsets.push(row_item_idx);
                        }
                    }
                    row_item_idx += 1;
                }
                b"i" if in_col_items => {
                    if let Some(t) = attr_val(&e, "t") {
                        if t == "grand" {
                            pt.grand_total_col_offsets.push(col_item_idx);
                        } else if is_pivot_subtotal_type(&t) {
                            pt.subtotal_col_offsets.push(col_item_idx);
                        }
                    }
                    col_item_idx += 1;
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match local_name_bytes(e.name().as_ref()) {
                b"pivotTableDefinition" => {
                    if let Some(name) = attr_val(&e, "name") {
                        pt.name = name;
                    }
                }
                b"location" => {
                    if let Some(loc) = attr_val(&e, "ref").and_then(|s| parse_range_ref(&s)) {
                        pt.location = loc;
                        pt.first_header_row = attr_val(&e, "firstHeaderRow")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(0);
                        pt.first_data_row = attr_val(&e, "firstDataRow")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        pt.first_data_col = attr_val(&e, "firstDataCol")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(1);
                        has_location = true;
                    }
                }
                b"pivotTableStyleInfo" => {
                    pt.style_name = attr_val(&e, "name").unwrap_or_default();
                    pt.show_row_headers = attr_bool(&e, "showRowHeaders").unwrap_or(true);
                    pt.show_col_headers = attr_bool(&e, "showColHeaders").unwrap_or(true);
                    pt.show_row_stripes = attr_bool(&e, "showRowStripes").unwrap_or(false);
                    pt.show_col_stripes = attr_bool(&e, "showColStripes").unwrap_or(false);
                    pt.show_last_column = attr_bool(&e, "showLastColumn").unwrap_or(false);
                }
                b"i" if in_row_items => {
                    if let Some(t) = attr_val(&e, "t") {
                        if t == "grand" {
                            pt.grand_total_row_offsets.push(row_item_idx);
                        } else if is_pivot_subtotal_type(&t) {
                            pt.subtotal_row_offsets.push(row_item_idx);
                        }
                    }
                    row_item_idx += 1;
                }
                b"i" if in_col_items => {
                    if let Some(t) = attr_val(&e, "t") {
                        if t == "grand" {
                            pt.grand_total_col_offsets.push(col_item_idx);
                        } else if is_pivot_subtotal_type(&t) {
                            pt.subtotal_col_offsets.push(col_item_idx);
                        }
                    }
                    col_item_idx += 1;
                }
                _ => {}
            },
            Ok(Event::End(e)) => match local_name_bytes(e.name().as_ref()) {
                b"rowItems" => in_row_items = false,
                b"colItems" => in_col_items = false,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }

    if has_location { Ok(Some(pt)) } else { Ok(None) }
}

fn parse_comments_xml(
    bytes: &[u8],
    part_path: &str,
    comments_out: &mut HashMap<(u32, u32), String>,
) -> Result<(), XlsxError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut cur_coord: Option<CellCoord> = None;
    let mut in_text = false;
    let mut in_t = false;
    let mut comment_buf = String::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match local_name_bytes(e.name().as_ref()) {
                b"comment" => {
                    cur_coord =
                        attr_val(&e, "ref").and_then(|s| parse_cell_ref(&s).map(|(c, _, _)| c));
                    comment_buf.clear();
                }
                b"text" if cur_coord.is_some() => in_text = true,
                b"t" if in_text => in_t = true,
                _ => {}
            },
            Ok(Event::Text(e)) if in_t => {
                let txt = e.xml_content().map_or_else(
                    |_| String::from_utf8_lossy(e.as_ref()).into_owned(),
                    |c| c.into_owned(),
                );
                comment_buf.push_str(&txt);
            }
            Ok(Event::GeneralRef(e)) if in_t => {
                comment_buf.push_str(&decode_general_ref(&e));
            }
            Ok(Event::CData(e)) if in_t => {
                comment_buf.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::End(e)) => match local_name_bytes(e.name().as_ref()) {
                b"t" => in_t = false,
                b"text" => in_text = false,
                b"comment" => {
                    if let Some(coord) = cur_coord.take() {
                        comments_out
                            .insert((coord.row, coord.col), std::mem::take(&mut comment_buf));
                    }
                    in_text = false;
                    in_t = false;
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(XlsxError::Xml {
                    part: part_path.to_string(),
                    message: e.to_string(),
                });
            }
            _ => {}
        }
        buf.clear();
    }
    Ok(())
}

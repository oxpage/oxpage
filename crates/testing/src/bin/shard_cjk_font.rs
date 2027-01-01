//! Pure-Rust CJK font shard generator for `oxpage`.
//! Subsets `assets/fonts/DroidSansFallbackFull.ttf` into a compact GB2312 Level-1
//! common CJK shard (`assets/fonts/DroidSansCJK-Common.ttf`) with valid `cmap`,
//! `name`, and `OS/2` tables for both browser `FontFace` and `oxpage-font` WASM loading.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use encoding_rs::GB18030;
use oxpage_font::FontManager;
use read_fonts::{FontRef, TableProvider};
use std::collections::BTreeSet;
use std::path::Path;
use subsetter::GlyphRemapper;
use ttf_parser::Face;
use write_fonts::FontBuilder;
use write_fonts::tables::cmap::Cmap;
use write_fonts::types::{GlyphId, Tag};

fn collect_common_cjk_codepoints() -> BTreeSet<char> {
    let mut chars = BTreeSet::new();
    // 1. ASCII, Latin-1, General Punctuation, Arrows/Symbols, CJK Punctuation, Fullwidth forms
    for range in [
        0x0020u32..=0x007E,
        0x00A0..=0x00FF,
        0x2000..=0x206F,
        0x2190..=0x25FF,
        0x3000..=0x303F,
        0xFF00..=0xFFEF,
    ] {
        for cp in range {
            if let Some(ch) = char::from_u32(cp) {
                chars.insert(ch);
            }
        }
    }

    // 2. All 3,755 GB2312 Level-1 common Simplified Chinese characters (0xB0..=0xD7, 0xA1..=0xFE)
    for lead in 0xB0u8..=0xD7u8 {
        let trail_max = if lead == 0xD7 { 0xF9u8 } else { 0xFEu8 };
        for trail in 0xA1u8..=trail_max {
            let pair = [lead, trail];
            let (decoded, _, had_err) = GB18030.decode(&pair);
            if !had_err {
                for ch in decoded.chars() {
                    if ch != '\u{FFFD}' {
                        chars.insert(ch);
                    }
                }
            }
        }
    }

    // 3. Extra high-frequency modern Chinese business/tech characters outside GB2312 Level-1
    for ch in "〇一二三四五六七八九十百千万亿兆￥€£•·—–…「」『』【】《》〈〉（）％℃㎡²³×÷±≠≤≥∞∑∏√∫≈，。、；：？！“”‘’".chars() {
        chars.insert(ch);
    }
    chars
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let src_path = Path::new("assets/fonts/DroidSansFallbackFull.ttf");
    let dst_path = Path::new("assets/fonts/DroidSansCJK-Common.ttf");

    let orig_bytes = std::fs::read(src_path)?;
    let face = Face::parse(&orig_bytes, 0)?;

    let wanted = collect_common_cjk_codepoints();
    let mut remapper = GlyphRemapper::new();
    let mut mappings: Vec<(char, GlyphId)> = Vec::new();

    for ch in wanted {
        if let Some(gid) = face.glyph_index(ch) {
            let new_gid = remapper.remap(gid.0);
            mappings.push((ch, GlyphId::new(u32::from(new_gid))));
        }
    }

    let subset_raw = subsetter::subset(&orig_bytes, 0, &remapper)
        .map_err(|e| format!("subsetter failed: {e:?}"))?;

    // Rebuild final TrueType font combining subsetter's compacted outline/metric tables
    // with a fresh Unicode `cmap` (Format 4/12) plus original `name` and `OS/2` tables.
    let orig_ref = FontRef::new(&orig_bytes)?;
    let sub_ref = FontRef::new(&subset_raw)?;

    let mut builder = FontBuilder::new();
    // Copy all compacted tables from subsetter output
    for rec in sub_ref.table_directory.table_records() {
        let tag = rec.tag.get();
        if tag == Tag::new(b"cmap") {
            continue;
        }
        if let Some(data) = sub_ref.table_data(tag) {
            builder.add_raw(tag, data.as_bytes().to_vec());
        }
    }
    // Copy metadata tables required by fontdb & browser FontFace API
    for tag_bytes in [b"name", b"OS/2", b"post"] {
        let tag = Tag::new(tag_bytes);
        if sub_ref.table_data(tag).is_none()
            && let Some(data) = orig_ref.table_data(tag)
        {
            builder.add_raw(tag, data.as_bytes().to_vec());
        }
    }
    // Build fresh Unicode cmap for all remapped codepoints
    let cmap =
        Cmap::from_mappings(mappings.clone()).map_err(|e| format!("cmap build failed: {e:?}"))?;
    builder.add_table(&cmap)?;

    // Ensure `post` exists if not already copied (version 3.0 minimal post table)
    if orig_ref.post().is_err() && sub_ref.post().is_err() {
        let mut post_v3 = vec![0u8; 32];
        post_v3[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
        builder.add_raw(Tag::new(b"post"), post_v3);
    }

    let final_ttf = builder.build();
    std::fs::write(dst_path, &final_ttf)?;

    // Self-verify with ttf_parser and oxpage_font::FontManager
    let verify_face = Face::parse(&final_ttf, 0)?;
    let mut fm = FontManager::new_empty();
    fm.load_font_bytes(final_ttf.clone());
    assert!(fm.face_count() >= 1, "FontManager failed to load CJK shard");
    for test_ch in [
        '中', '文', '排', '版', '引', '擎', '财', '务', '报', '表', '，', '。',
    ] {
        assert!(
            verify_face.glyph_index(test_ch).is_some(),
            "missing common CJK glyph '{test_ch}'"
        );
    }

    println!(
        "Generated {} ({} glyphs, {} bytes -> {} bytes, {:.1}% smaller)",
        dst_path.display(),
        mappings.len(),
        orig_bytes.len(),
        final_ttf.len(),
        (1.0 - (final_ttf.len() as f64 / orig_bytes.len() as f64)) * 100.0
    );
    Ok(())
}

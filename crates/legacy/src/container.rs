//! Unified Office/ET/DPS container router transparently dispatching modern OOXML,
//! encrypted OOXML, CSV/TSV, and legacy OLE2 binary formats.

use crate::LegacyError;
use crate::cfbf::CfbfArchive;
use crate::csv_loader::{CsvOptions, parse_csv_bytes, parse_csv_bytes_with_options};
use crate::decrypt::{decrypt_ooxml, is_encrypted_ooxml};
use crate::doc::parse_doc_bytes_with_password;
use crate::odf::{OdfKind, detect_odf_kind, parse_odp_bytes, parse_ods_bytes, parse_odt_bytes};
use crate::ppt::parse_ppt_bytes_with_password;
use crate::rtf::{is_rtf_bytes, parse_rtf_bytes};
use crate::xls::parse_xls_bytes_with_password;
use std::path::Path;

/// Unified parsed document across Word/Office, PowerPoint/DPS, and Excel/ET/CSV families.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum UnifiedDocument {
    Docx(oxpage_model::Document),
    Pptx(oxpage_pptx::PresentationDoc),
    Xlsx(oxpage_xlsx::Workbook),
}

/// Returns `true` if `bytes` begins with a ZIP local-file / empty-archive / spanned header.
#[inline]
pub fn is_zip_container(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && (bytes[..4] == *b"PK\x03\x04"
            || bytes[..4] == *b"PK\x05\x06"
            || bytes[..4] == *b"PK\x07\x08")
}

/// Transparently load any supported Office/Office/CSV document by filename, container magic,
/// and optional decryption password.
pub fn load_document(
    filename: &str,
    bytes: &[u8],
    password: Option<&str>,
) -> Result<UnifiedDocument, LegacyError> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());

    // 1. Handle MS-OFFCRYPTO encrypted OOXML containers transparently
    if is_encrypted_ooxml(bytes) {
        let pwd = password.ok_or(LegacyError::PasswordRequired)?;
        let decrypted_zip = decrypt_ooxml(bytes, pwd)?;
        return dispatch_ooxml_zip(ext.as_deref(), &decrypted_zip);
    }

    // 2. Dispatch by extension (with container magic routing for Office/ET/DPS)
    match ext.as_deref() {
        Some("docx") => Ok(UnifiedDocument::Docx(oxpage_docx::parse_docx_bytes(bytes)?)),
        Some("pptx") => Ok(UnifiedDocument::Pptx(oxpage_pptx::parse_pptx_bytes(bytes)?)),
        Some("xlsx" | "xlsm") => Ok(UnifiedDocument::Xlsx(oxpage_xlsx::parse_xlsx_bytes(bytes)?)),
        Some("csv") => Ok(UnifiedDocument::Xlsx(parse_csv_bytes(bytes)?)),
        Some("tsv") => Ok(UnifiedDocument::Xlsx(parse_csv_bytes_with_options(
            bytes,
            &CsvOptions {
                delimiter: Some(b'\t'),
                sheet_name: None,
            },
        )?)),
        Some("xls") => Ok(UnifiedDocument::Xlsx(parse_xls_bytes_with_password(
            bytes, password,
        )?)),
        Some("doc") => Ok(UnifiedDocument::Docx(parse_doc_bytes_with_password(
            bytes, password,
        )?)),
        Some("ppt") => Ok(UnifiedDocument::Pptx(parse_ppt_bytes_with_password(
            bytes, password,
        )?)),
        Some("rtf") => Ok(UnifiedDocument::Docx(parse_rtf_bytes(bytes)?)),
        Some("odt") => Ok(UnifiedDocument::Docx(parse_odt_bytes(bytes)?)),
        Some("ods") => Ok(UnifiedDocument::Xlsx(parse_ods_bytes(bytes)?)),
        Some("odp") => Ok(UnifiedDocument::Pptx(parse_odp_bytes(bytes)?)),
        Some("wps") => {
            if is_zip_container(bytes) {
                Ok(UnifiedDocument::Docx(oxpage_docx::parse_docx_bytes(bytes)?))
            } else if CfbfArchive::is_cfbf(bytes) {
                Ok(UnifiedDocument::Docx(parse_doc_bytes_with_password(
                    bytes, password,
                )?))
            } else {
                Err(LegacyError::InvalidFormat(
                    "unrecognized .wps container (neither ZIP nor OLE2)".into(),
                ))
            }
        }
        Some("et") => {
            if is_zip_container(bytes) {
                Ok(UnifiedDocument::Xlsx(oxpage_xlsx::parse_xlsx_bytes(bytes)?))
            } else if CfbfArchive::is_cfbf(bytes) {
                Ok(UnifiedDocument::Xlsx(parse_xls_bytes_with_password(
                    bytes, password,
                )?))
            } else {
                Err(LegacyError::InvalidFormat(
                    "unrecognized .et container (neither ZIP nor OLE2)".into(),
                ))
            }
        }
        Some("dps") => {
            if is_zip_container(bytes) {
                Ok(UnifiedDocument::Pptx(oxpage_pptx::parse_pptx_bytes(bytes)?))
            } else if CfbfArchive::is_cfbf(bytes) {
                Ok(UnifiedDocument::Pptx(parse_ppt_bytes_with_password(
                    bytes, password,
                )?))
            } else {
                Err(LegacyError::InvalidFormat(
                    "unrecognized .dps container (neither ZIP nor OLE2)".into(),
                ))
            }
        }
        other => dispatch_by_magic(other, bytes, password),
    }
}

fn dispatch_ooxml_zip(ext: Option<&str>, zip_bytes: &[u8]) -> Result<UnifiedDocument, LegacyError> {
    match ext {
        Some("docx" | "wps") => Ok(UnifiedDocument::Docx(oxpage_docx::parse_docx_bytes(
            zip_bytes,
        )?)),
        Some("pptx" | "dps") => Ok(UnifiedDocument::Pptx(oxpage_pptx::parse_pptx_bytes(
            zip_bytes,
        )?)),
        Some("xlsx" | "xlsm" | "et") => Ok(UnifiedDocument::Xlsx(oxpage_xlsx::parse_xlsx_bytes(
            zip_bytes,
        )?)),
        _ => sniff_zip_ooxml(zip_bytes),
    }
}

fn dispatch_by_magic(
    ext: Option<&str>,
    bytes: &[u8],
    password: Option<&str>,
) -> Result<UnifiedDocument, LegacyError> {
    if is_rtf_bytes(bytes) {
        return Ok(UnifiedDocument::Docx(parse_rtf_bytes(bytes)?));
    }
    if is_zip_container(bytes) {
        if let Some(odf) = detect_odf_kind(bytes) {
            return match odf {
                OdfKind::Odt => Ok(UnifiedDocument::Docx(parse_odt_bytes(bytes)?)),
                OdfKind::Ods => Ok(UnifiedDocument::Xlsx(parse_ods_bytes(bytes)?)),
                OdfKind::Odp => Ok(UnifiedDocument::Pptx(parse_odp_bytes(bytes)?)),
            };
        }
        return sniff_zip_ooxml(bytes);
    }
    if CfbfArchive::is_cfbf(bytes) {
        let archive = CfbfArchive::parse(bytes)?;
        if archive.has_stream_ignore_case("WordDocument") {
            return Ok(UnifiedDocument::Docx(parse_doc_bytes_with_password(
                bytes, password,
            )?));
        }
        if archive.has_stream_ignore_case("Workbook") || archive.has_stream_ignore_case("Book") {
            return Ok(UnifiedDocument::Xlsx(parse_xls_bytes_with_password(
                bytes, password,
            )?));
        }
        if archive.has_stream_ignore_case("PowerPoint Document") {
            return Ok(UnifiedDocument::Pptx(parse_ppt_bytes_with_password(
                bytes, password,
            )?));
        }
    }
    Err(LegacyError::Unsupported(format!(
        "unsupported file extension: {}",
        ext.unwrap_or("<none>")
    )))
}

fn sniff_zip_ooxml(zip_bytes: &[u8]) -> Result<UnifiedDocument, LegacyError> {
    if contains_subslice(zip_bytes, b"word/document.xml") {
        Ok(UnifiedDocument::Docx(oxpage_docx::parse_docx_bytes(
            zip_bytes,
        )?))
    } else if contains_subslice(zip_bytes, b"xl/workbook.xml") {
        Ok(UnifiedDocument::Xlsx(oxpage_xlsx::parse_xlsx_bytes(
            zip_bytes,
        )?))
    } else if contains_subslice(zip_bytes, b"ppt/presentation.xml") {
        Ok(UnifiedDocument::Pptx(oxpage_pptx::parse_pptx_bytes(
            zip_bytes,
        )?))
    } else {
        Err(LegacyError::InvalidFormat(
            "ZIP archive does not contain recognizable OOXML entry points".into(),
        ))
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::decrypt::tests::{encrypt_ooxml_agile, encrypt_ooxml_standard};
    use crate::doc::tests::build_synthetic_doc;
    use crate::ppt::tests::build_synthetic_ppt;
    use crate::xls::tests::build_synthetic_xls;

    /// Minimal pure-Rust uncompressed (Store, method=0) ZIP builder for tests.
    fn build_stored_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }

        let mut out = Vec::new();
        let mut central_dir = Vec::new();

        for &(name, data) in files {
            let local_off = out.len() as u32;
            let name_bytes = name.as_bytes();
            let crc = crc32(data);
            let size = data.len() as u32;

            // Local file header
            out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method = store
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory file header
            central_dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&20u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes());
            central_dir.extend_from_slice(&crc.to_le_bytes());
            central_dir.extend_from_slice(&size.to_le_bytes());
            central_dir.extend_from_slice(&size.to_le_bytes());
            central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra
            central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment
            central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk
            central_dir.extend_from_slice(&0u16.to_le_bytes()); // int attrs
            central_dir.extend_from_slice(&0u32.to_le_bytes()); // ext attrs
            central_dir.extend_from_slice(&local_off.to_le_bytes());
            central_dir.extend_from_slice(name_bytes);
        }

        let cd_off = out.len() as u32;
        let cd_size = central_dir.len() as u32;
        out.extend_from_slice(&central_dir);

        // End of central directory record
        out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn minimal_docx_zip() -> Vec<u8> {
        let doc_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>Hello WPS ZIP</w:t></w:r></w:p></w:body>
</w:document>"#;
        build_stored_zip(&[("word/document.xml", doc_xml)])
    }

    fn minimal_xlsx_zip() -> Vec<u8> {
        let wb_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="ETSheet" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
        let rels_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
        let sheet_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData>
</worksheet>"#;
        build_stored_zip(&[
            ("xl/workbook.xml", wb_xml),
            ("xl/_rels/workbook.xml.rels", rels_xml),
            ("xl/worksheets/sheet1.xml", sheet_xml),
        ])
    }

    fn minimal_pptx_zip() -> Vec<u8> {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="6858000"/>
</p:presentation>"#;
        let rels_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
</p:sld>"#;
        build_stored_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", rels_xml),
            ("ppt/slides/slide1.xml", slide_xml),
        ])
    }

    #[test]
    fn routes_wps_et_dps_both_zip_and_ole2_and_csv() {
        // Office ZIP vs OLE2
        let wps_zip = minimal_docx_zip();
        assert!(matches!(
            load_document("memo.wps", &wps_zip, None).unwrap(),
            UnifiedDocument::Docx(_)
        ));
        let wps_ole2 = build_synthetic_doc();
        assert!(matches!(
            load_document("legacy.wps", &wps_ole2, None).unwrap(),
            UnifiedDocument::Docx(_)
        ));

        // ET ZIP vs OLE2
        let et_zip = minimal_xlsx_zip();
        match load_document("budget.et", &et_zip, None).unwrap() {
            UnifiedDocument::Xlsx(wb) => assert_eq!(wb.sheets[0].name, "ETSheet"),
            _ => panic!("expected Xlsx"),
        }
        let et_ole2 = build_synthetic_xls();
        match load_document("old_budget.et", &et_ole2, None).unwrap() {
            UnifiedDocument::Xlsx(wb) => assert_eq!(wb.sheets[0].name, "Sales1"),
            _ => panic!("expected Xlsx"),
        }

        // DPS ZIP vs OLE2
        let dps_zip = minimal_pptx_zip();
        assert!(matches!(
            load_document("deck.dps", &dps_zip, None).unwrap(),
            UnifiedDocument::Pptx(p) if p.slides.len() == 1
        ));
        let dps_ole2 = build_synthetic_ppt();
        assert!(matches!(
            load_document("old_deck.dps", &dps_ole2, None).unwrap(),
            UnifiedDocument::Pptx(p) if p.slides.len() == 2
        ));

        // CSV & TSV
        assert!(matches!(
            load_document("data.csv", b"a,b\n1,2\n", None).unwrap(),
            UnifiedDocument::Xlsx(_)
        ));
        assert!(matches!(
            load_document("data.tsv", b"a\tb\n1\t2\n", None).unwrap(),
            UnifiedDocument::Xlsx(_)
        ));
    }

    #[test]
    fn routes_encrypted_ooxml_agile_and_standard_end_to_end() {
        let docx_zip = minimal_docx_zip();
        let agile_enc = encrypt_ooxml_agile(&docx_zip, "open-sesame");

        // Missing password -> PasswordRequired
        assert!(matches!(
            load_document("secret.docx", &agile_enc, None),
            Err(LegacyError::PasswordRequired)
        ));
        // Wrong password -> InvalidPassword
        assert!(matches!(
            load_document("secret.docx", &agile_enc, Some("wrong")),
            Err(LegacyError::InvalidPassword)
        ));
        // Correct password -> decrypted & parsed Docx!
        assert!(matches!(
            load_document("secret.docx", &agile_enc, Some("open-sesame")).unwrap(),
            UnifiedDocument::Docx(d) if !d.sections.is_empty()
        ));

        let xlsx_zip = minimal_xlsx_zip();
        let std_enc = encrypt_ooxml_standard(&xlsx_zip, "std123");
        assert!(matches!(
            load_document("secret.xlsx", &std_enc, Some("std123")).unwrap(),
            UnifiedDocument::Xlsx(wb) if wb.sheets[0].name == "ETSheet"
        ));
    }
}

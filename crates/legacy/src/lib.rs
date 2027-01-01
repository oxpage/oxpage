//! Pure-Rust multi-format legacy & container decoders (CSV/TSV, OLE2/CFBF, BIFF8 XLS,
//! WW8 DOC, PPT 97-2003, OOXML/OLE2 container router, and OOXML Standard/Agile decryption).
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

pub mod cfbf;
pub mod container;
pub mod csv_loader;
pub mod decrypt;
pub mod doc;
pub mod legacy_crypto;
pub mod odf;
pub mod ole_objects;
pub mod ppt;
pub mod rtf;
pub mod xls;

use thiserror::Error;

/// Unified error type returned by all `oxpage-legacy` parsers, decryptors, and container routers.
#[derive(Debug, Error)]
pub enum LegacyError {
    #[error("invalid or unsupported container format: {0}")]
    InvalidFormat(String),
    #[error("invalid CFBF compound file: {0}")]
    InvalidCfbf(String),
    #[error("missing required stream: {0}")]
    MissingStream(String),
    #[error("corrupted binary structure: {0}")]
    Corrupted(String),
    #[error("unsupported feature or version: {0}")]
    Unsupported(String),
    #[error("password required to open encrypted document")]
    PasswordRequired,
    #[error("invalid password for encrypted document")]
    InvalidPassword,
    #[error("decryption failed: {0}")]
    Decryption(String),
    #[error("CSV parse error: {0}")]
    Csv(String),
    #[error("security limit exceeded: {0}")]
    Limit(#[from] oxpage_model::LimitError),
    #[error("DOCX parse error: {0}")]
    Docx(#[from] oxpage_docx::DocxError),
    #[error("PPTX parse error: {0}")]
    Pptx(#[from] oxpage_pptx::PptxError),
    #[error("XLSX parse error: {0}")]
    Xlsx(#[from] oxpage_xlsx::XlsxError),
}

pub use cfbf::CfbfArchive;
pub use container::{UnifiedDocument, load_document};
pub use csv_loader::{CsvOptions, parse_csv_bytes, parse_csv_bytes_with_options};
pub use decrypt::{decrypt_ooxml, is_encrypted_ooxml};
pub use doc::{parse_doc_bytes, parse_doc_bytes_with_password};
pub use odf::{OdfKind, detect_odf_kind, parse_odp_bytes, parse_ods_bytes, parse_odt_bytes};
pub use ole_objects::EmbeddedOleObject;
pub use ppt::{parse_ppt_bytes, parse_ppt_bytes_with_password};
pub use rtf::{is_rtf_bytes, parse_rtf_bytes};
pub use xls::{parse_xls_bytes, parse_xls_bytes_with_password};

//! CLI tool for high-speed DOCX/PPTX/XLSX layout JSON export, SVG/PNG/PDF rendering, and performance benchmarking.
#![allow(clippy::print_stdout, clippy::print_stderr)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use oxpage_docx::parse_docx_bytes;
use oxpage_font::FontManager;
use oxpage_legacy::{UnifiedDocument, load_document};
use oxpage_pagination::paginate_document;
use oxpage_pptx::{
    PptxLayoutOptions, layout_presentation, layout_presentation_with_options, parse_pptx_bytes,
};
use oxpage_render::{
    render_page_png, render_page_svg, render_scene_png, render_scene_svg_with_media,
};
use oxpage_xlsx::{evaluate_workbook, layout_viewport, layout_workbook_print, parse_xlsx_bytes};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn read_rss_mb() -> f64 {
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:")
                && let Some(kb_str) = rest.split_whitespace().next()
                && let Ok(kb) = kb_str.parse::<f64>()
            {
                return kb / 1024.0;
            }
        }
    }
    0.0
}

fn load_fonts(font_dir: Option<&Path>) -> FontManager {
    let mut fm = FontManager::new();
    if let Some(d) = font_dir {
        fm.load_font_dir(d);
    } else {
        let win_fonts = Path::new("/mnt/c/Windows/Fonts");
        if win_fonts.exists() {
            fm.load_font_dir(win_fonts);
        }
    }
    fm
}

fn print_usage() {
    println!(
        "oxpage {} — Pure-Rust, zero-AGPL Office document layout & rendering CLI",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("USAGE:");
    println!(
        "  oxpage render <input> -o <out> [--format png|svg|pdf] [--dpi 150] [--font-dir <dir>] [--password <pwd>]"
    );
    println!("  oxpage info <input> [--font-dir <dir>] [--password <pwd>]");
    println!("  oxpage --version | --help");
    println!();
    println!("SUPPORTED INPUTS:");
    println!("  .docx, .pptx, .xlsx, .csv, .tsv, .doc, .xls, .ppt (plus encrypted OOXML)");
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 || matches!(args[1].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return Ok(());
    }
    if matches!(args[1].as_str(), "-V" | "--version" | "version") {
        println!("oxpage {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let cmd = args[1].as_str();
    if cmd == "render" || cmd == "info" {
        if args.len() < 3 {
            print_usage();
            std::process::exit(2);
        }
        let input = Path::new(&args[2]);
        let mut out_path: Option<PathBuf> = None;
        let mut format = String::from("png");
        let mut dpi: f64 = 150.0;
        let mut font_dir: Option<PathBuf> = None;
        let mut password: Option<String> = None;
        let mut include_hidden = false;

        let mut i = 3;
        while i < args.len() {
            match args[i].as_str() {
                "-o" | "--out" | "--output" if i + 1 < args.len() => {
                    out_path = Some(PathBuf::from(&args[i + 1]));
                    i += 2;
                }
                "-f" | "--format" if i + 1 < args.len() => {
                    format = args[i + 1].to_ascii_lowercase();
                    i += 2;
                }
                "--dpi" if i + 1 < args.len() => {
                    dpi = args[i + 1].parse::<f64>().unwrap_or(150.0);
                    i += 2;
                }
                "--font-dir" if i + 1 < args.len() => {
                    font_dir = Some(PathBuf::from(&args[i + 1]));
                    i += 2;
                }
                "--password" if i + 1 < args.len() => {
                    password = Some(args[i + 1].clone());
                    i += 2;
                }
                "--include-hidden" => {
                    include_hidden = true;
                    i += 1;
                }
                other if !other.starts_with('-') && out_path.is_none() => {
                    out_path = Some(PathBuf::from(other));
                    i += 1;
                }
                _ => i += 1,
            }
        }

        let mut engine = oxpage::Engine::new();
        if let Some(ref d) = font_dir {
            engine.load_font_dir(d);
        } else {
            let win_fonts = Path::new("/mnt/c/Windows/Fonts");
            if win_fonts.exists() {
                engine.load_font_dir(win_fonts);
            }
        }

        let t0 = Instant::now();
        let mut doc = engine.open_with_options(
            input,
            &oxpage::OpenOptions {
                password,
                include_hidden_slides: include_hidden,
                force_recalc_formulas: false,
            },
        )?;
        if let Some(ref d) = font_dir {
            doc.load_font_dir(d);
        }
        let open_ms = (t0.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;

        if cmd == "info" {
            let info = doc.info();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "file": input.display().to_string(),
                    "kind": info.kind,
                    "pageCount": info.page_count,
                    "sheetNames": info.sheet_names,
                    "pages": info.pages,
                    "openMs": open_ms,
                }))?
            );
            return Ok(());
        }

        let target = out_path.unwrap_or_else(|| {
            if format == "pdf" {
                PathBuf::from("output.pdf")
            } else {
                PathBuf::from("out")
            }
        });
        let t_render = Instant::now();
        let written: Vec<String> = match format.as_str() {
            "pdf" => {
                let pdf_target = if target.is_dir()
                    || target
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| !e.eq_ignore_ascii_case("pdf"))
                        .unwrap_or(true)
                {
                    fs::create_dir_all(&target)?;
                    let stem = input
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("document");
                    target.join(format!("{stem}.pdf"))
                } else {
                    target
                };
                doc.export_pdf(&pdf_target)?;
                vec![pdf_target.display().to_string()]
            }
            "svg" => doc
                .export_svgs(&target)?
                .into_iter()
                .map(|p| p.display().to_string())
                .collect(),
            "png" => doc
                .export_pngs(&target, dpi)?
                .into_iter()
                .map(|p| p.display().to_string())
                .collect(),
            other => {
                eprintln!("Unsupported format '{other}'. Expected one of: png, svg, pdf");
                std::process::exit(2);
            }
        };
        let render_ms = (t_render.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "kind": doc.kind(),
                "format": format,
                "pages": doc.page_count(),
                "openMs": open_ms,
                "renderMs": render_ms,
                "outputs": written,
            }))?
        );
        return Ok(());
    }

    if args.len() < 3 {
        print_usage();
        std::process::exit(2);
    }
    let mut font_dir: Option<PathBuf> = None;
    let mut dpi: f64 = 150.0;
    let mut also_png = false;
    let mut include_hidden = false;
    let mut i = 3;
    while i < args.len() {
        if args[i] == "--font-dir" && i + 1 < args.len() {
            font_dir = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if args[i] == "--dpi" && i + 1 < args.len() {
            dpi = args[i + 1].parse::<f64>().unwrap_or(150.0);
            i += 2;
        } else if args[i] == "--render-png" {
            also_png = true;
            i += 1;
        } else if args[i] == "--include-hidden" {
            include_hidden = true;
            i += 1;
        } else {
            i += 1;
        }
    }

    match cmd {
        "layout" => {
            let input = Path::new(&args[2]);
            let output = Path::new(&args[3]);
            let t0 = Instant::now();
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let t_parse0 = Instant::now();
            let doc = parse_docx_bytes(&bytes)?;
            let parse_ms = t_parse0.elapsed().as_secs_f64() * 1000.0;
            let t_lay0 = Instant::now();
            let layout = paginate_document(&doc, &mut fm);
            let lay_ms = t_lay0.elapsed().as_secs_f64() * 1000.0;
            let total_ms = t0.elapsed().as_secs_f64() * 1000.0;

            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)?;
            }
            let json = serde_json::to_string_pretty(&layout)?;
            fs::write(output, json)?;
            println!(
                "{{\"pages\":{},\"parse_ms\":{:.2},\"layout_ms\":{:.2},\"total_ms\":{:.2},\"rss_mb\":{:.2}}}",
                layout.page_count,
                parse_ms,
                lay_ms,
                total_ms,
                read_rss_mb()
            );
        }
        "render-png" => {
            let input = Path::new(&args[2]);
            let out_dir = Path::new(&args[3]);
            fs::create_dir_all(out_dir)?;
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let doc = parse_docx_bytes(&bytes)?;
            let layout = paginate_document(&doc, &mut fm);
            for (idx, pg) in layout.pages.iter().enumerate() {
                if let Some(png_bytes) = render_page_png(pg, dpi, &mut fm) {
                    fs::write(out_dir.join(format!("page_{:03}.png", idx + 1)), png_bytes)?;
                }
            }
            println!("{{\"rendered_pages\":{}}}", layout.page_count);
        }
        "render-svg" => {
            let input = Path::new(&args[2]);
            let out_dir = Path::new(&args[3]);
            fs::create_dir_all(out_dir)?;
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let doc = parse_docx_bytes(&bytes)?;
            let layout = paginate_document(&doc, &mut fm);
            for (idx, pg) in layout.pages.iter().enumerate() {
                let svg = render_page_svg(pg);
                fs::write(out_dir.join(format!("page_{:03}.svg", idx + 1)), svg)?;
            }
            println!("{{\"rendered_pages\":{}}}", layout.page_count);
        }
        "batch" => {
            let fixtures_root = Path::new(&args[2]);
            let out_root = Path::new(&args[3]);
            let t_load = Instant::now();
            let mut fm = load_fonts(font_dir.as_deref());
            let font_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

            let mut docx_files: Vec<PathBuf> = Vec::new();
            collect_docx(fixtures_root, &mut docx_files)?;
            docx_files.sort();

            let mut perf_entries = Vec::new();
            for path in &docx_files {
                let rel = path.strip_prefix(fixtures_root).unwrap_or(path);
                let out_path = out_root.join(rel).with_extension("json");
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p)?;
                }
                let bytes = fs::read(path)?;
                let t0 = Instant::now();
                let doc = parse_docx_bytes(&bytes)?;
                let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let t1 = Instant::now();
                let layout = paginate_document(&doc, &mut fm);
                let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                fs::write(&out_path, serde_json::to_string(&layout)?)?;
                perf_entries.push(serde_json::json!({
                    "rel": rel.to_string_lossy(),
                    "pages": layout.page_count,
                    "parse_ms": (parse_ms * 100.0).round() / 100.0,
                    "layout_ms": (layout_ms * 100.0).round() / 100.0,
                }));
            }
            let summary = serde_json::json!({
                "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                "count": docx_files.len(),
                "rss_mb": (read_rss_mb() * 100.0).round() / 100.0,
                "cases": perf_entries,
            });
            fs::write(
                out_root.join("rust_batch_perf.json"),
                serde_json::to_string_pretty(&summary)?,
            )?;
            println!(
                "{}",
                serde_json::json!({
                    "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                    "processed": docx_files.len(),
                    "rss_mb": (read_rss_mb() * 100.0).round() / 100.0
                })
            );
        }
        "pptx-layout" => {
            let input = Path::new(&args[2]);
            let output = Path::new(&args[3]);
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let t0 = Instant::now();
            let pres = parse_pptx_bytes(&bytes)?;
            let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            let res = layout_presentation(&pres, &mut fm);
            let lay_ms = t1.elapsed().as_secs_f64() * 1000.0;
            if let Some(p) = output.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(output, serde_json::to_string_pretty(&res)?)?;
            println!(
                "{{\"slides\":{},\"parse_ms\":{:.2},\"layout_ms\":{:.2},\"rss_mb\":{:.2}}}",
                res.slides_meta.len(),
                parse_ms,
                lay_ms,
                read_rss_mb()
            );
        }
        "pptx-render-png" => {
            let input = Path::new(&args[2]);
            let out_dir = Path::new(&args[3]);
            fs::create_dir_all(out_dir)?;
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let pres = parse_pptx_bytes(&bytes)?;
            let res = layout_presentation_with_options(
                &pres,
                &mut fm,
                PptxLayoutOptions {
                    include_hidden_slides: include_hidden,
                },
            );
            for (idx, pg) in res.scene.pages.iter().enumerate() {
                if let Some(png) = render_scene_png(pg, &res.scene.media, dpi, &mut fm) {
                    fs::write(out_dir.join(format!("slide_{:03}.png", idx + 1)), png)?;
                }
            }
            println!("{{\"rendered_slides\":{}}}", res.scene.pages.len());
        }
        "pptx-render-svg" => {
            let input = Path::new(&args[2]);
            let out_dir = Path::new(&args[3]);
            fs::create_dir_all(out_dir)?;
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let pres = parse_pptx_bytes(&bytes)?;
            let res = layout_presentation_with_options(
                &pres,
                &mut fm,
                PptxLayoutOptions {
                    include_hidden_slides: include_hidden,
                },
            );
            for (idx, pg) in res.scene.pages.iter().enumerate() {
                let svg = render_scene_svg_with_media(pg, &res.scene.media);
                fs::write(out_dir.join(format!("slide_{:03}.svg", idx + 1)), svg)?;
            }
            println!("{{\"rendered_slides\":{}}}", res.scene.pages.len());
        }
        "pptx-batch" => {
            let fixtures_root = Path::new(&args[2]);
            let out_root = Path::new(&args[3]);
            let t_load = Instant::now();
            let mut fm = load_fonts(font_dir.as_deref());
            let font_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
            let mut files: Vec<PathBuf> = Vec::new();
            collect_ext(fixtures_root, "pptx", &mut files)?;
            files.sort();
            let mut perf_entries = Vec::new();
            for path in &files {
                let rel = path.strip_prefix(fixtures_root).unwrap_or(path);
                let out_path = out_root.join(rel).with_extension("json");
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p)?;
                }
                let bytes = fs::read(path)?;
                let t0 = Instant::now();
                let pres = parse_pptx_bytes(&bytes)?;
                let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let t1 = Instant::now();
                let res = layout_presentation(&pres, &mut fm);
                let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                fs::write(&out_path, serde_json::to_string(&res.slides_meta)?)?;
                let mut render_ms = 0.0;
                if also_png {
                    let t2 = Instant::now();
                    let png_dir = out_path.with_extension("");
                    let png_dir = PathBuf::from(format!("{}_png", png_dir.to_string_lossy()));
                    fs::create_dir_all(&png_dir)?;
                    for (idx, pg) in res.scene.pages.iter().enumerate() {
                        if let Some(png) = render_scene_png(pg, &res.scene.media, dpi, &mut fm) {
                            fs::write(png_dir.join(format!("slide_{:03}.png", idx + 1)), png)?;
                        }
                    }
                    render_ms = t2.elapsed().as_secs_f64() * 1000.0;
                }
                perf_entries.push(serde_json::json!({
                    "rel": rel.to_string_lossy(),
                    "slides": res.slides_meta.len(),
                    "parse_ms": (parse_ms * 100.0).round() / 100.0,
                    "layout_ms": (layout_ms * 100.0).round() / 100.0,
                    "render_ms": (render_ms * 100.0).round() / 100.0,
                }));
            }
            let summary = serde_json::json!({
                "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                "count": files.len(),
                "rss_mb": (read_rss_mb() * 100.0).round() / 100.0,
                "cases": perf_entries,
            });
            fs::write(
                out_root.join("rust_pptx_batch_perf.json"),
                serde_json::to_string_pretty(&summary)?,
            )?;
            println!(
                "{}",
                serde_json::json!({
                    "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                    "processed": files.len(),
                    "rss_mb": (read_rss_mb() * 100.0).round() / 100.0
                })
            );
        }
        "xlsx-layout" => {
            let input = Path::new(&args[2]);
            let output = Path::new(&args[3]);
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let t0 = Instant::now();
            let mut wb = parse_xlsx_bytes(&bytes)?;
            let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t_eval = Instant::now();
            evaluate_workbook(&mut wb, true);
            let eval_ms = t_eval.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            let res = layout_workbook_print(&wb, &mut fm);
            let lay_ms = t1.elapsed().as_secs_f64() * 1000.0;
            if let Some(p) = output.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(output, serde_json::to_string_pretty(&res.sheets_meta)?)?;
            println!(
                "{{\"sheets\":{},\"pages\":{},\"parse_ms\":{:.2},\"eval_ms\":{:.2},\"layout_ms\":{:.2},\"rss_mb\":{:.2}}}",
                res.sheets_meta.len(),
                res.scene.page_count,
                parse_ms,
                eval_ms,
                lay_ms,
                read_rss_mb()
            );
        }
        "xlsx-batch" => {
            let fixtures_root = Path::new(&args[2]);
            let out_root = Path::new(&args[3]);
            let t_load = Instant::now();
            let mut fm = load_fonts(font_dir.as_deref());
            let font_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;
            let mut files: Vec<PathBuf> = Vec::new();
            collect_ext(fixtures_root, "xlsx", &mut files)?;
            files.sort();
            let mut perf_entries = Vec::new();
            for path in &files {
                let rel = path.strip_prefix(fixtures_root).unwrap_or(path);
                let rel_str = rel.to_string_lossy();
                // Skip huge 500k/1M scale workbooks in standard print batch (handled by xlsx-scale-bench)
                if rel_str.contains("xlsx_p14_scale") {
                    continue;
                }
                let out_path = out_root.join(rel).with_extension("json");
                if let Some(p) = out_path.parent() {
                    fs::create_dir_all(p)?;
                }
                let bytes = fs::read(path)?;
                let t0 = Instant::now();
                let mut wb = parse_xlsx_bytes(&bytes)?;
                let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let t_eval = Instant::now();
                evaluate_workbook(&mut wb, true);
                let eval_ms = t_eval.elapsed().as_secs_f64() * 1000.0;
                let t1 = Instant::now();
                let res = layout_workbook_print(&wb, &mut fm);
                let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                fs::write(&out_path, serde_json::to_string(&res.sheets_meta)?)?;
                let mut render_ms = 0.0;
                if also_png {
                    let t2 = Instant::now();
                    if let Some(first_pg) = res.scene.pages.first()
                        && let Some(png) =
                            render_scene_png(first_pg, &res.scene.media, dpi, &mut fm)
                    {
                        let png_p = out_path.with_extension("png");
                        fs::write(png_p, png)?;
                    }
                    render_ms = t2.elapsed().as_secs_f64() * 1000.0;
                }
                perf_entries.push(serde_json::json!({
                    "rel": rel_str,
                    "sheets": res.sheets_meta.len(),
                    "pages": res.scene.page_count,
                    "parse_ms": (parse_ms * 100.0).round() / 100.0,
                    "eval_ms": (eval_ms * 100.0).round() / 100.0,
                    "layout_ms": (layout_ms * 100.0).round() / 100.0,
                    "render_ms": (render_ms * 100.0).round() / 100.0,
                }));
            }
            let summary = serde_json::json!({
                "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                "count": perf_entries.len(),
                "rss_mb": (read_rss_mb() * 100.0).round() / 100.0,
                "cases": perf_entries,
            });
            fs::write(
                out_root.join("rust_xlsx_batch_perf.json"),
                serde_json::to_string_pretty(&summary)?,
            )?;
            println!(
                "{}",
                serde_json::json!({
                    "font_load_ms": (font_load_ms * 100.0).round() / 100.0,
                    "processed": perf_entries.len(),
                    "rss_mb": (read_rss_mb() * 100.0).round() / 100.0
                })
            );
        }
        "xlsx-scale-bench" => {
            let scale_dir = Path::new(&args[2]);
            let out_json = Path::new(&args[3]);
            let mut fm = load_fonts(font_dir.as_deref());
            let mut files: Vec<PathBuf> = Vec::new();
            collect_ext(scale_dir, "xlsx", &mut files)?;
            files.sort();
            let mut entries = Vec::new();
            for path in &files {
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("unknown")
                    .to_string();
                let size_mb = fs::metadata(path)
                    .map(|m| m.len() as f64 / 1_048_576.0)
                    .unwrap_or(0.0);
                let bytes = fs::read(path)?;
                let t0 = Instant::now();
                let mut wb = parse_xlsx_bytes(&bytes)?;
                let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
                let t_eval = Instant::now();
                evaluate_workbook(&mut wb, false);
                let eval_ms = t_eval.elapsed().as_secs_f64() * 1000.0;
                // First viewport render (1280x720 pt) + random jump to row 500k (y = 7,000,000 pt)
                let t_vp0 = Instant::now();
                let vp0 = layout_viewport(&wb, 0, 0.0, 0.0, 960.0, 540.0, &mut fm);
                let first_vp_ms = t_vp0.elapsed().as_secs_f64() * 1000.0;
                let t_jump = Instant::now();
                let vp_jump = layout_viewport(&wb, 0, 0.0, 5_000_000.0, 960.0, 540.0, &mut fm);
                let random_jump_ms = t_jump.elapsed().as_secs_f64() * 1000.0;
                let cell_count: usize = wb.sheets.iter().map(|s| s.cells.len()).sum();
                entries.push(serde_json::json!({
                    "case_id": name,
                    "file_mb": (size_mb * 100.0).round() / 100.0,
                    "sheets": wb.sheets.len(),
                    "cells": cell_count,
                    "parse_ms": (parse_ms * 100.0).round() / 100.0,
                    "eval_ms": (eval_ms * 100.0).round() / 100.0,
                    "first_viewport_ms": (first_vp_ms * 100.0).round() / 100.0,
                    "first_viewport_cmds": vp0.cmds.len(),
                    "random_jump_ms": (random_jump_ms * 100.0).round() / 100.0,
                    "jump_cmds": vp_jump.cmds.len(),
                    "rss_mb": (read_rss_mb() * 100.0).round() / 100.0,
                }));
            }
            if let Some(p) = out_json.parent() {
                fs::create_dir_all(p)?;
            }
            fs::write(out_json, serde_json::to_string_pretty(&entries)?)?;
            println!("{}", serde_json::to_string_pretty(&entries)?);
        }
        "render-any" => {
            let input = Path::new(&args[2]);
            let out_dir = Path::new(&args[3]);
            fs::create_dir_all(out_dir)?;
            let mut fm = load_fonts(font_dir.as_deref());
            let bytes = fs::read(input)?;
            let filename = input
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("document");
            let t0 = Instant::now();
            let doc = load_document(filename, &bytes, None)?;
            let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            match doc {
                UnifiedDocument::Docx(d) => {
                    let layout = paginate_document(&d, &mut fm);
                    let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                    let mut text_chars = 0usize;
                    for (idx, pg) in layout.pages.iter().enumerate() {
                        text_chars += pg.char_count;
                        if let Some(png) = render_page_png(pg, dpi, &mut fm) {
                            fs::write(out_dir.join(format!("page_{:03}.png", idx + 1)), png)?;
                        }
                    }
                    println!(
                        "{}",
                        serde_json::json!({
                            "kind": "docx",
                            "pages": layout.page_count,
                            "text_chars": text_chars,
                            "parse_ms": (parse_ms * 100.0).round() / 100.0,
                            "layout_ms": (layout_ms * 100.0).round() / 100.0,
                        })
                    );
                }
                UnifiedDocument::Pptx(pres) => {
                    let res = layout_presentation_with_options(
                        &pres,
                        &mut fm,
                        PptxLayoutOptions {
                            include_hidden_slides: include_hidden,
                        },
                    );
                    let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                    let text_chars: usize = res
                        .scene
                        .pages
                        .iter()
                        .flat_map(|pg| pg.cmds.iter())
                        .map(|cmd| match cmd {
                            oxpage_model::SceneCmd::DrawText(t) => t.text.chars().count(),
                            _ => 0,
                        })
                        .sum();
                    for (idx, pg) in res.scene.pages.iter().enumerate() {
                        if let Some(png) = render_scene_png(pg, &res.scene.media, dpi, &mut fm) {
                            fs::write(out_dir.join(format!("page_{:03}.png", idx + 1)), png)?;
                        }
                    }
                    println!(
                        "{}",
                        serde_json::json!({
                            "kind": "pptx",
                            "pages": res.scene.pages.len(),
                            "text_chars": text_chars,
                            "parse_ms": (parse_ms * 100.0).round() / 100.0,
                            "layout_ms": (layout_ms * 100.0).round() / 100.0,
                        })
                    );
                }
                UnifiedDocument::Xlsx(mut wb) => {
                    evaluate_workbook(&mut wb, true);
                    let res = layout_workbook_print(&wb, &mut fm);
                    let layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
                    let cell_count: usize = wb.sheets.iter().map(|s| s.cells.len()).sum();
                    for (idx, pg) in res.scene.pages.iter().enumerate() {
                        if let Some(png) = render_scene_png(pg, &res.scene.media, dpi, &mut fm) {
                            fs::write(out_dir.join(format!("page_{:03}.png", idx + 1)), png)?;
                        }
                    }
                    println!(
                        "{}",
                        serde_json::json!({
                            "kind": "xlsx",
                            "sheets": wb.sheets.len(),
                            "pages": res.scene.pages.len(),
                            "cells": cell_count,
                            "parse_ms": (parse_ms * 100.0).round() / 100.0,
                            "layout_ms": (layout_ms * 100.0).round() / 100.0,
                        })
                    );
                }
            }
        }
        _ => {
            eprintln!("Unknown command: {cmd}");
            std::process::exit(2);
        }
    }
    Ok(())
}

fn collect_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<(), std::io::Error> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_ext(&p, ext, out)?;
        } else if p.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(p);
        }
    }
    Ok(())
}

fn collect_docx(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), std::io::Error> {
    collect_ext(dir, "docx", out)
}

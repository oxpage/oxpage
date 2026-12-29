//! Automated Rust regression tests verifying Office/CJK layout rules.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

#[cfg(test)]
mod tests {
    use oxpage_docx::parse_docx_bytes;
    use oxpage_drawing::rotated_extent_pt;
    use oxpage_font::FontManager;
    use oxpage_layout::compute_line_box_height;
    use oxpage_model::*;
    use oxpage_pagination::paginate_document;
    use oxpage_pptx::{layout_presentation, parse_pptx_bytes};
    use oxpage_render::{render_page_svg, render_scene_png, render_scene_svg};
    use oxpage_xlsx::{
        ColumnWidthConfig, evaluate_workbook, excel_serial_to_ymd, layout_viewport,
        layout_workbook_print, parse_xlsx_bytes, xml_col_width_to_pt,
    };
    use std::path::Path;

    fn test_fonts() -> FontManager {
        let mut fm = FontManager::new();
        let win = Path::new("/mnt/c/Windows/Fonts");
        if win.exists() {
            fm.load_font_dir(win);
        }
        fm
    }

    #[test]
    fn verify_exact_line_spacing_baseline_80_pct() {
        let ppr = ParaProps {
            line_twips: Some(300), // 15 pt
            line_rule: Some(LineSpacingRule::Exact),
            ..ParaProps::default()
        };
        let sec = SectionProps::default();
        let (h, base) = compute_line_box_height(9.0, 1.5, 13.65, &ppr, &sec);
        assert!((h - 15.0).abs() < 1e-6);
        assert!((base - 12.0).abs() < 1e-6);
    }

    #[test]
    fn verify_45deg_rotated_image_aabb() {
        let drw = Drawing {
            inline: true,
            cx_emu: 1_828_800, // 144 pt
            cy_emu: 914_400,   // 72 pt
            rot_deg: 45.0,
            crop_left: 0.0,
            rid: None,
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
        };
        let (w, h) = rotated_extent_pt(&drw);
        assert!((w - 152.735_064_7).abs() < 1e-3);
        assert!((h - 152.735_064_7).abs() < 1e-3);
    }

    #[test]
    fn verify_docgrid_312_line_pitch_snap() {
        let ppr = ParaProps {
            line_twips: Some(240),
            line_rule: Some(LineSpacingRule::Auto),
            snap_to_grid: Some(true),
            ..ParaProps::default()
        };
        let sec_lines = SectionProps {
            doc_grid_type: Some("lines".to_string()),
            doc_grid_line_pitch: Some(312), // 15.6 pt
            ..SectionProps::default()
        };
        let (h_small, _) = compute_line_box_height(10.5, 3.15, 13.65, &ppr, &sec_lines);
        assert!((h_small - 15.6).abs() < 1e-6);
        let (h_big, _) = compute_line_box_height(15.0, 5.8, 20.8, &ppr, &sec_lines);
        assert!((h_big - 31.2).abs() < 1e-6);

        // docGrid type="default" disables vertical snapping
        let sec_def = SectionProps {
            doc_grid_type: Some("default".to_string()),
            doc_grid_line_pitch: Some(312),
            ..SectionProps::default()
        };
        let (h_def, _) = compute_line_box_height(10.5, 3.15, 13.65, &ppr, &sec_def);
        assert!((h_def - 13.65).abs() < 1e-6);
    }

    #[test]
    fn verify_use_typo_metrics_and_avg_char_width() {
        let mut fm = test_fonts();
        if !Path::new("/mnt/c/Windows/Fonts/CascadiaCode.ttf").exists() {
            return;
        }
        let cascadia = fm.resolve("Cascadia Code", false, false, false);
        assert!(cascadia.use_typo_metrics);
        let vm = cascadia.vertical_metrics(12.0);
        assert!((vm.single_line_h_pt - 13.9453).abs() < 0.05);

        let consolas = fm.resolve("Consolas", false, false, false);
        let half_avg = 0.5 * consolas.avg_char_width_pt(12.0);
        assert!((half_avg - 3.30).abs() < 0.05);
    }

    #[test]
    fn verify_fixture_pagination_widow_orphan_and_svg_output() {
        let fixture = Path::new("../../fixtures/phase6_pagination/p6_04_widow_orphan_on.docx");
        if !fixture.exists() {
            return;
        }
        let bytes = std::fs::read(fixture).expect("read fixture");
        let doc = parse_docx_bytes(&bytes).expect("parse docx");
        let mut fm = test_fonts();
        let layout = paginate_document(&doc, &mut fm);
        assert_eq!(
            layout.page_count, 3,
            "widowControl=1 should produce 3 pages per ECMA-376 widowControl"
        );
        assert_eq!(layout.pages[0].line_count, 9);
        assert_eq!(layout.pages[1].line_count, 9);
        assert_eq!(layout.pages[2].line_count, 2);
        let svg = render_page_svg(&layout.pages[0]);
        assert!(svg.contains("<svg") && svg.contains("Fill"));
    }

    #[test]
    fn verify_drawingml_linear_rgb_tint_and_shade() {
        // Base #4472C4 verified against ECMA-376 Linear-RGB color math with 0/255 max channel error
        let base = Rgba::rgb(0x44, 0x72, 0xC4);
        let t50 = base.apply_drawingml_tint(0.5);
        let s50 = base.apply_drawingml_shade(0.5);
        // IEC 61966-2-1 linear RGB mix is significantly brighter than naive sRGB (162,185,226)
        assert!(t50.r > 180 && t50.g > 190 && t50.b > 225);
        assert!(s50.r > 40 && s50.g > 70 && s50.b > 130);
    }

    #[test]
    fn verify_pptx_fixture_end_to_end_svg_and_png() {
        let fixture = Path::new(
            "../../fixtures/pptx/pptx_p5_p6_p7_shapes_effects_images/p6_02_color_transforms.pptx",
        );
        if !fixture.exists() {
            return;
        }
        let bytes = std::fs::read(fixture).expect("read pptx");
        let pres = parse_pptx_bytes(&bytes).expect("parse pptx");
        let mut fm = test_fonts();
        let res = layout_presentation(&pres, &mut fm);
        assert_eq!(res.slides_meta.len(), 1);
        assert!((res.slides_meta[0].width_pt - 960.0).abs() < 1e-3);
        let svg = render_scene_svg(&res.scene.pages[0]);
        assert!(svg.contains("<svg"));
        let png = render_scene_png(&res.scene.pages[0], &res.scene.media, 96.0, &mut fm)
            .expect("render pptx png");
        assert!(png.starts_with(b"\x89PNG"));
    }

    #[test]
    fn verify_xlsx_colwidth_law_and_fixture_end_to_end() {
        let mut fm = test_fonts();
        // Verify calibrated 144-DPI ET column width law (Calibri 11pt mdw=11px, xml_width=10 -> 55.0 pt)
        let cfg = ColumnWidthConfig::default();
        let w10 = xml_col_width_to_pt(10.0, 11.0, &cfg);
        assert!((w10 - 55.0).abs() <= 0.5, "got {w10}");

        // Verify 1900 Lotus leap-year bug serial 60 = 1900-02-29
        let (y, m, d, _) = excel_serial_to_ymd(60.0, false);
        assert_eq!((y, m, d), (1900, 2, 29));

        // End-to-end XLSX formula precedence + print pagination + viewport + SVG/PNG
        let fixture = Path::new(
            "../../fixtures/xlsx/xlsx_p10_p11_p12_p13_p14_formula_view_print_scale/p10_01_cache_and_precedence.xlsx",
        );
        if !fixture.exists() {
            return;
        }
        let bytes = std::fs::read(fixture).expect("read xlsx");
        let mut wb = parse_xlsx_bytes(&bytes).expect("parse xlsx");
        evaluate_workbook(&mut wb, true);
        let res = layout_workbook_print(&wb, &mut fm);
        assert!(!res.sheets_meta.is_empty());
        assert!(!res.scene.pages.is_empty());
        let vp = layout_viewport(&wb, 0, 0.0, 0.0, 960.0, 540.0, &mut fm);
        assert!(!vp.cmds.is_empty());
        let svg = render_scene_svg(&res.scene.pages[0]);
        assert!(svg.contains("<svg"));
        let png = render_scene_png(&res.scene.pages[0], &res.scene.media, 150.0, &mut fm)
            .expect("render xlsx png");
        assert!(png.starts_with(b"\x89PNG"));
    }
}

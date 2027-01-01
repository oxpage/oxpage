//! Independent Pure-Rust PPTX parser, inheritance resolver, DrawingML geometry & slide layout engine.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]

pub mod geometry;
pub mod layout;
pub mod model;
pub mod parser;
pub mod preset_shapes;
pub(crate) mod smartart_layout;
pub mod text;
pub mod theme;

pub use geometry::{
    EMU_PER_PT, build_arrow_head, build_geometry_ops, emu_to_pt, group_child_transform,
    rot_60k_to_deg, shape_local_to_slide, shape_text_to_slide, transform_ops,
    transformed_rect_bbox,
};
pub use layout::{layout_presentation, layout_presentation_with_options};
pub use model::*;
pub use parser::parse_pptx_bytes;
pub use preset_shapes::{ALL_187_PRESET_SHAPES, GuideEnv, build_preset_shape_ops};
pub use text::{LayoutTextResult, compute_norm_autofit_scale, layout_text_body};
pub use theme::{
    InheritedShapeContext, resolve_color, resolve_fill, resolve_line, resolve_shape_fill,
    resolve_shape_inheritance, resolve_theme_font,
};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use oxpage_font::FontManager;
    use oxpage_model::{Affine2D, PathOp, Rgba, compute_path_bbox};
    use std::collections::HashMap;
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            for (name, data) in entries {
                zw.start_file(*name, opts).expect("start_file");
                zw.write_all(data).expect("write_all");
            }
            zw.finish().expect("finish");
        }
        buf.into_inner()
    }

    #[test]
    fn test_emu_and_flip_rot_and_nested_group_affine() {
        assert!((emu_to_pt(12_192_000) - 960.0).abs() < 1e-6);
        assert!((emu_to_pt(6_858_000) - 540.0).abs() < 1e-6);
        assert!((emu_to_pt(914_400 + 635) - 72.05).abs() < 1e-6);

        // Verify flipH before rotation around center on asymmetric right triangle:
        // rtTriangle corners: (0,0), (120,80), (0,80). Center: (60,40).
        // With flipH=true, rot=90deg:
        // (0,0) -> rel (-60,-40) -> flipH (+60,-40) -> rot90 (+40,+60) -> (100,100).
        let xfrm = Transform2D {
            off_x: 0,
            off_y: 0,
            ext_cx: 120 * 12700,
            ext_cy: 80 * 12700,
            rot_60k: 90 * 60000,
            flip_h: true,
            flip_v: false,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        };
        let (tf, w, h) = shape_local_to_slide(Affine2D::identity(), &xfrm);
        assert!((w - 120.0).abs() < 1e-6);
        assert!((h - 80.0).abs() < 1e-6);
        let (tx, ty) = tf.transform_point(0.0, 0.0);
        assert!((tx - 100.0).abs() < 1e-4, "expected 100.0, got {tx}");
        assert!((ty - 100.0).abs() < 1e-4, "expected 100.0, got {ty}");

        // Nested group transform: outer off=(100,100) ext=(300,160) chOff=(0,0) chExt=(200,200) -> sx=1.5, sy=0.8, rot=0
        let outer = Transform2D {
            off_x: 100 * 12700,
            off_y: 100 * 12700,
            ext_cx: 300 * 12700,
            ext_cy: 160 * 12700,
            ch_off_x: Some(0),
            ch_off_y: Some(0),
            ch_ext_cx: Some(200 * 12700),
            ch_ext_cy: Some(200 * 12700),
            rot_60k: 0,
            ..Transform2D::default()
        };
        let child_tf = group_child_transform(Affine2D::identity(), &outer);
        // Child at (10, 20) size (80, 60) -> mapped to (100 + 10*1.5, 100 + 20*0.8) = (115, 116), size (120, 48)
        let (p0x, p0y) = child_tf.transform_point(10.0, 20.0);
        let (p1x, p1y) = child_tf.transform_point(90.0, 80.0);
        assert!((p0x - 115.0).abs() < 1e-4);
        assert!((p0y - 116.0).abs() < 1e-4);
        assert!((p1x - 235.0).abs() < 1e-4);
        assert!((p1y - 164.0).abs() < 1e-4);

        // Nested inner group rotated 90 deg inside outer group
        let inner = Transform2D {
            off_x: 100 * 12700,
            off_y: 80 * 12700,
            ext_cx: 90 * 12700,
            ext_cy: 90 * 12700,
            ch_off_x: Some(50 * 12700),
            ch_off_y: Some(50 * 12700),
            ch_ext_cx: Some(100 * 12700),
            ch_ext_cy: Some(100 * 12700),
            rot_60k: 90 * 60000,
            ..Transform2D::default()
        };
        let nested_tf = group_child_transform(child_tf, &inner);
        // Center of inner child space (100, 100) maps to center of inner group (145, 125) -> outer (100+145*1.5, 100+125*0.8) = (317.5, 200)
        let (cx, cy) = nested_tf.transform_point(100.0, 100.0);
        assert!((cx - 317.5).abs() < 1e-4);
        assert!((cy - 200.0).abs() < 1e-4);
    }

    #[test]
    fn test_theme_color_transforms_and_font_aliases() {
        let theme = ThemeData::default();
        let mut clr_map = HashMap::new();
        clr_map.insert("tx1".to_string(), "dk1".to_string());
        clr_map.insert("bg1".to_string(), "lt1".to_string());

        // Scheme color via clrMap
        let tx1 = resolve_color(&ColorSpec::scheme("tx1"), &theme, &clr_map);
        assert_eq!(tx1, Rgba::rgb(0x00, 0x00, 0x00));
        let bg1 = resolve_color(&ColorSpec::scheme("bg1"), &theme, &clr_map);
        assert_eq!(bg1, Rgba::rgb(0xFF, 0xFF, 0xFF));

        // Base #4472C4 with lumMod 60% + lumOff 40% (lighter pastel blue)
        let base = Rgba::rgb(0x44, 0x72, 0xC4);
        let spec_lum = ColorSpec {
            source: ColorSource::Srgb(base),
            transforms: vec![ColorTransform::LumMod(0.60), ColorTransform::LumOff(0.40)],
        };
        let res_lum = resolve_color(&spec_lum, &theme, &clr_map);
        assert!(res_lum.r > base.r && res_lum.g > base.g && res_lum.b > base.b);

        // Tint 50% (IEC 61966-2-1 Linear-RGB mix toward white, matching PresentationML)
        let spec_tint = ColorSpec {
            source: ColorSource::Srgb(base),
            transforms: vec![ColorTransform::Tint(0.50)],
        };
        let res_tint = resolve_color(&spec_tint, &theme, &clr_map);
        assert_eq!(res_tint, base.apply_drawingml_tint(0.50));
        assert!(res_tint.r > base.r && res_tint.g > base.g && res_tint.b > base.b);

        // Shade 50% (Linear-RGB mix toward black) + Alpha 50%
        let spec_shade = ColorSpec {
            source: ColorSource::Srgb(base),
            transforms: vec![ColorTransform::Shade(0.50), ColorTransform::Alpha(0.50)],
        };
        let res_shade = resolve_color(&spec_shade, &theme, &clr_map);
        assert_eq!(res_shade, base.apply_drawingml_shade(0.50).with_alpha(128));
        assert!(res_shade.r < base.r && res_shade.g < base.g && res_shade.b < base.b);

        // Font aliases
        assert_eq!(resolve_theme_font("+mj-lt", &theme), "Calibri Light");
        assert_eq!(resolve_theme_font("+mn-lt", &theme), "Calibri");
        assert_eq!(resolve_theme_font("+mj-ea", &theme), "DengXian");
        assert_eq!(resolve_theme_font("+mn-ea", &theme), "DengXian");
        assert_eq!(resolve_theme_font("SimSun", &theme), "SimSun");
    }

    #[test]
    fn test_preset_and_custom_geometries() {
        let presets = [
            "rect",
            "roundRect",
            "ellipse",
            "triangle",
            "rtTriangle",
            "diamond",
            "pentagon",
            "hexagon",
            "rightArrow",
            "leftArrow",
            "upArrow",
            "downArrow",
            "chevron",
            "star5",
            "donut",
            "arc",
            "flowChartDecision",
            "flowChartTerminator",
            "flowChartProcess",
            "straightConnector1",
            "bentConnector3",
            "curvedConnector3",
            "unknownFallbackShape",
        ];
        for name in presets {
            let geom = GeometrySpec::Preset {
                name: name.to_string(),
                guides: Vec::new(),
            };
            let ops = build_geometry_ops(&geom, 160.0, 100.0);
            assert!(!ops.is_empty(), "preset {name} produced empty path");
            let bb = compute_path_bbox(&ops);
            assert!(bb[2] >= bb[0] && bb[3] >= bb[1], "invalid bbox for {name}");
        }

        // Verify roundRect honors custom adj=35000 (radius = 35pt on 160x100 box)
        let rr = build_geometry_ops(
            &GeometrySpec::Preset {
                name: "roundRect".to_string(),
                guides: vec![("adj".to_string(), 35000)],
            },
            160.0,
            100.0,
        );
        match rr[0] {
            PathOp::MoveTo(x, y) => {
                assert!((x - 35.0).abs() < 1e-4, "expected MoveTo x=35, got {x}");
                assert!(y.abs() < 1e-4);
            }
            _ => panic!("expected MoveTo"),
        }

        // Custom Bezier + Arc geometry scaled from 30000x20000 to 300x200 pt
        let cust = GeometrySpec::Custom {
            paths: vec![CustomPath {
                w: Some(30000),
                h: Some(20000),
                fill_none: false,
                stroke: true,
                cmds: vec![
                    CustomPathCmd::MoveTo(0.0, 10000.0),
                    CustomPathCmd::CubicBezTo(
                        (10000.0, 0.0),
                        (20000.0, 20000.0),
                        (30000.0, 10000.0),
                    ),
                    CustomPathCmd::ArcTo {
                        w_r: 5000.0,
                        h_r: 5000.0,
                        st_ang_deg: 0.0,
                        sw_ang_deg: 90.0,
                    },
                    CustomPathCmd::Close,
                ],
            }],
        };
        let cops = build_geometry_ops(&cust, 300.0, 200.0);
        assert!(cops.len() >= 4);
        match cops[0] {
            PathOp::MoveTo(x, y) => {
                assert!(x.abs() < 1e-4);
                assert!((y - 100.0).abs() < 1e-4);
            }
            _ => panic!("expected MoveTo"),
        }
    }

    #[test]
    fn test_norm_autofit_and_sp_autofit() {
        let mut fonts = FontManager::new();
        let theme = ThemeData::default();
        let clr_map = HashMap::new();
        let ctx = InheritedShapeContext::default();

        let long_text = "自动缩小文本算法测试段落，用于验证文本框高度缩小时自动计算字号缩放比例与行距压缩。AutoFit dynamic shrink test 2026.";
        let tb = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps::default(),
                runs: vec![TextRun {
                    text: long_text.to_string(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(1800),
                        latin_font: Some("Arial".to_string()),
                        ea_font: Some("SimSun".to_string()),
                        ..RunProps::default()
                    },
                    is_break: false,
                    ..TextRun::default()
                }],
                end_rpr: RunProps::default(),
            }],
        };

        // 1. Static read-only open with omitted fontScale renders at 100% (calibrated vs PresentationML)
        let bp_omitted = BodyProps {
            autofit: Some(AutoFitMode::NormAutofit {
                font_scale: None,
                ln_spc_reduction: None,
            }),
            ..BodyProps::default()
        };
        let res_omitted = layout_text_body(
            "1",
            &tb,
            &bp_omitted,
            &ctx,
            176.0,
            65.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!((res_omitted.used_font_scale - 1.0).abs() < 1e-6);
        assert!(res_omitted.lines.len() >= 2);

        // 1b. Edit-time iterative compute_norm_autofit_scale shrinks font_scale < 0.95 to fit 65pt box
        let (dyn_fs, _dyn_lsr) = compute_norm_autofit_scale(
            &tb,
            &bp_omitted,
            &ctx,
            176.0,
            65.0,
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            (0.40..0.95).contains(&dyn_fs),
            "expected dynamic font_scale in [0.40, 0.95), got {dyn_fs}"
        );

        // 2. Explicit normAutofit fontScale=62.5% (18 * 0.625 = 11.25pt, quantized to 0.05pt) + lnSpcReduction=20%
        let bp_exp = BodyProps {
            autofit: Some(AutoFitMode::NormAutofit {
                font_scale: Some(0.625),
                ln_spc_reduction: Some(0.20),
            }),
            ..BodyProps::default()
        };
        let res_exp = layout_text_body(
            "2",
            &tb,
            &bp_exp,
            &ctx,
            210.0,
            200.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!((res_exp.used_font_scale - 0.625).abs() < 1e-6);
        assert!((res_exp.used_ln_spc_reduction - 0.20).abs() < 1e-6);
        assert!((res_exp.lines[0].max_font_size_pt - 11.0).abs() < 1e-4);

        // 3. spAutoFit grows a 30pt box to fit all wrapped lines
        let bp_sp = BodyProps {
            autofit: Some(AutoFitMode::SpAutoFit),
            ..BodyProps::default()
        };
        let res_sp = layout_text_body(
            "3",
            &tb,
            &bp_sp,
            &ctx,
            176.0,
            30.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            res_sp.adjusted_box_height_pt > 60.0,
            "expected spAutoFit box height > 60pt, got {}",
            res_sp.adjusted_box_height_pt
        );
    }

    #[test]
    fn test_full_pptx_parse_table_chart_smartart_animation_and_hidden() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
  <p:defaultTextStyle>
    <a:lvl1pPr><a:defRPr sz="1800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr>
  </p:defaultTextStyle>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
</Relationships>"#;

        let theme_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="TestTheme">
  <a:themeElements>
    <a:clrScheme name="TestColors">
      <a:dk1><a:srgbClr val="111111"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
    </a:clrScheme>
    <a:fontScheme name="TestFonts">
      <a:majorFont><a:latin typeface="Calibri Light"/><a:ea typeface="SimHei"/></a:majorFont>
      <a:minorFont><a:latin typeface="Calibri"/><a:ea typeface="SimSun"/></a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>"#;

        let master_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
             xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:txStyles>
    <p:titleStyle><a:lvl1pPr algn="ctr"><a:defRPr sz="3600" b="1"/></a:lvl1pPr></p:titleStyle>
    <p:bodyStyle><a:lvl1pPr><a:defRPr sz="2000"/></a:lvl1pPr></p:bodyStyle>
  </p:txStyles>
</p:sldMaster>"#;

        let master_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"#;

        let layout_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
             xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld name="TitleAndContent">
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="TitlePH"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="635000" y="254000"/><a:ext cx="10922000" cy="1016000"/></a:xfrm></p:spPr>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:sldLayout>"#;

        let layout_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"#;

        let chart_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:chart>
    <c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Q1 Sales</a:t></a:r></a:p></c:rich></c:tx></c:title>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="clustered"/>
        <c:ser>
          <c:tx><c:v>Series A</c:v></c:tx>
          <c:cat><c:strLit><c:pt idx="0"><c:v>Jan</c:v></c:pt><c:pt idx="1"><c:v>Feb</c:v></c:pt></c:strLit></c:cat>
          <c:val><c:numLit><c:pt idx="0"><c:v>40</c:v></c:pt><c:pt idx="1"><c:v>65</c:v></c:pt></c:numLit></c:val>
        </c:ser>
      </c:barChart>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#;

        let dgm_data_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
               xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
               xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram">
  <dgm:ptLst/>
  <dgm:extLst><a:ext uri="http://schemas.microsoft.com/office/drawing/2008/diagram"><dsp:dataModelExt relId="rIdDrw1"/></a:ext></dgm:extLst>
</dgm:dataModel>"#;

        let dgm_drawing_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<dsp:drawing xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram"
             xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <dsp:spTree>
    <dsp:sp>
      <dsp:nvSpPr><dsp:cNvPr id="101" name="SmartNode1"/><dsp:cNvSpPr/></dsp:nvSpPr>
      <dsp:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/></a:xfrm><a:prstGeom prst="roundRect"/><a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></dsp:spPr>
      <dsp:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr sz="1600"/><a:t>Step 1</a:t></a:r></a:p></dsp:txBody>
    </dsp:sp>
  </dsp:spTree>
</dsp:drawing>"#;

        let slide1_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
       xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="SlideTitle"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
        <p:spPr/>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Inherited Title</a:t></a:r></a:p></p:txBody>
      </p:sp>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="3" name="Table1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="635000" y="1524000"/><a:ext cx="5080000" cy="1270000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
          <a:tbl>
            <a:tblPr firstRow="1" bandRow="1"/>
            <a:tblGrid><a:gridCol w="2540000"/><a:gridCol w="2540000"/></a:tblGrid>
            <a:tr h="508000">
              <a:tc gridSpan="2"><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Merged Header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc hMerge="1"><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc>
            </a:tr>
            <a:tr h="508000">
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>A1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>B1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
            </a:tr>
          </a:tbl>
        </a:graphicData></a:graphic>
      </p:graphicFrame>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="4" name="Chart1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="6350000" y="1524000"/><a:ext cx="5080000" cy="3810000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart r:id="rIdChart1"/>
        </a:graphicData></a:graphic>
      </p:graphicFrame>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="5" name="SmartArt1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="635000" y="3810000"/><a:ext cx="3810000" cy="1270000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram">
          <dgm:relIds r:dm="rIdDm1"/>
        </a:graphicData></a:graphic>
      </p:graphicFrame>
    </p:spTree>
  </p:cSld>
  <p:transition spd="med"><p:fade/></p:transition>
  <p:timing>
    <p:tnLst>
      <p:par><p:cTn id="1" nodeType="tmRoot"><p:childTnLst>
        <p:par><p:cTn id="4" presetID="10" presetClass="entr" presetSubtype="0" nodeType="clickEffect">
          <p:stCondLst><p:cond delay="0"/></p:stCondLst>
          <p:childTnLst>
            <p:animEffect transition="in" filter="fade">
              <p:cBhvr><p:cTn id="5" dur="500"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr>
            </p:animEffect>
          </p:childTnLst>
        </p:cTn></p:par>
      </p:childTnLst></p:cTn></p:par>
    </p:tnLst>
  </p:timing>
</p:sld>"#;

        let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdLayout" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rIdChart1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
  <Relationship Id="rIdDm1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data1.xml"/>
  <Relationship Id="rIdDrw1" Type="http://schemas.microsoft.com/office/2007/relationships/diagramDrawing" Target="../diagrams/drawing1.xml"/>
</Relationships>"#;

        let slide2_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" show="0">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
</p:sld>"#;

        let zip_bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/theme/theme1.xml", theme_xml),
            ("ppt/slideMasters/slideMaster1.xml", master_xml),
            ("ppt/slideMasters/_rels/slideMaster1.xml.rels", master_rels),
            ("ppt/slideLayouts/slideLayout1.xml", layout_xml),
            ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", layout_rels),
            ("ppt/slides/slide1.xml", slide1_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
            ("ppt/slides/slide2.xml", slide2_xml),
            ("ppt/charts/chart1.xml", chart_xml),
            ("ppt/diagrams/data1.xml", dgm_data_xml),
            ("ppt/diagrams/drawing1.xml", dgm_drawing_xml),
        ]);

        let doc = parse_pptx_bytes(&zip_bytes).expect("parse_pptx_bytes");
        assert_eq!(doc.slides.len(), 2);
        assert!(!doc.slides[0].hidden);
        assert!(doc.slides[1].hidden);

        // Verify animation & transition parsing
        let anim = &doc.slides[0].animation;
        assert_eq!(anim.transition_kind.as_deref(), Some("fade"));
        assert_eq!(anim.transition_speed.as_deref(), Some("med"));
        assert_eq!(anim.effects.len(), 1);
        assert_eq!(anim.effects[0].preset_class.as_deref(), Some("entr"));
        assert_eq!(anim.effects[0].preset_id, Some(10));
        assert_eq!(anim.effects[0].filter.as_deref(), Some("fade"));
        assert_eq!(anim.effects[0].dur_ms, Some(500));
        assert_eq!(anim.effects[0].target_spid.as_deref(), Some("2"));

        // Run full layout & scene compiler
        let mut fonts = FontManager::new();
        let res = layout_presentation(&doc, &mut fonts);
        // Only 1 visible slide in scene.pages, but 2 slides in slides_meta
        assert_eq!(res.scene.page_count, 1);
        assert_eq!(res.slides_meta.len(), 2);
        assert_eq!(res.slides_meta[0].scene_page_index, Some(0));
        assert_eq!(res.slides_meta[1].scene_page_index, None);
        assert!(res.slides_meta[1].hidden);

        let s0 = &res.slides_meta[0];
        assert!((s0.width_pt - 960.0).abs() < 1e-4);
        assert!((s0.height_pt - 540.0).abs() < 1e-4);

        // Inherited title placeholder got its 36pt font size from master titleStyle and xfrm from layout!
        let title_line = s0
            .lines
            .iter()
            .find(|l| l.text.contains("Inherited Title"))
            .expect("title line");
        assert!((title_line.max_font_size_pt - 36.0).abs() < 1e-4);

        // Table & Chart & SmartArt fallback all laid out
        assert_eq!(s0.tables.len(), 1);
        assert_eq!(s0.tables[0].row_count, 2);
        assert_eq!(s0.tables[0].col_count, 2);
        assert_eq!(s0.charts.len(), 1);
        assert_eq!(s0.charts[0].title.as_deref(), Some("Q1 Sales"));
        assert!(
            s0.lines.iter().any(|l| l.text.contains("Step 1")),
            "SmartArt fallback drawing text should be laid out"
        );
    }

    #[test]
    fn test_bullets_autonum_columns_vertical_and_image_mask() {
        let mut fonts = FontManager::new();
        let theme = ThemeData::default();
        let clr_map = HashMap::new();
        let ctx = InheritedShapeContext::default();

        let tb = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![
                TextParagraph {
                    ppr: ParaProps {
                        mar_l_emu: Some(342_900),
                        indent_emu: Some(-228_600),
                        bullet: Some(BulletSpec::Char("•".to_string())),
                        ..ParaProps::default()
                    },
                    runs: vec![TextRun {
                        text: "Bullet item".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            ..RunProps::default()
                        },
                        is_break: false,
                        ..TextRun::default()
                    }],
                    end_rpr: RunProps::default(),
                },
                TextParagraph {
                    ppr: ParaProps {
                        lvl: Some(1),
                        mar_l_emu: Some(685_800),
                        indent_emu: Some(-228_600),
                        bullet: Some(BulletSpec::AutoNum {
                            scheme: "arabicPeriod".to_string(),
                            start_at: 1,
                        }),
                        ..ParaProps::default()
                    },
                    runs: vec![TextRun {
                        text: "Numbered 1".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            ..RunProps::default()
                        },
                        is_break: false,
                        ..TextRun::default()
                    }],
                    end_rpr: RunProps::default(),
                },
                TextParagraph {
                    ppr: ParaProps {
                        lvl: Some(1),
                        mar_l_emu: Some(685_800),
                        indent_emu: Some(-228_600),
                        bullet: Some(BulletSpec::AutoNum {
                            scheme: "arabicPeriod".to_string(),
                            start_at: 1,
                        }),
                        ..ParaProps::default()
                    },
                    runs: vec![TextRun {
                        text: "Numbered 2".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            ..RunProps::default()
                        },
                        is_break: false,
                        ..TextRun::default()
                    }],
                    end_rpr: RunProps::default(),
                },
            ],
        };
        let res = layout_text_body(
            "b1",
            &tb,
            &BodyProps::default(),
            &ctx,
            400.0,
            200.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert_eq!(res.lines.len(), 3);
        assert!(res.lines[0].text.starts_with('•'));
        assert!(res.lines[1].text.starts_with("1."));
        assert!(res.lines[2].text.starts_with("2."));

        // Vertical text (eaVert = 90 deg)
        let bp_vert = BodyProps {
            vert: Some(TextVert::EaVert),
            ..BodyProps::default()
        };
        let res_v = layout_text_body(
            "v1",
            &tb,
            &bp_vert,
            &ctx,
            140.0,
            240.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(!res_v.lines.is_empty());
        assert!((res_v.lines[0].rot_deg - 90.0).abs() < 1e-3);

        // Multi-column layout (2 columns)
        let bp_col = BodyProps {
            num_col: Some(2),
            spc_col_emu: Some(182_880),
            ..BodyProps::default()
        };
        let res_col = layout_text_body(
            "c1",
            &tb,
            &bp_col,
            &ctx,
            320.0,
            45.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        let min_x = res_col
            .lines
            .iter()
            .map(|l| l.x_start_pt)
            .fold(f64::INFINITY, f64::min);
        let max_x = res_col
            .lines
            .iter()
            .map(|l| l.x_start_pt)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            max_x > min_x + 100.0,
            "expected lines spilled into column 2: min_x={min_x}, max_x={max_x}"
        );
    }

    #[test]
    fn test_parse_all_repo_pptx_fixtures_if_present() {
        fn collect_pptx(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for ent in entries.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        collect_pptx(&p, out);
                    } else if p.extension().and_then(|e| e.to_str()) == Some("pptx") {
                        out.push(p);
                    }
                }
            }
        }

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pptx");
        if !dir.exists() {
            return;
        }
        let mut files = Vec::new();
        collect_pptx(&dir, &mut files);
        files.sort();
        if files.is_empty() {
            return;
        }

        let mut fonts = FontManager::new();
        for p in &files {
            let bytes = std::fs::read(p).expect("read fixture");
            let doc = parse_pptx_bytes(&bytes)
                .unwrap_or_else(|e| panic!("failed to parse {}: {e}", p.display()));
            let out = layout_presentation(&doc, &mut fonts);
            assert!(
                !out.slides_meta.is_empty(),
                "fixture {} had 0 slides",
                p.display()
            );
            assert!(
                out.scene.page_count >= 1,
                "fixture {} had 0 visible pages",
                p.display()
            );

            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if fname == "p2_03_zorder_and_hidden.pptx" {
                assert_eq!(out.slides_meta.len(), 3);
                assert!(out.slides_meta[1].hidden);
                assert_eq!(out.scene.page_count, 2);
            } else if fname == "p7_01_images_crop_alpha_mask.pptx" {
                assert_eq!(out.slides_meta[0].images.len(), 5);
                assert!(out.slides_meta[0].images.iter().any(|i| i.has_clip_mask));
                assert!(out.slides_meta[0].images.iter().any(|i| i.grayscale));
                assert!(out.slides_meta[0].images.iter().any(|i| i.crop[0] > 0.2));
            } else if fname == "p8_01_table_merge_autoh.pptx" {
                assert_eq!(out.slides_meta[0].tables.len(), 1);
                assert_eq!(out.slides_meta[0].tables[0].row_count, 4);
                assert_eq!(out.slides_meta[0].tables[0].col_count, 3);
            } else if fname == "p9_01_charts_col_bar_line_area.pptx" {
                assert_eq!(out.slides_meta.len(), 4);
                for sm in &out.slides_meta {
                    assert_eq!(sm.charts.len(), 1);
                }
            } else if fname == "p10_01_smartart_fallback.pptx" {
                assert!(
                    out.slides_meta[0]
                        .lines
                        .iter()
                        .any(|l| l.text.contains("步骤一"))
                );
            } else if fname == "p11_01_animations_transitions.pptx" {
                assert_eq!(
                    out.slides_meta[0].animation.transition_kind.as_deref(),
                    Some("fade")
                );
                assert_eq!(out.slides_meta[0].animation.effects.len(), 1);
                assert_eq!(out.slides_meta[0].animation.effects[0].dur_ms, Some(500));
            }
        }
    }

    #[test]
    fn test_all_187_preset_shapes_non_empty_finite_bboxes() {
        assert_eq!(ALL_187_PRESET_SHAPES.len(), 187);
        let unique: std::collections::HashSet<&str> =
            ALL_187_PRESET_SHAPES.iter().copied().collect();
        assert_eq!(
            unique.len(),
            187,
            "duplicate shape names in ALL_187_PRESET_SHAPES"
        );

        for &name in ALL_187_PRESET_SHAPES {
            let geom = GeometrySpec::Preset {
                name: name.to_string(),
                guides: Vec::new(),
            };
            let ops = build_geometry_ops(&geom, 180.0, 120.0);
            assert!(!ops.is_empty(), "preset `{name}` returned empty PathOps");
            for op in &ops {
                match *op {
                    PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => {
                        assert!(
                            x.is_finite() && y.is_finite(),
                            "non-finite point in `{name}`"
                        );
                    }
                    PathOp::QuadTo(x1, y1, x, y) => {
                        assert!(
                            x1.is_finite() && y1.is_finite() && x.is_finite() && y.is_finite(),
                            "non-finite quad in `{name}`"
                        );
                    }
                    PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                        assert!(
                            x1.is_finite()
                                && y1.is_finite()
                                && x2.is_finite()
                                && y2.is_finite()
                                && x.is_finite()
                                && y.is_finite(),
                            "non-finite cubic in `{name}`"
                        );
                    }
                    PathOp::Close => {}
                }
            }
            let bb = compute_path_bbox(&ops);
            assert!(
                bb.iter().all(|v| v.is_finite()) && bb[2] >= bb[0] && bb[3] >= bb[1],
                "invalid bbox {bb:?} for `{name}`"
            );
            assert!(
                (bb[2] - bb[0]) > 0.1 || (bb[3] - bb[1]) > 0.1,
                "degenerate bbox {bb:?} for `{name}`"
            );
        }
    }

    #[test]
    fn test_guide_formula_evaluator_and_cust_geom_formulas() {
        let mut env = GuideEnv::new(200.0, 100.0);
        assert!((env.resolve("hc") - 100.0).abs() < 1e-6);
        assert!((env.resolve("vc") - 50.0).abs() < 1e-6);
        assert!((env.resolve("ss") - 100.0).abs() < 1e-6);
        assert!((env.resolve("ls") - 200.0).abs() < 1e-6);
        assert!((env.resolve("cd4") - 5_400_000.0).abs() < 1e-6);

        assert!((env.eval_formula("g1", "val 25000") - 25000.0).abs() < 1e-6);
        assert!((env.eval_formula("g2", "*/ w g1 100000") - 50.0).abs() < 1e-6);
        assert!((env.eval_formula("g3", "+- w g2 10") - 240.0).abs() < 1e-6);
        assert!((env.eval_formula("g4", "+/ w h 2") - 150.0).abs() < 1e-6);
        assert!((env.eval_formula("g5", "?: 1 42 99") - 42.0).abs() < 1e-6);
        assert!((env.eval_formula("g6", "?: 0 42 99") - 99.0).abs() < 1e-6);
        assert!((env.eval_formula("g7", "abs -15") - 15.0).abs() < 1e-6);
        assert!((env.eval_formula("g8", "pin 10 5 30") - 10.0).abs() < 1e-6);
        assert!((env.eval_formula("g9", "pin 10 50 30") - 30.0).abs() < 1e-6);
        assert!((env.eval_formula("g10", "max 12 34") - 34.0).abs() < 1e-6);
        assert!((env.eval_formula("g11", "min 12 34") - 12.0).abs() < 1e-6);
        assert!((env.eval_formula("g12", "sqrt 81") - 9.0).abs() < 1e-6);
        assert!((env.eval_formula("g13", "mod 3 4 0") - 5.0).abs() < 1e-6);
        assert!((env.eval_formula("g14", "cos 100 cd4")).abs() < 1e-4);
        assert!((env.eval_formula("g15", "sin 100 cd4") - 100.0).abs() < 1e-4);
        assert!((env.eval_formula("g16", "tan 100 cd8") - 100.0).abs() < 1e-4);
        assert!((env.eval_formula("g17", "at2 1 1") - 2_700_000.0).abs() < 1e-2);
        assert!((env.eval_formula("g18", "cat2 10 3 4") - 6.0).abs() < 1e-4);
        assert!((env.eval_formula("g19", "sat2 10 3 4") - 8.0).abs() < 1e-4);

        // Verify custGeom with avLst + gdLst + symbolic coordinates
        let cust_f = GeometrySpec::CustomFormula {
            av_lst: vec![("adj".to_string(), "val 25000".to_string())],
            gd_lst: vec![
                ("dx".to_string(), "*/ w adj 100000".to_string()),
                ("rx".to_string(), "+- r 0 dx".to_string()),
            ],
            paths: vec![CustomFormulaPath {
                w: Some(200),
                h: Some(100),
                fill_none: false,
                stroke: true,
                cmds: vec![
                    CustomFormulaCmd::MoveTo("dx".to_string(), "t".to_string()),
                    CustomFormulaCmd::LnTo("rx".to_string(), "t".to_string()),
                    CustomFormulaCmd::LnTo("r".to_string(), "b".to_string()),
                    CustomFormulaCmd::LnTo("l".to_string(), "b".to_string()),
                    CustomFormulaCmd::Close,
                ],
            }],
        };
        let ops = build_geometry_ops(&cust_f, 200.0, 100.0);
        assert_eq!(ops.len(), 5);
        match ops[0] {
            PathOp::MoveTo(x, y) => {
                assert!((x - 50.0).abs() < 1e-4);
                assert!(y.abs() < 1e-4);
            }
            _ => panic!("expected MoveTo"),
        }
    }

    #[test]
    fn test_tabs_negative_spc_picture_bullets_wordart_and_omml_in_pptx() {
        let mut fonts = FontManager::new();
        let theme = ThemeData::default();
        let clr_map = HashMap::new();
        let ctx = InheritedShapeContext::default();

        // 1. Explicit tab stops (<a:tabLst>) + <a:tab/>
        let tb_tab = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps {
                    tab_stops: vec![
                        TabStopDef {
                            pos_emu: 1_905_000, // 150 pt
                            align: TabStopAlign::Left,
                        },
                        TabStopDef {
                            pos_emu: 3_810_000, // 300 pt
                            align: TabStopAlign::Right,
                        },
                    ],
                    ..ParaProps::default()
                },
                runs: vec![
                    TextRun {
                        text: "Col1".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1400),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "\t".to_string(),
                        is_tab: true,
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "Col2".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1400),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "\t".to_string(),
                        is_tab: true,
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "99".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1400),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                ],
                end_rpr: RunProps::default(),
            }],
        };
        let res_tab = layout_text_body(
            "t1",
            &tb_tab,
            &BodyProps {
                l_ins_emu: Some(0),
                r_ins_emu: Some(0),
                ..BodyProps::default()
            },
            &ctx,
            400.0,
            100.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert_eq!(res_tab.lines.len(), 1);
        let col2_char = res_tab.lines[0]
            .chars
            .iter()
            .find(|c| c.text == "2")
            .expect("Col2");
        assert!(
            col2_char.x_pt >= 150.0,
            "Col2 should start at/after 150pt tab stop, got {}",
            col2_char.x_pt
        );
        let last_char = res_tab.lines[0].chars.last().expect("last char");
        let right_edge = last_char.x_pt + last_char.adv_pt;
        assert!(
            (right_edge - 300.0).abs() < 1.5,
            "Right-aligned tab segment should end near 300pt, got {right_edge}"
        );

        // 2. Strongly negative spc on whitespace run (`spc="-1185"`) must not overflow line width or go negative
        let tb_neg = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps::default(),
                runs: vec![
                    TextRun {
                        text: "HelloWorld".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "   ".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            spc_hundredths_pt: Some(-1185),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                    TextRun {
                        text: "AfterNegSpaceLongWordTest".to_string(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(1600),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    },
                ],
                end_rpr: RunProps::default(),
            }],
        };
        let res_neg = layout_text_body(
            "n1",
            &tb_neg,
            &BodyProps {
                l_ins_emu: Some(0),
                r_ins_emu: Some(0),
                ..BodyProps::default()
            },
            &ctx,
            140.0,
            120.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        for line in &res_neg.lines {
            assert!(
                line.x_end_pt <= 145.0,
                "negative spc overflowed line width: x_end={}",
                line.x_end_pt
            );
            for c in &line.chars {
                assert!(c.adv_pt >= 0.0, "negative char advance: {}", c.adv_pt);
            }
        }

        // 3. Picture bullet (`BulletSpec::Blip`) emits SceneCmd::DrawImage
        let tb_blip = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps {
                    mar_l_emu: Some(342_900),
                    indent_emu: Some(-228_600),
                    bullet: Some(BulletSpec::Blip {
                        media_key: "ppt/media/bullet1.png".to_string(),
                    }),
                    ..ParaProps::default()
                },
                runs: vec![TextRun {
                    text: "Icon bullet item".to_string(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(1600),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                end_rpr: RunProps::default(),
            }],
        };
        let res_blip = layout_text_body(
            "pb1",
            &tb_blip,
            &BodyProps::default(),
            &ctx,
            300.0,
            100.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            res_blip.cmds.iter().any(|c| matches!(
                c,
                oxpage_model::SceneCmd::DrawImage { media_key, .. } if media_key == "ppt/media/bullet1.png"
            )),
            "expected DrawImage for picture bullet"
        );

        // 4. WordArt text warp (`prstTxWarp="textArchUp"`) applies per-character non-identity affine transforms
        let tb_warp = TextBody {
            body_pr: BodyProps {
                prst_tx_warp: Some("textArchUp".to_string()),
                ..BodyProps::default()
            },
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps::default(),
                runs: vec![TextRun {
                    text: "WORDART".to_string(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(2800),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                end_rpr: RunProps::default(),
            }],
        };
        let res_warp = layout_text_body(
            "w1",
            &tb_warp,
            &tb_warp.body_pr,
            &ctx,
            300.0,
            120.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        let draw_texts: Vec<_> = res_warp
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::DrawText(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(draw_texts.len(), 7);
        assert!(
            draw_texts
                .iter()
                .any(|t| t.transform != Affine2D::identity()),
            "WordArt warp must produce non-identity affine transforms"
        );

        // 5. OMML math inside PPTX paragraph emits DrawText + StrokePath (fraction bar)
        let tb_math = TextBody {
            body_pr: BodyProps::default(),
            lst_style: TextStyleLevels::default(),
            paragraphs: vec![TextParagraph {
                ppr: ParaProps::default(),
                runs: vec![TextRun {
                    math: Some(oxpage_model::OmmlNode::Frac {
                        num: Box::new(oxpage_model::OmmlNode::Run("a+b".to_string())),
                        den: Box::new(oxpage_model::OmmlNode::Run("c".to_string())),
                    }),
                    rpr: RunProps {
                        size_hundredths_pt: Some(2000),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                end_rpr: RunProps::default(),
            }],
        };
        let res_math = layout_text_body(
            "m1",
            &tb_math,
            &BodyProps::default(),
            &ctx,
            300.0,
            120.0,
            Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            res_math
                .cmds
                .iter()
                .any(|c| matches!(c, oxpage_model::SceneCmd::DrawText(_))),
            "expected DrawText from OMML math"
        );
        assert!(
            res_math
                .cmds
                .iter()
                .any(|c| matches!(c, oxpage_model::SceneCmd::StrokePath { .. })),
            "expected StrokePath (fraction rule) from OMML math"
        );
    }

    #[test]
    fn test_table_styles_effects_negative_crop_and_hidden_options_e2e() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rIdTbl" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles" Target="tableStyles.xml"/>
</Relationships>"#;

        let table_styles_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{TEST-STYLE-1}">
  <a:tblStyle styleId="{TEST-STYLE-1}" styleName="CustomTestStyle">
    <a:wholeTbl>
      <a:tcTxStyle><a:srgbClr val="222222"/></a:tcTxStyle>
      <a:tcStyle><a:fill><a:solidFill><a:srgbClr val="F2F2F2"/></a:solidFill></a:fill></a:tcStyle>
    </a:wholeTbl>
    <a:band1H>
      <a:tcStyle><a:fill><a:solidFill><a:srgbClr val="DDEEFF"/></a:solidFill></a:fill></a:tcStyle>
    </a:band1H>
    <a:firstRow>
      <a:tcTxStyle b="on"><a:srgbClr val="FFFFFF"/></a:tcTxStyle>
      <a:tcStyle><a:fill><a:solidFill><a:srgbClr val="112233"/></a:solidFill></a:fill></a:tcStyle>
    </a:firstRow>
  </a:tblStyle>
</a:tblStyleLst>"#;

        let slide1_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="EffectShape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="635000" y="635000"/><a:ext cx="2540000" cy="1270000"/></a:xfrm>
          <a:prstGeom prst="roundRect"/>
          <a:solidFill><a:srgbClr val="336699"/></a:solidFill>
          <a:effectLst>
            <a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw>
            <a:innerShdw blurRad="25400" dist="12700" dir="5400000"><a:srgbClr val="000000"/></a:innerShdw>
            <a:softEdge rad="25400"/>
            <a:reflection blurRad="6350" stA="50000" endA="0" dist="12700" fadeDir="5400000"/>
          </a:effectLst>
          <a:sp3d><a:bevelT w="76200" h="38100"/></a:sp3d>
        </p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
          <a:p>
            <m:oMathPara><m:oMath><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>y</m:t></m:r></m:den></m:f></m:oMath></m:oMathPara>
          </a:p>
        </p:txBody>
      </p:sp>
      <p:pic>
        <p:nvPicPr><p:cNvPr id="3" name="NegCropPic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
        <p:blipFill>
          <a:blip r:embed="rIdImg1"/>
          <a:srcRect l="-20000" t="-10000" r="15000" b="-5000"/>
        </p:blipFill>
        <p:spPr>
          <a:xfrm><a:off x="3810000" y="635000"/><a:ext cx="2540000" cy="1905000"/></a:xfrm>
          <a:prstGeom prst="rect"/>
          <a:effectLst><a:glow rad="63500"><a:srgbClr val="FFCC00"/></a:glow></a:effectLst>
        </p:spPr>
      </p:pic>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="4" name="StyledTbl"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="635000" y="3175000"/><a:ext cx="5080000" cy="1270000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
          <a:tbl>
            <a:tblPr firstRow="1" bandRow="1"><a:tableStyleId>{test-style-1}</a:tableStyleId></a:tblPr>
            <a:tblGrid><a:gridCol w="2540000"/><a:gridCol w="2540000"/></a:tblGrid>
            <a:tr h="508000">
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Header</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Value</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
            </a:tr>
            <a:tr h="508000">
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Row1</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
              <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>100</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
            </a:tr>
          </a:tbl>
        </a:graphicData></a:graphic>
      </p:graphicFrame>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/>
</Relationships>"#;

        let slide2_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" show="0">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
</p:sld>"#;

        let zip_bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/tableStyles.xml", table_styles_xml),
            ("ppt/slides/slide1.xml", slide1_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
            ("ppt/slides/slide2.xml", slide2_xml),
            ("ppt/media/image1.png", b"PNG"),
        ]);

        let doc = parse_pptx_bytes(&zip_bytes).expect("parse_pptx_bytes");
        assert!(doc.table_styles.contains_key("{TEST-STYLE-1}"));

        let mut fonts = FontManager::new();
        // Default layout excludes hidden slide 2
        let res_default = layout_presentation(&doc, &mut fonts);
        assert_eq!(res_default.scene.page_count, 1);

        // PptxLayoutOptions { include_hidden_slides: true } includes hidden slide 2
        let res_all = layout_presentation_with_options(
            &doc,
            &mut fonts,
            PptxLayoutOptions {
                include_hidden_slides: true,
            },
        );
        assert_eq!(res_all.scene.page_count, 2);

        let page0 = &res_default.scene.pages[0];
        // Verify PushEffectLayer / PopEffectLayer balance and presence (5 on shape + 1 on picture = 6)
        let push_cnt = page0
            .cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::PushEffectLayer { .. }))
            .count();
        let pop_cnt = page0
            .cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::PopEffectLayer))
            .count();
        assert_eq!(push_cnt, 6, "expected 6 PushEffectLayer commands");
        assert_eq!(pop_cnt, 6, "expected 6 balanced PopEffectLayer commands");

        // Verify negative a:srcRect preserved without clamping
        let pic_meta = &res_default.slides_meta[0].images[0];
        assert!((pic_meta.crop[0] - (-0.20)).abs() < 1e-6);
        assert!((pic_meta.crop[1] - (-0.10)).abs() < 1e-6);
        assert!((pic_meta.crop[2] - 0.15).abs() < 1e-6);
        assert!((pic_meta.crop[3] - (-0.05)).abs() < 1e-6);

        // Verify tableStyles.xml applied #112233 fill on header cell & #DDEEFF fill on band1H cell
        let has_header_fill = page0.cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::FillPath {
                    fill: oxpage_model::FillStyle::Solid(col),
                    tag: Some(t),
                    ..
                } if t.starts_with("tbl_cell_4_0_") && *col == Rgba::rgb(0x11, 0x22, 0x33)
            )
        });
        let has_band1_fill = page0.cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::FillPath {
                    fill: oxpage_model::FillStyle::Solid(col),
                    tag: Some(t),
                    ..
                } if t.starts_with("tbl_cell_4_1_") && *col == Rgba::rgb(0xDD, 0xEE, 0xFF)
            )
        });
        assert!(
            has_header_fill,
            "expected tableStyles.xml firstRow #112233 fill"
        );
        assert!(
            has_band1_fill,
            "expected tableStyles.xml band1H #DDEEFF fill"
        );

        // Verify header text inherited bold + white (#FFFFFF) from tableStyles.xml firstRow
        let has_white_bold_header = page0.cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::DrawText(t)
                    if t.text.contains("Header") && t.bold && t.color == Rgba::WHITE
            )
        });
        assert!(
            has_white_bold_header,
            "expected Header cell to inherit white bold text from tableStyles.xml"
        );
    }

    #[test]
    fn test_general_ref_entities_in_pptx_text() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="6858000"/>
</p:presentation>"#;
        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="TextBox"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4572000" cy="914400"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>A &amp; B &lt;C&gt; &quot;D&quot; &apos;E&apos; &#x2022; &#169;</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;
        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse pptx entities");
        let SlideElement::Shape(sp) = &doc.slides[0].elements[0] else {
            panic!("expected shape");
        };
        let txt = &sp.text_body.as_ref().unwrap().paragraphs[0].runs[0].text;
        assert_eq!(txt, "A & B <C> \"D\" 'E' \u{2022} \u{00A9}");
    }

    #[test]
    fn test_shape_blip_fill_jpan_script_slidenum_subscript_and_unstyled_table() {
        use oxpage_model::SceneCmd;
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;
        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rIdTheme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
</Relationships>"#;
        let theme_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Office">
  <a:themeElements>
    <a:clrScheme name="Office">
      <a:dk1><a:srgbClr val="000000"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:accent1><a:srgbClr val="4472C4"/></a:accent1>
    </a:clrScheme>
    <a:fontScheme name="Office">
      <a:majorFont>
        <a:latin typeface="Calibri"/>
        <a:ea typeface=""/>
        <a:font script="Jpan" typeface="MS PGothic"/>
        <a:font script="Hans" typeface="SimSun"/>
      </a:majorFont>
      <a:minorFont>
        <a:latin typeface="Calibri"/>
        <a:ea typeface=""/>
        <a:font script="Jpan" typeface="MS PGothic"/>
        <a:font script="Hans" typeface="SimSun"/>
      </a:minorFont>
    </a:fontScheme>
  </a:themeElements>
</a:theme>"#;
        let slide1_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="LogoShape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr>
        <a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="635000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        <a:blipFill><a:blip r:embed="rIdLogo"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>
      </p:spPr>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;
        let slide1_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdLogo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/logo.png"/>
</Relationships>"#;
        let slide2_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="3" name="Content"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5080000" cy="1270000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/>
        <a:p>
          <a:r><a:rPr sz="2400"><a:ea typeface="+mn-ea"/></a:rPr><a:t>授受・あげる</a:t></a:r>
          <a:r><a:rPr sz="2400"/><a:t>x</a:t></a:r>
          <a:r><a:rPr sz="2400" baseline="-25000"/><a:t>1</a:t></a:r>
          <a:fld id="{1}" type="slidenum"><a:rPr sz="2400"/><a:t>&lt;#&gt;</a:t></a:fld>
        </a:p>
      </p:txBody>
    </p:sp>
    <p:graphicFrame>
      <p:nvGraphicFramePr><p:cNvPr id="4" name="PlainTbl"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
      <p:xfrm><a:off x="0" y="1905000"/><a:ext cx="2540000" cy="635000"/></p:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
        <a:tbl>
          <a:tblPr firstRow="1" firstCol="1" bandRow="1"/>
          <a:tblGrid><a:gridCol w="2540000"/></a:tblGrid>
          <a:tr h="635000">
            <a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Cell</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>
          </a:tr>
        </a:tbl>
      </a:graphicData></a:graphic>
    </p:graphicFrame>
  </p:spTree></p:cSld>
</p:sld>"#
            .as_bytes();

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/theme/theme1.xml", theme_xml),
            ("ppt/slides/slide1.xml", slide1_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide1_rels),
            ("ppt/slides/slide2.xml", slide2_xml),
            ("ppt/media/logo.png", b"PNG"),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse pptx");
        assert_eq!(
            doc.theme.minor_script_fonts.get("Jpan").map(String::as_str),
            Some("MS PGothic")
        );

        let mut fonts = FontManager::new();
        let res = layout_presentation(&doc, &mut fonts);
        assert_eq!(res.scene.page_count, 2);

        // Slide 1: shape with a:blipFill emits SceneCmd::DrawImage
        assert!(res.scene.pages[0].cmds.iter().any(|c| matches!(
            c,
            SceneCmd::DrawImage { media_key, .. } if media_key == "ppt/media/logo.png"
        )));
        assert_eq!(res.slides_meta[0].image_count, 1);

        // Slide 2: Jpan script dispatch for '・'/'あ', slidenum -> "2", subscript baseline shift,
        // and unstyled table has no blue Accent1 cell fill.
        let mut saw_jpan_dot = false;
        let mut saw_slidenum_2 = false;
        let mut x_baseline = None;
        let mut sub1_baseline = None;
        for cmd in &res.scene.pages[1].cmds {
            if let SceneCmd::DrawText(t) = cmd {
                if t.text.contains('・') && t.font == "MS PGothic" {
                    saw_jpan_dot = true;
                }
                if t.text.contains('2') {
                    saw_slidenum_2 = true;
                }
                if t.text == "x" {
                    x_baseline = Some(t.y_baseline_pt);
                }
                if t.text == "1" {
                    sub1_baseline = Some(t.y_baseline_pt);
                }
            }
            if let SceneCmd::FillPath { tag: Some(tag), .. } = cmd {
                assert!(
                    !tag.starts_with("tbl_cell_"),
                    "unstyled table without tableStyleId must not emit default Accent1 fill"
                );
            }
        }
        assert!(
            saw_jpan_dot,
            "expected Jpan script font for katakana middle dot"
        );
        assert!(saw_slidenum_2, "expected slidenum field to resolve to '2'");
        assert!(
            sub1_baseline.unwrap_or(0.0) > x_baseline.unwrap_or(0.0) + 2.0,
            "expected subscript baseline to shift downward"
        );
    }

    #[test]
    fn test_double_strikethrough_and_ln_spc_above_baseline() {
        use oxpage_model::SceneCmd;
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;
        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="Box100"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5080000" cy="1270000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/><a:lstStyle/>
        <a:p><a:pPr><a:lnSpc><a:spcPct val="100000"/></a:lnSpc></a:pPr>
          <a:r><a:rPr sz="2800" strike="dblStrike"/><a:t>AB</a:t></a:r>
        </a:p>
      </p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="3" name="Box150"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5080000" cy="1270000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/><a:lstStyle/>
        <a:p><a:pPr><a:lnSpc><a:spcPct val="150000"/></a:lnSpc></a:pPr>
          <a:r><a:rPr sz="2800"/><a:t>CD</a:t></a:r>
        </a:p>
      </p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse pptx");
        let mut fonts = FontManager::new();
        let res = layout_presentation(&doc, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;

        // dblStrike emits 2 horizontal StrokePath segments per character ("AB" -> 4 strokes)
        let strike_strokes = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::StrokePath { tag: None, .. }))
            .count();
        assert_eq!(
            strike_strokes, 4,
            "expected 4 dblStrike strokes for 2 chars"
        );

        // Box150 (150% lnSpc) baseline sits lower than Box100 (100% lnSpc) by ~0.5 * single_line_h
        let y_ab = cmds.iter().find_map(|c| match c {
            SceneCmd::DrawText(t) if t.text == "AB" => Some(t.y_baseline_pt),
            _ => None,
        });
        let y_cd = cmds.iter().find_map(|c| match c {
            SceneCmd::DrawText(t) if t.text == "CD" => Some(t.y_baseline_pt),
            _ => None,
        });
        assert!(
            y_cd.unwrap_or(0.0) > y_ab.unwrap_or(0.0) + 10.0,
            "expected 150% lnSpc extra leading above baseline: y_ab={y_ab:?}, y_cd={y_cd:?}"
        );
    }

    #[test]
    fn test_font_ref_cjk_latin_dist_align_sp_autofit_and_path_gradient() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
  <p:defaultTextStyle>
    <a:lvl1pPr>
      <a:defRPr sz="1800" kern="1200">
        <a:solidFill><a:schemeClr val="tx1"/></a:solidFill>
        <a:latin typeface="+mn-lt"/>
        <a:ea typeface="+mn-ea"/>
      </a:defRPr>
    </a:lvl1pPr>
  </p:defaultTextStyle>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="FontRefAndDist"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr>
        <a:xfrm><a:off x="0" y="0"/><a:ext cx="5080000" cy="2540000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        <a:gradFill>
          <a:gsLst>
            <a:gs pos="0"><a:srgbClr val="FFFFFF"/></a:gs>
            <a:gs pos="100000"><a:srgbClr val="112233"/></a:gs>
          </a:gsLst>
          <a:path path="rect">
            <a:fillToRect l="25000" t="25000" r="25000" b="25000"/>
          </a:path>
        </a:gradFill>
      </p:spPr>
      <p:style>
        <a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef>
      </p:style>
      <p:txBody>
        <a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>
        <a:lstStyle/>
        <a:p>
          <a:pPr algn="dist">
            <a:defRPr sz="1600"><a:latin typeface="SimSun"/></a:defRPr>
          </a:pPr>
          <a:r><a:t>分散测试</a:t></a:r>
        </a:p>
      </p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="3" name="SpAutoFitStatic"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr>
        <a:xfrm><a:off x="0" y="3000000"/><a:ext cx="2540000" cy="381000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        <a:solidFill><a:srgbClr val="E2EFDA"/></a:solidFill>
      </p:spPr>
      <p:txBody>
        <a:bodyPr anchor="ctr" wrap="square"><a:spAutoFit/></a:bodyPr>
        <a:lstStyle/>
        <a:p><a:r><a:rPr sz="1800"/><a:t>Line 1</a:t></a:r></a:p>
        <a:p><a:r><a:rPr sz="1800"/><a:t>Line 2</a:t></a:r></a:p>
        <a:p><a:r><a:rPr sz="1800"/><a:t>Line 3</a:t></a:r></a:p>
        <a:p><a:r><a:rPr sz="1800"/><a:t>Line 4</a:t></a:r></a:p>
      </p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#
            .as_bytes();

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse pptx");
        let mut fonts = FontManager::new();
        let res = layout_presentation(&doc, &mut fonts);
        let slide_meta = &res.slides_meta[0];

        // 1. P0-1: p:style fontRef color (lt1 = white) overrides defaultTextStyle tx1 on non-placeholder shape
        let dist_line = &slide_meta.lines[0];
        assert_eq!(dist_line.chars[0].color_rgb, [255, 255, 255]);

        // 2. P0-2: CJK family in <a:latin typeface="SimSun"/> propagates to ea_font over "+mn-ea"
        assert_eq!(dist_line.chars[0].font, "SimSun");

        // 3. P0-3: algn="dist" distributes 4 chars across full 400pt box width
        assert!(dist_line.x_start_pt.abs() < 0.5);
        assert!(
            (dist_line.x_end_pt - 400.0).abs() < 1.0,
            "expected dist line to span 400pt, got x_end={}",
            dist_line.x_end_pt
        );
        assert!(
            dist_line.chars[1].x_pt > dist_line.chars[0].x_pt + 100.0,
            "expected even character gap in dist alignment"
        );

        // 4. P0-4: spAutoFit preserves static-open shape box height (381000 EMU = 30.0pt)
        let sp_fit_shape = slide_meta
            .shapes
            .iter()
            .find(|s| s.name == "SpAutoFitStatic")
            .expect("SpAutoFitStatic shape");
        assert!(
            (sp_fit_shape.height_pt - 30.0).abs() < 0.1,
            "expected static-open spAutoFit shape height 30pt, got {}",
            sp_fit_shape.height_pt
        );

        // 5. PathGradient wired end-to-end into FillStyle::PathGradient
        let has_path_grad = res.scene.pages[0].cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::FillPath {
                    fill: oxpage_model::FillStyle::PathGradient {
                        path: oxpage_model::GradientPathKind::Rect,
                        fill_to_rect,
                        ..
                    },
                    ..
                } if (fill_to_rect[0] - 0.25).abs() < 1e-6 && (fill_to_rect[3] - 0.25).abs() < 1e-6
            )
        });
        assert!(has_path_grad, "expected FillStyle::PathGradient(Rect)");
    }

    #[test]
    fn test_color_pipeline_autofit_table_corners_and_border_twip_quantization() {
        use crate::layout::table_border_ext_pt;
        use crate::model::{ColorSpec, ColorTransform};
        use crate::theme::resolve_color;

        let theme = ThemeData::default();
        let clr_map = HashMap::new();

        // 1. Linear-RGB inv + gray exact ITU-R BT.709 luminance weights (0.2126 / 0.7152 / 0.0722)
        let mut pure_green = ColorSpec::srgb(Rgba::rgb(0, 255, 0));
        pure_green.transforms.push(ColorTransform::Gray);
        let gray_g = resolve_color(&pure_green, &theme, &clr_map);
        // Linear(0,1,0) -> Y=0.7152 -> sRGB encode ~= 220
        assert!(
            gray_g.r == gray_g.g && gray_g.g == gray_g.b && (218..=222).contains(&gray_g.r),
            "expected Linear-RGB BT.709 green gray ~220, got {gray_g:?}"
        );

        let mut inv_spec = ColorSpec::srgb(Rgba::rgb(255, 0, 0));
        inv_spec.transforms.push(ColorTransform::Inv);
        let inv_c = resolve_color(&inv_spec, &theme, &clr_map);
        assert_eq!((inv_c.r, inv_c.g, inv_c.b), (0, 255, 255));

        // 2. Non-inset border half-width Twip quantization: floor(floor(w*0.5)/635 + 0.5) * 0.05pt
        // 12700 EMU (1.0pt): half=6350 -> 6350/635 = 10 twips -> 0.50pt half -> 1.00pt full
        assert!((table_border_ext_pt(12700, false) - 0.50).abs() < 1e-6);
        // 28575 EMU (2.25pt): half=14287 -> floor(14287/635 + 0.5)=22 -> 1.10pt half
        assert!((table_border_ext_pt(28575, false) - 1.10).abs() < 1e-6);
        // Inset border returns 0 outward expansion
        assert!(table_border_ext_pt(28575, true).abs() < 1e-6);

        // 3. normAutofit state machine reaches below 0.40 down to 0.25 on extreme overflow
        let long_tb = TextBody {
            body_pr: BodyProps {
                autofit: Some(AutoFitMode::NormAutofit {
                    font_scale: None,
                    ln_spc_reduction: None,
                }),
                ..BodyProps::default()
            },
            paragraphs: (0..25)
                .map(|i| TextParagraph {
                    runs: vec![TextRun {
                        text: format!("Extreme overflow paragraph {i} testing 0.25 floor"),
                        rpr: RunProps {
                            size_hundredths_pt: Some(2400),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    }],
                    ..TextParagraph::default()
                })
                .collect(),
            ..TextBody::default()
        };
        let mut fonts = FontManager::new_empty();
        let (fs, lsr) = compute_norm_autofit_scale(
            &long_tb,
            &long_tb.body_pr,
            &InheritedShapeContext::default(),
            120.0,
            60.0,
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            (0.25..=0.35).contains(&fs),
            "expected normAutofit to shrink below 0.40 down to >=0.25, got fs={fs} lsr={lsr}"
        );
        assert_eq!(
            lsr, 0.0,
            "below 0.85 fontScale, lnSpcReduction resets to 0%"
        );
    }

    #[test]
    fn test_ln_spc_reduction_baseline_metrics_and_japanese_kinsoku() {
        let theme = ThemeData::default();
        let clr_map = HashMap::new();
        let mut fonts = FontManager::new();

        // 1. R1: normAutofit lnSpcReduction=20% must actually compress line spacing below 100%
        let make_tb = |lsr: Option<f64>| TextBody {
            body_pr: BodyProps {
                autofit: Some(AutoFitMode::NormAutofit {
                    font_scale: Some(1.0),
                    ln_spc_reduction: lsr,
                }),
                ..BodyProps::default()
            },
            paragraphs: vec![
                TextParagraph {
                    runs: vec![TextRun {
                        text: "第一行文本".into(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(2000),
                            ea_font: Some("SimSun".into()),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    }],
                    ..TextParagraph::default()
                },
                TextParagraph {
                    runs: vec![TextRun {
                        text: "第二行文本".into(),
                        rpr: RunProps {
                            size_hundredths_pt: Some(2000),
                            ea_font: Some("SimSun".into()),
                            ..RunProps::default()
                        },
                        ..TextRun::default()
                    }],
                    ..TextParagraph::default()
                },
            ],
            ..TextBody::default()
        };
        let tb_full = make_tb(None);
        let tb_comp = make_tb(Some(0.20));
        let r_full = text::layout_text_body(
            "s1",
            &tb_full,
            &tb_full.body_pr,
            &InheritedShapeContext::default(),
            300.0,
            200.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        let r_comp = text::layout_text_body(
            "s2",
            &tb_comp,
            &tb_comp.body_pr,
            &InheritedShapeContext::default(),
            300.0,
            200.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        let dy_full = r_full.lines[1].y_baseline_pt - r_full.lines[0].y_baseline_pt;
        let dy_comp = r_comp.lines[1].y_baseline_pt - r_comp.lines[0].y_baseline_pt;
        assert!(
            dy_comp < dy_full * 0.85,
            "20% lnSpcReduction must compress line spacing: dy_full={dy_full}, dy_comp={dy_comp}"
        );

        // 2. R4: baseline!=0 run (e.g. sz=5250 baseline=5000) scales vertical line height to 0.66x
        let tb_base = TextBody {
            paragraphs: vec![TextParagraph {
                runs: vec![TextRun {
                    text: "由内→向外".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(5250),
                        baseline_pct: Some(5000),
                        ea_font: Some("SimSun".into()),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let r_base = text::layout_text_body(
            "s3",
            &tb_base,
            &tb_base.body_pr,
            &InheritedShapeContext::default(),
            400.0,
            200.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(
            r_base.content_height_pt < 48.0,
            "baseline!=0 52.5pt run should use scaled ~34.65pt line height (<48pt), got {}",
            r_base.content_height_pt
        );

        // 3. R3: Japanese closing quote '」' must never wrap alone to the start of a new line
        let tb_jp = TextBody {
            body_pr: BodyProps {
                l_ins_emu: Some(0),
                r_ins_emu: Some(0),
                ..BodyProps::default()
            },
            paragraphs: vec![TextParagraph {
                runs: vec![TextRun {
                    text: "不能使用「それに」".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(2000),
                        ea_font: Some("SimSun".into()),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let r_jp = text::layout_text_body(
            "s4",
            &tb_jp,
            &tb_jp.body_pr,
            &InheritedShapeContext::default(),
            162.0,
            200.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        for ln in &r_jp.lines {
            assert!(
                !ln.text.starts_with('」'),
                "closing Japanese quote '」' must not start a wrapped line: {:?}",
                r_jp.lines.iter().map(|l| &l.text).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn test_sprint_98_underlined_tabs_hanging_spaces_lnref_presets_and_placeholders() {
        let mut fonts = FontManager::new();
        let theme = ThemeData {
            ln_styles: vec![
                PptxLine {
                    width_emu: Some(9525),
                    ..PptxLine::default()
                },
                PptxLine {
                    width_emu: Some(25400),
                    dash: Some("sysDash".into()),
                    cap: Some("rnd".into()),
                    ..PptxLine::default()
                },
            ],
            ..ThemeData::default()
        };
        let clr_map = HashMap::new();

        // 1. Underlined tab (\t) with u="heavy" + uFill draws a continuous heavy underline stroke
        let tb_tab = TextBody {
            body_pr: BodyProps {
                l_ins_emu: Some(0),
                r_ins_emu: Some(0),
                ..BodyProps::default()
            },
            paragraphs: vec![TextParagraph {
                ppr: ParaProps {
                    tab_stops: vec![TabStopDef {
                        pos_emu: 2_540_000, // 200 pt
                        align: TabStopAlign::Left,
                    }],
                    ..ParaProps::default()
                },
                runs: vec![TextRun {
                    text: " \t".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(3600),
                        underline: Some(true),
                        underline_style: Some("heavy".into()),
                        underline_color: Some(ColorSpec::srgb(Rgba::rgb(0x11, 0x22, 0x33))),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let res_tab = text::layout_text_body(
            "u_tab",
            &tb_tab,
            &tb_tab.body_pr,
            &InheritedShapeContext::default(),
            400.0,
            100.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        let heavy_strokes: Vec<&oxpage_model::StrokeStyle> = res_tab
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::StrokePath { stroke, .. } => Some(stroke),
                _ => None,
            })
            .collect();
        assert!(
            heavy_strokes.len() >= 2,
            "expected underline strokes for both space and tab advance, got {}",
            heavy_strokes.len()
        );
        assert!(
            heavy_strokes
                .iter()
                .all(|s| s.color == Rgba::rgb(0x11, 0x22, 0x33) && s.width_pt > 2.5),
            "heavy underline should honor uFill color and ~2x thickness"
        );

        // 2. Trailing ASCII spaces at soft line wrap must hang & be consumed (never leak to next line)
        let tb_ws = TextBody {
            body_pr: BodyProps {
                l_ins_emu: Some(0),
                r_ins_emu: Some(0),
                ..BodyProps::default()
            },
            paragraphs: vec![TextParagraph {
                runs: vec![TextRun {
                    text: "AAAA BBBB    CCCC".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(2400),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let res_ws = text::layout_text_body(
            "ws_wrap",
            &tb_ws,
            &tb_ws.body_pr,
            &InheritedShapeContext::default(),
            145.0,
            200.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert!(res_ws.lines.len() >= 2);
        for ln in res_ws.lines.iter().skip(1) {
            assert!(
                !ln.text.starts_with(' '),
                "wrapped continuation line must not start with leaked break spaces: {:?}",
                ln.text
            );
        }

        // 3. `<p:style><a:lnRef idx="2">` resolves theme.ln_styles[1] width (2.0 pt), dash & cap
        let st_ref = ShapeStyleRef {
            ln_ref_idx: Some(2),
            ln_ref_color: Some(ColorSpec::srgb(Rgba::BLACK)),
            ..ShapeStyleRef::default()
        };
        let resolved_st = theme::resolve_style_line(&st_ref, &theme, &clr_map)
            .expect("lnRef idx=2 should resolve");
        assert!((resolved_st.width_pt - 2.0).abs() < 1e-4);
        assert!(resolved_st.round_cap);
        assert_eq!(resolved_st.dash, vec![6.0, 2.0]); // ECMA-376 sysDash = [3w, w]

        // 4. `cap="all"` uppercases text, `anchorCtr="1"` centers text block horizontally
        let tb_cap = TextBody {
            body_pr: BodyProps {
                anchor_ctr: Some(true),
                ..BodyProps::default()
            },
            paragraphs: vec![TextParagraph {
                runs: vec![TextRun {
                    text: "Section Header".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(2000),
                        cap: Some("all".into()),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let res_cap = text::layout_text_body(
            "cap_ctr",
            &tb_cap,
            &tb_cap.body_pr,
            &InheritedShapeContext::default(),
            400.0,
            100.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert_eq!(res_cap.lines[0].text, "SECTION HEADER");
        let mid_x = (res_cap.lines[0].x_start_pt + res_cap.lines[0].x_end_pt) * 0.5;
        assert!(
            (mid_x - 200.0).abs() < 1.0,
            "anchorCtr=1 should horizontally center text block around 200pt, got {mid_x}"
        );

        // 5. `wordArtVert` stacks upright characters vertically top-to-bottom
        let tb_wav = TextBody {
            body_pr: BodyProps {
                vert: Some(TextVert::WordArtVert),
                ..BodyProps::default()
            },
            paragraphs: vec![TextParagraph {
                runs: vec![TextRun {
                    text: "ABC".into(),
                    rpr: RunProps {
                        size_hundredths_pt: Some(1600),
                        ..RunProps::default()
                    },
                    ..TextRun::default()
                }],
                ..TextParagraph::default()
            }],
            ..TextBody::default()
        };
        let res_wav = text::layout_text_body(
            "wav",
            &tb_wav,
            &tb_wav.body_pr,
            &InheritedShapeContext::default(),
            120.0,
            240.0,
            oxpage_model::Affine2D::identity(),
            &theme,
            &clr_map,
            &mut fonts,
        );
        assert_eq!(res_wav.lines[0].chars.len(), 3);
        assert!(
            res_wav.lines[0].chars[1].y_baseline_pt
                > res_wav.lines[0].chars[0].y_baseline_pt + 12.0,
            "wordArtVert chars must stack vertically downward"
        );

        // 6. ECMA-376 `star5` and `pentagon` touch full [0..w, 0..h] bounding box
        for name in ["star5", "pentagon", "flowChartTerminator"] {
            let ops = preset_shapes::build_preset_shape_ops(name, &[], 200.0, 120.0);
            let bb = oxpage_model::compute_path_bbox(&ops);
            assert!(
                bb[0].abs() < 1.0
                    && bb[1].abs() < 1.0
                    && (bb[2] - 200.0).abs() < 1.0
                    && (bb[3] - 120.0).abs() < 1.0,
                "{name} should span full bbox [0,0,200,120], got {bb:?}"
            );
        }

        // 7. Master placeholder inheritance: untyped content `idx="2"` maps to master `body`, NOT `dt idx="2"`
        let master = SlideMaster {
            shapes: vec![
                SlideElement::Shape(Box::new(ShapeNode {
                    id: "m_body".into(),
                    placeholder: Some(PlaceholderRef {
                        ph_type: Some("body".into()),
                        idx: Some(1),
                    }),
                    ..ShapeNode::default()
                })),
                SlideElement::Shape(Box::new(ShapeNode {
                    id: "m_dt".into(),
                    placeholder: Some(PlaceholderRef {
                        ph_type: Some("dt".into()),
                        idx: Some(2),
                    }),
                    ..ShapeNode::default()
                })),
            ],
            ..SlideMaster::default()
        };
        let content_right = ShapeNode {
            id: "s_right".into(),
            placeholder: Some(PlaceholderRef {
                ph_type: None,
                idx: Some(2),
            }),
            ..ShapeNode::default()
        };
        let doc = PresentationDoc::default();
        let inh = theme::resolve_shape_inheritance(&content_right, None, Some(&master), &doc);
        assert_eq!(
            inh.master_ph.map(|m| m.id.as_str()),
            Some("m_body"),
            "Two-Content idx=2 must inherit from master body placeholder, not master dt idx=2"
        );
    }

    #[test]
    fn test_longtail_hidden_duotone_clr_repl_alpha_bilevel_tile_and_table_diagonals() {
        // Build a 4x4 RGBA PNG with 4 distinct pixels:
        // (0,0): dark gray opaque (40,40,40,255)
        // (1,0): light gray opaque (180,180,180,255)
        // (0,1): semi-transparent low alpha (100,100,100,64)
        // (1,1): fully transparent (0,0,0,0)
        // Remaining pixels: semi-transparent high alpha (200,200,200,200)
        let mut icon = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 200, 200, 200]));
        icon.put_pixel(0, 0, image::Rgba([40, 40, 40, 255]));
        icon.put_pixel(1, 0, image::Rgba([180, 180, 180, 255]));
        icon.put_pixel(0, 1, image::Rgba([100, 100, 100, 64]));
        icon.put_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
        let mut icon_png = Vec::new();
        image::DynamicImage::ImageRgba8(icon)
            .write_to(&mut Cursor::new(&mut icon_png), image::ImageFormat::Png)
            .expect("encode icon png");

        // Build a 4x4 asymmetric tile PNG to test tiling + flip="xy"
        let mut tile = image::RgbaImage::from_pixel(4, 4, image::Rgba([240, 240, 250, 255]));
        tile.put_pixel(0, 0, image::Rgba([10, 20, 30, 255]));
        let mut tile_png = Vec::new();
        image::DynamicImage::ImageRgba8(tile)
            .write_to(&mut Cursor::new(&mut tile_png), image::ImageFormat::Png)
            .expect("encode tile png");

        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/icon.png"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/tile.png"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
    <!-- Hidden shape (must be suppressed) -->
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="HiddenRect" hidden="1"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr>
        <a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        <a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>
      </p:spPr>
    </p:sp>
    <!-- Hidden group containing visible child (whole group must be suppressed) -->
    <p:grpSp>
      <p:nvGrpSpPr><p:cNvPr id="3" name="HiddenGroup" hidden="1"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1270000" cy="1270000"/><a:chOff x="0" y="0"/><a:chExt cx="1270000" cy="1270000"/></a:xfrm></p:grpSpPr>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="4" name="ChildInHiddenGroup"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="0" y="0"/><a:ext cx="635000" cy="635000"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          <a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>
        </p:spPr>
      </p:sp>
    </p:grpSp>
    <!-- Tiled blipFill shape (40pt x 20pt -> 80x40 px at 144 DPI) -->
    <p:sp>
      <p:nvSpPr><p:cNvPr id="5" name="TiledShape"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr>
        <a:xfrm><a:off x="127000" y="127000"/><a:ext cx="508000" cy="254000"/></a:xfrm>
        <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
        <a:blipFill>
          <a:blip r:embed="rId2"/>
          <a:tile tx="0" ty="0" sx="100000" sy="100000" flip="xy" algn="tl"/>
        </a:blipFill>
      </p:spPr>
    </p:sp>
    <!-- Duotone picture -->
    <p:pic>
      <p:nvPicPr><p:cNvPr id="6" name="DuotonePic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
      <p:blipFill>
        <a:blip r:embed="rId1">
          <a:duotone><a:srgbClr val="1F497D"/><a:srgbClr val="F79646"/></a:duotone>
        </a:blip>
        <a:stretch><a:fillRect/></a:stretch>
      </p:blipFill>
      <p:spPr><a:xfrm><a:off x="1000000" y="1000000"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr>
    </p:pic>
    <!-- clrRepl picture -->
    <p:pic>
      <p:nvPicPr><p:cNvPr id="7" name="ClrReplPic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
      <p:blipFill>
        <a:blip r:embed="rId1">
          <a:clrRepl><a:srgbClr val="00B050"/></a:clrRepl>
        </a:blip>
        <a:stretch><a:fillRect/></a:stretch>
      </p:blipFill>
      <p:spPr><a:xfrm><a:off x="2500000" y="1000000"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr>
    </p:pic>
    <!-- alphaBiLevel picture -->
    <p:pic>
      <p:nvPicPr><p:cNvPr id="8" name="AlphaBiLevelPic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
      <p:blipFill>
        <a:blip r:embed="rId1">
          <a:alphaBiLevel thresh="50000"/>
        </a:blip>
        <a:stretch><a:fillRect/></a:stretch>
      </p:blipFill>
      <p:spPr><a:xfrm><a:off x="4000000" y="1000000"/><a:ext cx="1270000" cy="1270000"/></a:xfrm></p:spPr>
    </p:pic>
    <!-- Table with diagonal borders -->
    <p:graphicFrame>
      <p:nvGraphicFramePr><p:cNvPr id="9" name="DiagTable"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
      <p:xfrm><a:off x="127000" y="2540000"/><a:ext cx="2540000" cy="1270000"/></p:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">
        <a:tbl>
          <a:tblPr firstRow="0" bandRow="0"/>
          <a:tblGrid><a:gridCol w="2540000"/></a:tblGrid>
          <a:tr h="1270000">
            <a:tc>
              <a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody>
              <a:tcPr>
                <a:lnTlToBr w="19050"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill></a:lnTlToBr>
                <a:lnBlToTr w="12700"><a:solidFill><a:srgbClr val="0070C0"/></a:solidFill></a:lnBlToTr>
              </a:tcPr>
            </a:tc>
          </a:tr>
        </a:tbl>
      </a:graphicData></a:graphic>
    </p:graphicFrame>
  </p:spTree></p:cSld>
</p:sld>"#;

        let zip_bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
            ("ppt/media/icon.png", &icon_png),
            ("ppt/media/tile.png", &tile_png),
        ]);

        let doc = parse_pptx_bytes(&zip_bytes).expect("parse_pptx_bytes");
        assert_eq!(doc.slides.len(), 1);
        let elems = &doc.slides[0].elements;

        // Verify parsed hidden flags & table diagonal borders
        match &elems[0] {
            SlideElement::Shape(sp) => assert!(sp.hidden, "HiddenRect must be parsed hidden=true"),
            other => panic!("expected Shape, got {other:?}"),
        }
        match &elems[1] {
            SlideElement::Group(grp) => {
                assert!(grp.hidden, "HiddenGroup must be parsed hidden=true")
            }
            other => panic!("expected Group, got {other:?}"),
        }

        let mut fonts = FontManager::new();
        let res = layout_presentation(&doc, &mut fonts);
        let page = &res.scene.pages[0];
        let meta = &res.slides_meta[0];

        // 1. Hidden shape & hidden group child MUST NOT appear in shapes_meta or scene commands
        assert!(
            meta.shapes.iter().all(|s| s.id != "2" && s.id != "4"),
            "hidden shapes must be suppressed from layout"
        );
        assert!(
            !page.cmds.iter().any(|c| matches!(
                c,
                oxpage_model::SceneCmd::FillPath { tag: Some(t), .. }
                    if t == "shape_2" || t == "shape_4"
            )),
            "hidden shapes must not emit FillPath commands"
        );

        // Collect DrawImage commands
        let draw_imgs: Vec<&str> = page
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::DrawImage { media_key, .. } => Some(media_key.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            draw_imgs.len(),
            4,
            "tiled shape + 3 pics = 4 DrawImage cmds"
        );

        // 2. Verify tiled image dimensions and flip="xy" mirroring
        let tiled_key = draw_imgs[0];
        assert!(tiled_key.contains("#tile_"), "expected tiled derived key");
        let tiled_bytes = res.scene.media.get(tiled_key).expect("tiled media present");
        let tiled_img = image::load_from_memory(tiled_bytes)
            .expect("decode tiled png")
            .to_rgba8();
        assert_eq!(tiled_img.dimensions(), (80, 40));
        // Tile (0,0) has dark marker at (0,0); tile (1,0) flipped X puts marker at (7,0);
        // tile (0,1) flipped Y puts marker at (0,7); tile (1,1) flipped XY puts marker at (7,7).
        assert_eq!(tiled_img.get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert_eq!(tiled_img.get_pixel(7, 0).0, [10, 20, 30, 255]);
        assert_eq!(tiled_img.get_pixel(0, 7).0, [10, 20, 30, 255]);
        assert_eq!(tiled_img.get_pixel(7, 7).0, [10, 20, 30, 255]);

        // 3. Verify duotone pixel transform
        let dt_key = draw_imgs[1];
        assert!(dt_key.contains("_dt1f497d_f79646"), "expected duotone key");
        let dt_img = image::load_from_memory(res.scene.media.get(dt_key).expect("dt media"))
            .expect("decode dt")
            .to_rgba8();
        let p_dark = dt_img.get_pixel(0, 0).0;
        assert!(
            (i16::from(p_dark[0]) - 65).abs() <= 1
                && (i16::from(p_dark[1]) - 85).abs() <= 1
                && (i16::from(p_dark[2]) - 116).abs() <= 1
                && p_dark[3] == 255,
            "duotone dark pixel mismatch: {p_dark:?}"
        );
        let p_light = dt_img.get_pixel(1, 0).0;
        assert!(
            (i16::from(p_light[0]) - 183).abs() <= 1
                && (i16::from(p_light[1]) - 127).abs() <= 1
                && (i16::from(p_light[2]) - 86).abs() <= 1
                && p_light[3] == 255,
            "duotone light pixel mismatch: {p_light:?}"
        );
        assert_eq!(dt_img.get_pixel(1, 1).0[3], 0, "duotone preserves alpha=0");

        // 4. Verify clrRepl pixel transform
        let cr_key = draw_imgs[2];
        assert!(cr_key.contains("_cr00b050ff"), "expected clrRepl key");
        let cr_img = image::load_from_memory(res.scene.media.get(cr_key).expect("cr media"))
            .expect("decode cr")
            .to_rgba8();
        assert_eq!(cr_img.get_pixel(0, 0).0, [0, 176, 80, 255]);
        assert_eq!(cr_img.get_pixel(1, 0).0, [0, 176, 80, 255]);
        assert_eq!(cr_img.get_pixel(0, 1).0, [0, 176, 80, 64]);
        assert_eq!(cr_img.get_pixel(1, 1).0[3], 0);

        // 5. Verify alphaBiLevel pixel transform (thresh = 0.5 -> alpha 64 => 0, alpha 200 => 255)
        let ab_key = draw_imgs[3];
        assert!(ab_key.contains("_ab50000"), "expected alphaBiLevel key");
        let ab_img = image::load_from_memory(res.scene.media.get(ab_key).expect("ab media"))
            .expect("decode ab")
            .to_rgba8();
        assert_eq!(ab_img.get_pixel(0, 0).0[3], 255);
        assert_eq!(ab_img.get_pixel(0, 1).0[3], 0);
        assert_eq!(ab_img.get_pixel(2, 2).0[3], 255);

        // 6. Verify table diagonal borders (lnTlToBr red & lnBlToTr blue)
        let diag_strokes: Vec<(&Vec<PathOp>, Rgba)> = page
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::StrokePath {
                    ops,
                    stroke,
                    tag: Some(t),
                } if t.starts_with("tbl_diag_9_0_0") => Some((ops, stroke.color)),
                _ => None,
            })
            .collect();
        assert_eq!(diag_strokes.len(), 2, "expected 2 diagonal border strokes");
        // Table cell is at x=10pt..210pt (w=200pt), y=200pt..300pt (h=100pt)
        assert_eq!(diag_strokes[0].1, Rgba::rgb(0xC0, 0x00, 0x00));
        assert_eq!(diag_strokes[1].1, Rgba::rgb(0x00, 0x70, 0xC0));
        match (diag_strokes[0].0.as_slice(), diag_strokes[1].0.as_slice()) {
            (
                [PathOp::MoveTo(x0, y0), PathOp::LineTo(x1, y1)],
                [PathOp::MoveTo(bx0, by0), PathOp::LineTo(bx1, by1)],
            ) => {
                assert!((*x0 - 10.0).abs() < 0.1 && (*y0 - 200.0).abs() < 0.1);
                assert!((*x1 - 210.0).abs() < 0.1 && (*y1 - 300.0).abs() < 0.1);
                assert!((*bx0 - 10.0).abs() < 0.1 && (*by0 - 300.0).abs() < 0.1);
                assert!((*bx1 - 210.0).abs() < 0.1 && (*by1 - 200.0).abs() < 0.1);
            }
            other => panic!("unexpected diagonal path ops: {other:?}"),
        }
    }

    #[test]
    fn test_wedge_callout_four_edges_and_flipped_group_text_upright() {
        // 1. Top-edge wedgeRoundRectCallout (adj2 < -50000 points above top edge y < 0)
        let top_ops = build_geometry_ops(
            &GeometrySpec::Preset {
                name: "wedgeRoundRectCallout".to_string(),
                guides: vec![
                    ("adj1".to_string(), -22423),
                    ("adj2".to_string(), -104682),
                    ("adj3".to_string(), 16667),
                ],
            },
            200.0,
            100.0,
        );
        let top_bb = compute_path_bbox(&top_ops);
        assert!(
            top_bb[1] < -50.0,
            "top-edge callout tip must protrude above y=0, got bbox {top_bb:?}"
        );
        assert!(
            (top_bb[3] - 100.0).abs() < 1e-3,
            "top-edge callout must not protrude below bottom edge, got bbox {top_bb:?}"
        );

        // 2. Right-edge wedgeRectCallout (adj1 > 50000)
        let right_ops = build_geometry_ops(
            &GeometrySpec::Preset {
                name: "wedgeRectCallout".to_string(),
                guides: vec![("adj1".to_string(), 90000), ("adj2".to_string(), 0)],
            },
            200.0,
            100.0,
        );
        let right_bb = compute_path_bbox(&right_ops);
        assert!(
            right_bb[2] > 250.0,
            "right-edge callout tip must protrude right of x=200, got bbox {right_bb:?}"
        );

        // 3. Flipped parent group (flipH) must keep shape_text_to_slide un-mirrored (det > 0)
        let grp_xfrm = Transform2D {
            off_x: 100 * 12700,
            off_y: 50 * 12700,
            ext_cx: 300 * 12700,
            ext_cy: 150 * 12700,
            ch_off_x: Some(0),
            ch_off_y: Some(0),
            ch_ext_cx: Some(300 * 12700),
            ch_ext_cy: Some(150 * 12700),
            flip_h: true,
            ..Transform2D::default()
        };
        let parent_tf = group_child_transform(Affine2D::identity(), &grp_xfrm);
        let child_xfrm = Transform2D {
            off_x: 20 * 12700,
            off_y: 10 * 12700,
            ext_cx: 100 * 12700,
            ext_cy: 40 * 12700,
            has_off: true,
            has_ext: true,
            ..Transform2D::default()
        };
        let text_tf = shape_text_to_slide(parent_tf, &child_xfrm);
        let det = text_tf.a * text_tf.d - text_tf.b * text_tf.c;
        assert!(
            det > 0.0,
            "text transform inside flipH group must have positive det, got {det} ({text_tf:?})"
        );
        assert!(
            text_tf.a > 0.0,
            "text horizontal axis must remain left-to-right, got a={}",
            text_tf.a
        );
        // Center of child text box (50, 20) still maps to mirrored group position (100 + (300 - 70), 50 + 30) = (330, 80)
        let (cx, cy) = text_tf.transform_point(50.0, 20.0);
        assert!((cx - 330.0).abs() < 1e-4, "expected cx=330, got {cx}");
        assert!((cy - 80.0).abs() < 1e-4, "expected cy=80, got {cy}");
    }

    #[test]
    fn test_ole_mathtype_preview_and_safe_alternate_content() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
       xmlns:v="urn:schemas-microsoft-com:vml"
       xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="10" name="MathTypeEq1"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="1270000" y="635000"/><a:ext cx="2540000" cy="635000"/></p:xfrm>
        <a:graphic>
          <a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole">
            <mc:AlternateContent>
              <mc:Choice Requires="v">
                <p:oleObj spid="_x0000_s1026" name="MathType 6.0 Equation" progId="Equation.DSMT4" r:id="rIdOle1">
                  <p:embed/>
                </p:oleObj>
              </mc:Choice>
              <mc:Fallback>
                <p:oleObj name="MathType 6.0 Equation" progId="Equation.DSMT4" r:id="rIdOle1">
                  <p:embed/>
                  <p:pic>
                    <p:nvPicPr><p:cNvPr id="0" name=""/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
                    <p:blipFill><a:blip r:embed="rIdImg1"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
                    <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></a:xfrm></p:spPr>
                  </p:pic>
                </p:oleObj>
              </mc:Fallback>
            </mc:AlternateContent>
          </a:graphicData>
        </a:graphic>
      </p:graphicFrame>
      <p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="11" name="ChemDrawObj"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="1270000" y="1905000"/><a:ext cx="1905000" cy="1270000"/></p:xfrm>
        <a:graphic>
          <a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole">
            <p:oleObj progId="ChemDraw.Document.6.0" r:id="rIdOle2">
              <p:embed/>
              <p:pic>
                <p:nvPicPr><p:cNvPr id="0" name=""/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>
                <p:blipFill><a:blip r:embed="rIdImg1"/></p:blipFill>
                <p:spPr/>
              </p:pic>
            </p:oleObj>
          </a:graphicData>
        </a:graphic>
      </p:graphicFrame>
      <mc:AlternateContent>
        <mc:Choice Requires="p14">
          <p14:unsupportedWidget id="99"/>
        </mc:Choice>
        <mc:Fallback>
          <p:sp>
            <p:nvSpPr><p:cNvPr id="12" name="FallbackText"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
            <p:spPr><a:xfrm><a:off x="635000" y="3810000"/><a:ext cx="3810000" cy="635000"/></a:xfrm></p:spPr>
            <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>FallbackVisible</a:t></a:r></a:p></p:txBody>
          </p:sp>
        </mc:Fallback>
      </mc:AlternateContent>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        let slide_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/mathtype_preview.png"/>
  <Relationship Id="rIdOle1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="../embeddings/oleObject1.bin"/>
  <Relationship Id="rIdOle2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="../embeddings/oleObject2.bin"/>
</Relationships>"#;

        // Minimal 1x1 PNG header bytes (sufficient for media map + DrawImage emission)
        let dummy_png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
            ("ppt/media/mathtype_preview.png", dummy_png),
        ]);

        let doc = parse_pptx_bytes(&bytes).expect("parse pptx");
        assert_eq!(doc.slides.len(), 1);
        let els = &doc.slides[0].elements;
        assert_eq!(
            els.len(),
            3,
            "expected 2 OLE preview pictures + 1 mc:Fallback shape"
        );

        // 1. MathType OLE inside mc:AlternateContent/mc:Fallback adopts graphicFrame xfrm
        match &els[0] {
            SlideElement::Picture(pic) => {
                assert_eq!(pic.id, "10");
                assert_eq!(pic.name, "MathTypeEq1");
                assert_eq!(pic.media_key, "ppt/media/mathtype_preview.png");
                assert_eq!(pic.xfrm.off_x, 1_270_000);
                assert_eq!(pic.xfrm.off_y, 635_000);
                assert_eq!(pic.xfrm.ext_cx, 2_540_000);
                assert_eq!(pic.xfrm.ext_cy, 635_000);
            }
            other => panic!("expected Picture from MathType oleObj, got {other:?}"),
        }

        // 2. Direct ChemDraw p:oleObj adopts graphicFrame xfrm
        match &els[1] {
            SlideElement::Picture(pic) => {
                assert_eq!(pic.name, "ChemDrawObj");
                assert_eq!(pic.xfrm.ext_cx, 1_905_000);
                assert_eq!(pic.xfrm.ext_cy, 1_270_000);
            }
            other => panic!("expected Picture from ChemDraw oleObj, got {other:?}"),
        }

        // 3. Layout emits DrawImage cmds at exact frame bounds and renders mc:Fallback text
        let mut fonts = FontManager::new_empty();
        let res = layout_presentation(&doc, &mut fonts);
        let draw_imgs: Vec<[f64; 4]> = res.scene.pages[0]
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::DrawImage {
                    bbox_pt, media_key, ..
                } if media_key == "ppt/media/mathtype_preview.png" => Some(*bbox_pt),
                _ => None,
            })
            .collect();
        assert_eq!(draw_imgs.len(), 2);
        // 1,270,000 EMU = 100pt, 635,000 EMU = 50pt, width 200pt, height 50pt
        assert!((draw_imgs[0][0] - 100.0).abs() < 0.1);
        assert!((draw_imgs[0][1] - 50.0).abs() < 0.1);
        assert!((draw_imgs[0][2] - 300.0).abs() < 0.1);
        assert!((draw_imgs[0][3] - 100.0).abs() < 0.1);

        let fallback_rendered = res.scene.pages[0].cmds.iter().any(|c| {
            matches!(c, oxpage_model::SceneCmd::DrawText(t) if t.text.contains("FallbackVisible"))
        });
        assert!(
            fallback_rendered,
            "mc:Fallback shape must render when mc:Choice yields no supported elements"
        );
    }

    #[test]
    fn test_k12_stem_omml_pptx_parsing_and_layout() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main"
       xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="StemMath"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="635000" y="635000"/><a:ext cx="10160000" cy="5080000"/></a:xfrm></p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
          <a:p>
            <a14:m>
              <m:oMath>
                <m:acc><m:accPr><m:chr m:val="&#x20D7;"/></m:accPr><m:e><m:r><m:t>AB</m:t></m:r></m:e></m:acc>
                <m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e><m:r><m:t>CD</m:t></m:r></m:e></m:bar>
                <m:func>
                  <m:fName><m:limLow><m:e><m:r><m:t>lim</m:t></m:r></m:e><m:lim><m:r><m:t>x&#x2192;0</m:t></m:r></m:lim></m:limLow></m:fName>
                  <m:e><m:func><m:fName><m:r><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func></m:e>
                </m:func>
                <m:sPre><m:sub><m:r><m:t>6</m:t></m:r></m:sub><m:sup><m:r><m:t>14</m:t></m:r></m:sup><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre>
                <m:groupChr><m:groupChrPr><m:chr m:val="&#x23DF;"/><m:pos m:val="bot"/></m:groupChrPr><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:groupChr>
                <m:borderBox><m:e><m:r><m:t>E=mc</m:t></m:r></m:e></m:borderBox>
                <m:d><m:dPr><m:begChr m:val="("/><m:sepChr m:val=","/><m:endChr m:val=")"/></m:dPr><m:e><m:r><m:t>u</m:t></m:r></m:e><m:e><m:r><m:t>v</m:t></m:r></m:e></m:d>
              </m:oMath>
            </a14:m>
          </a:p>
        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);

        let doc = parse_pptx_bytes(&bytes).expect("parse stem pptx");
        let SlideElement::Shape(sp) = &doc.slides[0].elements[0] else {
            panic!("expected shape");
        };
        let omml = sp.text_body.as_ref().expect("txBody").paragraphs[0].runs[0]
            .math
            .as_ref()
            .expect("omml math");

        let oxpage_model::OmmlNode::Row(items) = omml else {
            panic!("expected OmmlNode::Row, got {omml:?}");
        };
        assert_eq!(items.len(), 7, "all 7 K-12 STEM OMML constructs must parse");
        assert!(matches!(items[0], oxpage_model::OmmlNode::Acc { .. }));
        assert!(matches!(
            items[1],
            oxpage_model::OmmlNode::Bar { top: true, .. }
        ));
        assert!(matches!(items[2], oxpage_model::OmmlNode::Func { .. }));
        assert!(matches!(items[3], oxpage_model::OmmlNode::PreSubSup { .. }));
        assert!(matches!(
            items[4],
            oxpage_model::OmmlNode::GroupChr { pos_top: false, .. }
        ));
        assert!(matches!(items[5], oxpage_model::OmmlNode::BorderBox { .. }));
        assert!(matches!(items[6], oxpage_model::OmmlNode::Delim { .. }));

        let mut fonts = FontManager::new_empty();
        let res = layout_presentation(&doc, &mut fonts);
        let all_text: String = res.scene.pages[0]
            .cmds
            .iter()
            .filter_map(|c| match c {
                oxpage_model::SceneCmd::DrawText(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect();
        for expected in [
            "AB", "CD", "lim", "sin", "14", "6", "C", "a+b", "E=mc", "u,v",
        ] {
            assert!(
                all_text.contains(expected),
                "expected '{expected}' in laid-out OMML text, got: {all_text}"
            );
        }
        let stroke_count = res.scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::StrokePath { .. }))
            .count();
        // Vector arrow (3) + overbar (1) + underbrace (6) + borderBox (4) = >= 14 strokes
        assert!(
            stroke_count >= 14,
            "expected >= 14 vector math strokes (arrow, bar, brace, box), got {stroke_count}"
        );
    }

    #[test]
    fn test_chartex_waterfall_inside_mc_alternate_content_renders_in_pptx() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="5143500"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdChartEx" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="../charts/chartEx1.xml"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
       xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
  <p:cSld>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <mc:AlternateContent>
        <mc:Choice Requires="cx1">
          <p:graphicFrame>
            <p:nvGraphicFramePr><p:cNvPr id="2" name="Waterfall"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
            <p:xfrm><a:off x="914400" y="914400"/><a:ext cx="6400800" cy="3657600"/></p:xfrm>
            <a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex">
              <cx:chart r:id="rIdChartEx"/>
            </a:graphicData></a:graphic>
          </p:graphicFrame>
        </mc:Choice>
        <mc:Fallback>
          <p:sp><p:nvSpPr><p:cNvPr id="3" name="Fallback"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
            <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm></p:spPr>
            <p:txBody><a:bodyPr/><a:p><a:r><a:t>FallbackUnsupported</a:t></a:r></a:p></p:txBody>
          </p:sp>
        </mc:Fallback>
      </mc:AlternateContent>
    </p:spTree>
  </p:cSld>
</p:sld>"#;

        let chartex_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
  <cx:chartData><cx:data id="0">
    <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">Start</cx:pt><cx:pt idx="1">Delta</cx:pt><cx:pt idx="2">End</cx:pt></cx:lvl></cx:strDim>
    <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">100</cx:pt><cx:pt idx="1">-35</cx:pt><cx:pt idx="2">65</cx:pt></cx:lvl></cx:numDim>
  </cx:data></cx:chartData>
  <cx:chart>
    <cx:plotArea><cx:plotAreaRegion>
      <cx:series layoutId="waterfall"><cx:dataId val="0"/><cx:layoutPr><cx:subtotals><cx:idx val="0"/><cx:idx val="2"/></cx:subtotals></cx:layoutPr></cx:series>
    </cx:plotAreaRegion></cx:plotArea>
  </cx:chart>
</cx:chartSpace>"#;

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
            ("ppt/charts/chartEx1.xml", chartex_xml),
        ]);

        let doc = parse_pptx_bytes(&bytes).expect("parse chartEx pptx");
        assert_eq!(doc.slides[0].elements.len(), 1);
        assert!(matches!(doc.slides[0].elements[0], SlideElement::Chart(_)));

        let mut fonts = FontManager::new_empty();
        let res = layout_presentation(&doc, &mut fonts);
        let wf_bars = res.scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_waterfall_bar"))
            .count();
        assert_eq!(wf_bars, 3);
        let has_fallback = res.scene.pages[0].cmds.iter().any(
            |c| matches!(c, oxpage_model::SceneCmd::DrawText(t) if t.text.contains("FallbackUnsupported")),
        );
        assert!(
            !has_fallback,
            "mc:Fallback shape must not render when ChartEx succeeds"
        );
    }

    #[test]
    fn test_uncached_smartart_auto_layouts_process_cycle_hierarchy_matrix_list_pyramid() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="5143500"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdDm" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="../diagrams/data1.xml"/>
  <Relationship Id="rIdLo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramLayout" Target="../diagrams/layout1.xml"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
    <p:graphicFrame>
      <p:nvGraphicFramePr><p:cNvPr id="2" name="SmartArt"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
      <p:xfrm><a:off x="457200" y="457200"/><a:ext cx="8229600" cy="4114800"/></p:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram">
        <dgm:relIds r:dm="rIdDm" r:lo="rIdLo"/>
      </a:graphicData></a:graphic>
    </p:graphicFrame>
  </p:spTree></p:cSld>
</p:sld>"#;

        // Hierarchy / OrgChart with parent-child cxnLst and ZERO cached drawing*.xml
        let data_hier = br#"<?xml version="1.0" encoding="UTF-8"?>
<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram"
               xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <dgm:ptLst>
    <dgm:pt modelId="1" type="node"><dgm:t><a:p><a:r><a:t>CEO</a:t></a:r></a:p></dgm:t></dgm:pt>
    <dgm:pt modelId="2" type="node"><dgm:t><a:p><a:r><a:t>Engineering</a:t></a:r></a:p></dgm:t></dgm:pt>
    <dgm:pt modelId="3" type="node"><dgm:t><a:p><a:r><a:t>Product</a:t></a:r></a:p></dgm:t></dgm:pt>
  </dgm:ptLst>
  <dgm:cxnLst>
    <dgm:cxn type="parOf" srcId="1" destId="2"/>
    <dgm:cxn type="parOf" srcId="1" destId="3"/>
  </dgm:cxnLst>
</dgm:dataModel>"#;

        for layout_id in [
            "urn:microsoft.com/office/officeart/2005/8/layout/orgChart1",
            "urn:microsoft.com/office/officeart/2005/8/layout/hProcess1",
            "urn:microsoft.com/office/officeart/2005/8/layout/cycle1",
            "urn:microsoft.com/office/officeart/2005/8/layout/matrix1",
            "urn:microsoft.com/office/officeart/2005/8/layout/vList1",
            "urn:microsoft.com/office/officeart/2005/8/layout/pyramid1",
        ] {
            let lo_xml = format!(
                r#"<dgm:layoutDef xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" uniqueId="{layout_id}"/>"#
            );
            let bytes = make_zip(&[
                ("ppt/presentation.xml", pres_xml),
                ("ppt/_rels/presentation.xml.rels", pres_rels),
                ("ppt/slides/slide1.xml", slide_xml),
                ("ppt/slides/_rels/slide1.xml.rels", slide_rels),
                ("ppt/diagrams/data1.xml", data_hier),
                ("ppt/diagrams/layout1.xml", lo_xml.as_bytes()),
            ]);

            let doc = parse_pptx_bytes(&bytes).expect("parse uncached smartart pptx");
            let SlideElement::SmartArt(sa) = &doc.slides[0].elements[0] else {
                panic!("expected SmartArt element for {layout_id}");
            };
            assert!(
                sa.drawing_path.is_none(),
                "fixture intentionally omits drawing*.xml"
            );
            assert!(
                sa.fallback_elements.len() >= 3,
                "expected auto-synthesized shapes for {layout_id}, got {}",
                sa.fallback_elements.len()
            );

            let mut fonts = FontManager::new_empty();
            let res = layout_presentation(&doc, &mut fonts);
            let all_text: String = res.scene.pages[0]
                .cmds
                .iter()
                .filter_map(|c| match c {
                    oxpage_model::SceneCmd::DrawText(t) => Some(t.text.as_str()),
                    _ => None,
                })
                .collect();
            for expected in ["CEO", "Engineering", "Product"] {
                assert!(
                    all_text.contains(expected),
                    "layout {layout_id} missing '{expected}' in rendered text: {all_text}"
                );
            }
        }
    }

    #[test]
    fn test_pptx_wordart_gradient_fill_outline_and_run_effects() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="5143500"/>
</p:presentation>"#;

        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;

        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="WordArtTitle"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="457200" y="457200"/><a:ext cx="8229600" cy="1828800"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr>
      <p:txBody>
        <a:bodyPr/>
        <a:p>
          <a:r>
            <a:rPr lang="en-US" sz="4800" b="1">
              <a:gradFill>
                <a:gsLst>
                  <a:gs pos="0"><a:srgbClr val="2563EB"/></a:gs>
                  <a:gs pos="100000"><a:srgbClr val="10B981"/></a:gs>
                </a:gsLst>
                <a:lin ang="0" scaled="1"/>
              </a:gradFill>
              <a:ln w="12700"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:ln>
              <a:effectLst>
                <a:outerShdw blurRad="38100" dist="25400" dir="2700000"><a:srgbClr val="000000"><a:alpha val="45000"/></a:srgbClr></a:outerShdw>
                <a:glow rad="50800"><a:srgbClr val="38BDF8"/></a:glow>
              </a:effectLst>
            </a:rPr>
            <a:t>OXPAGE</a:t>
          </a:r>
        </a:p>
        <a:p>
          <a:r>
            <a:rPr lang="en-US" sz="2400">
              <a:solidFill><a:srgbClr val="1E293B"/></a:solidFill>
              <a:effectLst>
                <a:outerShdw blurRad="25400" dist="12700" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw>
              </a:effectLst>
            </a:rPr>
            <a:t>ShadowSub</a:t>
          </a:r>
        </a:p>
      </p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse wordart pptx");
        let mut fonts = FontManager::new();
        let bundled = std::path::Path::new("../../assets/fonts/DejaVuSans.ttf");
        if fonts.face_count() == 0
            && let Ok(ttf) = std::fs::read(bundled)
        {
            fonts.load_font_bytes(ttf);
        }
        let res = layout_presentation(&doc, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;

        let has_grad_text_fill = cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::FillPath {
                    fill: oxpage_model::FillStyle::LinearGradient { stops, .. },
                    tag: Some(t),
                    ..
                } if t == "wordart_text_fill" && stops.len() == 2
            )
        });
        let has_text_outline = cmds.iter().any(|c| {
            matches!(
                c,
                oxpage_model::SceneCmd::StrokePath { tag: Some(t), .. } if t == "wordart_text_outline"
            )
        });
        let push_count = cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::PushEffectLayer { .. }))
            .count();
        let pop_count = cmds
            .iter()
            .filter(|c| matches!(c, oxpage_model::SceneCmd::PopEffectLayer))
            .count();
        let has_shadow_sub = cmds
            .iter()
            .any(|c| matches!(c, oxpage_model::SceneCmd::DrawText(t) if t.text == "ShadowSub"));

        if fonts.face_count() > 0 {
            assert!(has_grad_text_fill, "gradient WordArt fill path must emit");
            assert!(has_text_outline, "WordArt text outline stroke must emit");
        }
        assert_eq!(
            push_count, 3,
            "2 effects on WordArt + 1 shadow on ShadowSub"
        );
        assert_eq!(push_count, pop_count, "effect layers must be balanced");
        assert!(has_shadow_sub, "shadow-only run must keep DrawText");
    }

    #[test]
    fn test_pptx_embedded_video_and_audio_placeholder_and_play_badge() {
        let pres_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="5143500"/>
</p:presentation>"#;
        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
        let slide_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>
    <p:pic>
      <p:nvPicPr><p:cNvPr id="2" name="DemoVideo"/><p:cNvPicPr/><p:nvPr><a:videoFile r:link="rIdVid"/></p:nvPr></p:nvPicPr>
      <p:blipFill/>
      <p:spPr><a:xfrm><a:off x="457200" y="457200"/><a:ext cx="3657600" cy="2286000"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr>
    </p:pic>
    <p:pic>
      <p:nvPicPr><p:cNvPr id="3" name="Narration"/><p:cNvPicPr/><p:nvPr><a:audioFile r:link="rIdAud"/></p:nvPr></p:nvPicPr>
      <p:blipFill/>
      <p:spPr><a:xfrm><a:off x="4572000" y="457200"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr>
    </p:pic>
  </p:spTree></p:cSld>
</p:sld>"#;

        let bytes = make_zip(&[
            ("ppt/presentation.xml", pres_xml),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide_xml),
        ]);
        let doc = parse_pptx_bytes(&bytes).expect("parse media pptx");
        assert_eq!(doc.slides[0].elements.len(), 2);
        let mut fonts = FontManager::new_empty();
        let res = layout_presentation(&doc, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;
        assert!(cmds.iter().any(|c| matches!(c, oxpage_model::SceneCmd::FillPath { tag: Some(t), .. } if t == "media_placeholder_bg")));
        assert!(cmds.iter().any(|c| matches!(c, oxpage_model::SceneCmd::FillPath { tag: Some(t), .. } if t == "media_play_icon")));
        assert!(cmds.iter().any(|c| matches!(c, oxpage_model::SceneCmd::FillPath { tag: Some(t), .. } if t == "media_audio_icon")));
    }
}

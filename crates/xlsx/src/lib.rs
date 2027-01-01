#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
//! Independent Pure-Rust XLSX Engine: streaming XML parser, hybrid SoA sparse workbook model,
//! Fenwick Tree 1M-row dimension index with persistent caching, calibrated column/row layout,
//! number formatter, formula engine, conditional formatting, print pagination, and 4-quadrant
//! freeze pane viewport compiler.

pub mod fenwick;
pub mod formula;
pub mod layout;
pub mod model;
pub mod numfmt;
pub mod parser;
pub mod print;
pub mod style;

pub use fenwick::{DimensionIndex, MAX_EXCEL_COLS, MAX_EXCEL_ROWS};
pub use formula::{
    DependencyGraph, FormulaValue, SheetCellKey, autofill_table_calculated_columns,
    build_dependency_graph, eval_expression, evaluate_workbook, recalculate_dirty,
    shift_formula_refs,
};
pub use layout::{
    ColumnWidthConfig, INDENT_STEP_PT, LayoutMode, MAX_ROW_HEIGHT_PT, SheetGridLayout,
    border_stroke_spec, compute_autofit_row_height_pt, compute_default_row_height_pt,
    compute_mdw_px, layout_cell_text, resolve_shared_border, xml_col_width_to_pt,
};
pub use model::*;
pub use numfmt::{
    FormattedValue, builtin_format_code, excel_serial_to_ymd, format_cell_value,
    format_cell_value_for_width, format_general, format_number, ymd_to_excel_serial,
};
pub use parser::parse_xlsx_bytes;
pub use print::{
    CellLayoutInfo, SheetLayoutSummary, XlsxLayoutResult, extract_dispimg_id, layout_viewport,
    layout_viewport_cached, layout_viewport_with_config, layout_workbook_print,
    layout_workbook_print_with_config, paper_size_pt,
};
pub use style::{
    DataBarOverlay, IconBadgeOverlay, ResolvedBorder, ResolvedBorderSide, ResolvedCellStyle,
    apply_conditional_formatting, resolve_cell_style, resolve_color,
};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use oxpage_font::FontManager;
    use oxpage_model::{FillStyle, Rgba, SceneCmd};
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn make_wb_with_sheet(name: &str) -> Workbook {
        let mut wb = Workbook::default();
        wb.sheets.push(Worksheet {
            name: name.to_string(),
            sheet_id: 1,
            ..Worksheet::default()
        });
        wb
    }

    fn set_num(ws: &mut Worksheet, r: u32, c: u32, v: f64) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Number(v),
                formula: None,
                display_text: format_general(v),
            },
        );
    }

    fn set_str(ws: &mut Worksheet, r: u32, c: u32, s: &str) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::InlineString(s.to_string()),
                formula: None,
                display_text: s.to_string(),
            },
        );
    }

    fn set_formula(ws: &mut Worksheet, r: u32, c: u32, expr: &str) {
        ws.cells.insert(
            r,
            c,
            CellRecord {
                style_id: 0,
                raw_value: CellRawValue::Empty,
                formula: Some(FormulaCell {
                    expr: expr.to_string(),
                    kind: FormulaKind::Normal,
                    cached_value: None,
                    evaluated_value: None,
                }),
                display_text: String::new(),
            },
        );
    }

    // ------------------------------------------------------------------------
    // 1. Fenwick Tree 1M-Row Benchmark & Accuracy
    // ------------------------------------------------------------------------
    #[test]
    fn test_fenwick_one_million_rows() {
        let mut idx = DimensionIndex::new(MAX_EXCEL_ROWS, 15.0);
        assert_eq!(idx.len(), 1_048_576);
        assert!((idx.offset_of(0) - 0.0).abs() < 1e-9);
        assert!((idx.offset_of(1000) - 15_000.0).abs() < 1e-6);
        assert!((idx.offset_of(MAX_EXCEL_ROWS) - 1_048_576.0 * 15.0).abs() < 1e-3);

        // Hide rows 10..20 and set row 500_000 to 60pt
        for r in 10..20 {
            idx.set_size(r, 0.0);
        }
        idx.set_size(500_000, 60.0);
        idx.set_size(1_048_575, 30.0);

        // Offset of row 20 = 10 * 15 + 10 * 0 = 150.0
        assert!((idx.offset_of(20) - 150.0).abs() < 1e-6);
        // Binary search at 150.0 skips hidden rows 10..20 and lands on row 20!
        assert_eq!(idx.index_at_offset(150.0), 20);
        assert_eq!(idx.index_at_offset(149.9), 9);

        // Offset of row 500_001 = 500_001*15 - 10*15 + (60 - 15) = 7_500_015 - 150 + 45 = 7_499_910
        let expected_500_001 = 500_001.0 * 15.0 - 150.0 + 45.0;
        assert!((idx.offset_of(500_001) - expected_500_001).abs() < 1e-5);
        assert_eq!(idx.index_at_offset(expected_500_001 - 1.0), 500_000);
        assert_eq!(idx.index_at_offset(expected_500_001), 500_001);

        let vis = idx.visible_range(150.0, 195.0).unwrap();
        assert_eq!(vis, (20, 23));
    }

    // ------------------------------------------------------------------------
    // 2. Number Formatting (Built-ins, 1900 Lotus Bug, 1904, Custom, Elapsed)
    // ------------------------------------------------------------------------
    #[test]
    fn test_numfmt_1900_lotus_and_1904_dates() {
        // 1900 date system: serial 1 = 1900-01-01, serial 60 = 1900-02-29 (Lotus bug!), serial 61 = 1900-03-01
        assert_eq!(excel_serial_to_ymd(1.0, false), (1900, 1, 1, 1));
        assert_eq!(excel_serial_to_ymd(59.0, false), (1900, 2, 28, 3));
        assert_eq!(excel_serial_to_ymd(60.0, false), (1900, 2, 29, 3));
        assert_eq!(excel_serial_to_ymd(61.0, false), (1900, 3, 1, 4));

        // 2024-03-15 in 1900 system
        let serial_2024 = ymd_to_excel_serial(2024, 3, 15, false);
        assert_eq!(
            format_number(serial_2024, "yyyy-mm-dd", false).text,
            "2024-03-15"
        );
        assert_eq!(
            format_number(serial_2024, "yyyy\"年\"m\"月\"d\"日\"", false).text,
            "2024年3月15日"
        );

        // 1904 date system: serial 0 = 1904-01-01
        assert_eq!(excel_serial_to_ymd(0.0, true), (1904, 1, 1, 5));
        let serial_1904 = ymd_to_excel_serial(2024, 3, 15, true);
        assert_eq!(
            format_number(serial_1904, "yyyy-mm-dd", true).text,
            "2024-03-15"
        );
        assert!((serial_2024 - serial_1904 - 1462.0).abs() < 1e-9);

        // Elapsed time [h]:mm:ss (1.5 days = 36:00:00)
        assert_eq!(format_number(1.5, "[h]:mm:ss", false).text, "36:00:00");
        assert_eq!(format_number(1.5 / 24.0, "[m]:ss", false).text, "90:00");
    }

    #[test]
    fn test_numfmt_sections_conditions_and_numeric_patterns() {
        // General 15-digit & scientific thresholds (0.00001 stays decimal; <1e-5 goes scientific)
        assert_eq!(format_general(1234.56), "1234.56");
        assert_eq!(format_general(-0.0), "0");
        assert!(format_general(1e12).contains('E'));
        assert_eq!(format_general(1e-5), "0.00001");
        assert!(format_general(1e-6).contains('E'));

        // Fixed denominator fraction, accounting zero, and built-in scientific
        assert_eq!(format_number(2.375, "# ?/8", false).text, "2 3/8");
        assert_eq!(format_number(123456.78, "##0.0E+0", false).text, "1.2E+5");
        let acc_zero = format_number(
            0.0,
            r#"_("¥"* #,##0.00_);_("¥"* (#,##0.00);_("¥"* "-"??_);_(@_)"#,
            false,
        );
        assert_eq!(
            acc_zero.text.split_whitespace().collect::<Vec<_>>(),
            vec!["¥", "-"]
        );

        // Currency, thousands grouping, scaling, percentage, scientific, fractions
        assert_eq!(
            format_number(12345.678, "¥#,##0.00", false).text,
            "¥12,345.68"
        );
        assert_eq!(
            format_number(1_250_000.0, "#,##0.0,\"K\"", false).text,
            "1,250.0K"
        );
        assert_eq!(format_number(0.1234, "0.0%", false).text, "12.3%");
        assert_eq!(format_number(1234.5, "0.00E+00", false).text, "1.23E+03");
        assert_eq!(format_number(2.75, "# ?/?", false).text, "2 3/4");

        // 4-section format with color tag
        let neg = format_number(-42.5, "#,##0.00;[Red](#,##0.00);\"-\";@", false);
        assert_eq!(neg.text, "(42.50)");
        assert_eq!(neg.color, Some(Rgba::rgb(0xFF, 0x00, 0x00)));
        let zero = format_number(0.0, "#,##0.00;[Red](#,##0.00);\"-\";@", false);
        assert_eq!(zero.text, "-");

        // Conditional brackets
        let hi = format_number(150.0, "[Blue][>100]\"High\";[Red][<=0]\"Low\";0", false);
        assert_eq!(hi.text, "High");
        assert_eq!(hi.color, Some(Rgba::rgb(0x00, 0x00, 0xFF)));
        let mid = format_number(50.0, "[Blue][>100]\"High\";[Red][<=0]\"Low\";0", false);
        assert_eq!(mid.text, "50");
    }

    // ------------------------------------------------------------------------
    // 3. Formula Engine — ALL 32 Required Functions + Precedence + Cycles
    // ------------------------------------------------------------------------
    #[test]
    fn test_formula_precedence_and_range_intersection() {
        let mut wb = make_wb_with_sheet("Sheet1");
        let ws = &mut wb.sheets[0];
        // Grid C1:F4 (cols 2..=5, rows 0..=3)
        for r in 0..4u32 {
            for c in 2..6u32 {
                set_num(ws, r, c, f64::from((r + 1) * 10 + (c + 1)));
            }
        }
        // Empirical SpreadsheetML precedence laws (p10_01):
        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(0, 0), "=-2^2"),
            FormulaValue::Number(4.0)
        );
        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(0, 0), "=2^3^2"),
            FormulaValue::Number(64.0)
        );
        // Space range intersection: C1:E3 (rows 0..=2, cols 2..=4) ∩ D2:F4 (rows 1..=3, cols 3..=5)
        // = D2:E3 (rows 1..=2, cols 3..=4):
        // D2=24, E2=25, D3=34, E3=35 => sum = 118
        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(0, 0), "=SUM(C1:E3 D2:F4)"),
            FormulaValue::Number(118.0)
        );
        // Disjoint intersection => #NULL!
        assert_eq!(
            eval_expression(&wb, 0, CellCoord::new(0, 0), "=A1:B2 D4:E5"),
            FormulaValue::Error("#NULL!".to_string())
        );
    }

    #[test]
    fn test_formula_all_32_functions() {
        let mut wb = make_wb_with_sheet("Data");
        {
            let ws = &mut wb.sheets[0];
            // A1:C6 table: Region, Item, Amount
            set_str(ws, 0, 0, "Region");
            set_str(ws, 0, 1, "Item");
            set_str(ws, 0, 2, "Amount");

            set_str(ws, 1, 0, "East");
            set_str(ws, 1, 1, "Apple");
            set_num(ws, 1, 2, 100.0);

            set_str(ws, 2, 0, "West");
            set_str(ws, 2, 1, "Banana");
            set_num(ws, 2, 2, 200.0);

            set_str(ws, 3, 0, "East");
            set_str(ws, 3, 1, "Apple");
            set_num(ws, 3, 2, 150.0);

            set_str(ws, 4, 0, "North");
            set_str(ws, 4, 1, "Cherry");
            set_num(ws, 4, 2, 50.0);

            set_str(ws, 5, 0, "East");
            set_str(ws, 5, 1, "Banana");
            set_num(ws, 5, 2, 300.0);
        }

        // Defined name & second sheet for cross-sheet reference
        wb.defined_names.push(DefinedName {
            name: "TaxRate".to_string(),
            local_sheet_id: None,
            expr: "0.1".to_string(),
        });
        let mut s2 = Worksheet {
            name: "Other Sheet".to_string(),
            sheet_id: 2,
            ..Worksheet::default()
        };
        set_num(&mut s2, 0, 0, 42.0);
        wb.sheets.push(s2);

        let o = CellCoord::new(10, 0);
        let ev = |e: &str| eval_expression(&wb, 0, o, e);

        // 1-6: SUM, AVERAGE, MIN, MAX, COUNT, COUNTA
        assert_eq!(ev("=SUM(C2:C6)"), FormulaValue::Number(800.0));
        assert_eq!(ev("=AVERAGE(C2:C6)"), FormulaValue::Number(160.0));
        assert_eq!(ev("=MIN(C2:C6)"), FormulaValue::Number(50.0));
        assert_eq!(ev("=MAX(C2:C6)"), FormulaValue::Number(300.0));
        assert_eq!(ev("=COUNT(C1:C6)"), FormulaValue::Number(5.0));
        assert_eq!(ev("=COUNTA(C1:C6)"), FormulaValue::Number(6.0));

        // 7-9: IF, IFS, IFERROR
        assert_eq!(
            ev("=IF(C2>=100, \"OK\", \"NO\")"),
            FormulaValue::Text("OK".into())
        );
        assert_eq!(
            ev("=IFS(C5>100, \"Hi\", C5>=50, \"Mid\", TRUE, \"Lo\")"),
            FormulaValue::Text("Mid".into())
        );
        assert_eq!(ev("=IFERROR(1/0, 999)"), FormulaValue::Number(999.0));

        // 10-13: SUMIF, SUMIFS, COUNTIF, COUNTIFS
        assert_eq!(
            ev("=SUMIF(A2:A6, \"East\", C2:C6)"),
            FormulaValue::Number(550.0)
        );
        assert_eq!(
            ev("=SUMIFS(C2:C6, A2:A6, \"East\", B2:B6, \"Apple\")"),
            FormulaValue::Number(250.0)
        );
        assert_eq!(ev("=COUNTIF(C2:C6, \">=150\")"), FormulaValue::Number(3.0));
        assert_eq!(
            ev("=COUNTIFS(A2:A6, \"East\", B2:B6, \"B*\")"),
            FormulaValue::Number(1.0)
        );

        // 14-18: VLOOKUP, HLOOKUP, XLOOKUP, INDEX, MATCH
        assert_eq!(
            ev("=VLOOKUP(\"Cherry\", B2:C6, 2, FALSE)"),
            FormulaValue::Number(50.0)
        );
        assert_eq!(
            ev("=HLOOKUP(\"Amount\", A1:C6, 3, FALSE)"),
            FormulaValue::Number(200.0)
        );
        assert_eq!(
            ev("=XLOOKUP(\"North\", A2:A6, C2:C6, \"Missing\")"),
            FormulaValue::Number(50.0)
        );
        assert_eq!(
            ev("=XLOOKUP(\"South\", A2:A6, C2:C6, \"Missing\")"),
            FormulaValue::Text("Missing".into())
        );
        assert_eq!(
            ev("=INDEX(C2:C6, MATCH(\"Cherry\", B2:B6, 0))"),
            FormulaValue::Number(50.0)
        );

        // 19-23: ROUND, TEXT, LEFT, RIGHT, MID
        assert_eq!(ev("=ROUND(12.3456, 2)"), FormulaValue::Number(12.35));
        assert_eq!(
            ev("=TEXT(1234.5, \"#,##0.00\")"),
            FormulaValue::Text("1,234.50".into())
        );
        assert_eq!(
            ev("=LEFT(\"HelloWorld\", 5)"),
            FormulaValue::Text("Hello".into())
        );
        assert_eq!(
            ev("=RIGHT(\"HelloWorld\", 5)"),
            FormulaValue::Text("World".into())
        );
        assert_eq!(
            ev("=MID(\"HelloWorld\", 4, 4)"),
            FormulaValue::Text("loWo".into())
        );

        // 24-27: DATE, YEAR, MONTH, DAY
        assert_eq!(
            ev("=YEAR(DATE(2025, 11, 23))"),
            FormulaValue::Number(2025.0)
        );
        assert_eq!(ev("=MONTH(DATE(2025, 11, 23))"), FormulaValue::Number(11.0));
        assert_eq!(ev("=DAY(DATE(2025, 11, 23))"), FormulaValue::Number(23.0));

        // 28-29: AND, OR
        assert_eq!(ev("=AND(C2=100, C3=200)"), FormulaValue::Bool(true));
        assert_eq!(ev("=OR(C2=999, C5=50)"), FormulaValue::Bool(true));

        // 30-32: FILTER, SORT, UNIQUE
        assert_eq!(
            ev("=SUM(FILTER(C2:C6, A2:A6=\"East\"))"),
            FormulaValue::Number(550.0)
        );
        assert_eq!(
            ev("=INDEX(SORT(C2:C6, 1, -1), 1, 1)"),
            FormulaValue::Number(300.0)
        );
        assert_eq!(
            ev("=COUNTA(UNIQUE(A2:A6))"),
            FormulaValue::Number(3.0) // East, West, North
        );

        // Cross-sheet + Defined Name
        assert_eq!(ev("='Other Sheet'!A1 * TaxRate"), FormulaValue::Number(4.2));
    }

    #[test]
    fn test_formula_cycle_detection_and_shared_shift() {
        let mut wb = make_wb_with_sheet("Sheet1");
        {
            let ws = &mut wb.sheets[0];
            set_formula(ws, 0, 0, "B1 + 1");
            set_formula(ws, 0, 1, "A1 + 1");
            set_formula(ws, 1, 0, "A1 * 2");
        }
        evaluate_workbook(&mut wb, true);
        let a1 = wb.sheets[0].cells.get(0, 0).unwrap();
        assert_eq!(
            a1.formula.as_ref().unwrap().evaluated_value,
            Some(CellRawValue::Error("#CYCLE!".to_string()))
        );
        // Error propagation
        let a2 = wb.sheets[0].cells.get(1, 0).unwrap();
        assert_eq!(
            a2.formula.as_ref().unwrap().evaluated_value,
            Some(CellRawValue::Error("#CYCLE!".to_string()))
        );

        // Shared formula shifting preserves `$` anchors
        let shifted = shift_formula_refs("SUM($A$1:A2) + B$1 + $C2", 3, 2);
        assert_eq!(shifted, "SUM($A$1:C5) + D$1 + $C5");
    }

    // ------------------------------------------------------------------------
    // 4. Border Conflict Resolution Priority
    // ------------------------------------------------------------------------
    #[test]
    fn test_border_conflict_priority() {
        let ordered = [
            BorderStyleKind::None,
            BorderStyleKind::Hair,
            BorderStyleKind::Dotted,
            BorderStyleKind::DashDotDot,
            BorderStyleKind::DashDot,
            BorderStyleKind::Dashed,
            BorderStyleKind::Thin,
            BorderStyleKind::MediumDashDotDot,
            BorderStyleKind::SlantDashDot,
            BorderStyleKind::MediumDashDot,
            BorderStyleKind::MediumDashed,
            BorderStyleKind::Medium,
            BorderStyleKind::Thick,
            BorderStyleKind::Double,
        ];
        for win_pair in ordered.windows(2) {
            let low = ResolvedBorderSide {
                style: win_pair[0],
                color: Rgba::rgb(0xFF, 0, 0),
            };
            let high = ResolvedBorderSide {
                style: win_pair[1],
                color: Rgba::rgb(0, 0, 0xFF),
            };
            assert_eq!(resolve_shared_border(low, high).style, win_pair[1]);
            assert_eq!(resolve_shared_border(high, low).style, win_pair[1]);
        }

        // Equal priority -> second (bottom/right cell) wins
        let top_cell = ResolvedBorderSide {
            style: BorderStyleKind::Medium,
            color: Rgba::rgb(0xFF, 0, 0),
        };
        let bot_cell = ResolvedBorderSide {
            style: BorderStyleKind::Medium,
            color: Rgba::rgb(0, 0x80, 0),
        };
        assert_eq!(
            resolve_shared_border(top_cell, bot_cell).color,
            bot_cell.color
        );
    }

    // ------------------------------------------------------------------------
    // 5. Conditional Formatting Evaluator (Priority + stopIfTrue + Scales)
    // ------------------------------------------------------------------------
    #[test]
    fn test_conditional_formatting_rules() {
        let mut wb = make_wb_with_sheet("CF");
        wb.styles.dxfs.push(DxfRecord {
            fill: Some(FillDef::Pattern {
                pattern_type: "solid".to_string(),
                fg: Some(ColorSpec {
                    rgb: Some(Rgba::rgb(0xFF, 0xCC, 0xCC)),
                    ..ColorSpec::default()
                }),
                bg: None,
            }),
            ..DxfRecord::default()
        });
        wb.styles.dxfs.push(DxfRecord {
            fill: Some(FillDef::Pattern {
                pattern_type: "solid".to_string(),
                fg: Some(ColorSpec {
                    rgb: Some(Rgba::rgb(0xCC, 0xFF, 0xCC)),
                    ..ColorSpec::default()
                }),
                bg: None,
            }),
            ..DxfRecord::default()
        });

        let ws = &mut wb.sheets[0];
        set_num(ws, 0, 0, 10.0);
        set_num(ws, 1, 0, 50.0);
        set_num(ws, 2, 0, 100.0);
        set_num(ws, 3, 0, 50.0); // duplicate

        ws.conditional_formatting.push(ConditionalFormatting {
            sqref: vec![CellRange::new(CellCoord::new(0, 0), CellCoord::new(3, 0))],
            rules: vec![
                CfRule {
                    rule_type: CfRuleType::CellIs {
                        operator: "greaterThan".to_string(),
                        formulas: vec!["80".to_string()],
                    },
                    priority: 1,
                    stop_if_true: true,
                    dxf_id: Some(0),
                },
                CfRule {
                    rule_type: CfRuleType::AboveAverage {
                        above: true,
                        equal_average: false,
                        std_dev: None,
                    },
                    priority: 2,
                    stop_if_true: false,
                    dxf_id: Some(1),
                },
                CfRule {
                    rule_type: CfRuleType::DataBar {
                        color: Some(ColorSpec {
                            rgb: Some(Rgba::rgb(0x44, 0x72, 0xC4)),
                            ..ColorSpec::default()
                        }),
                        points: vec![
                            CfvoSpec {
                                kind: "min".to_string(),
                                val: None,
                            },
                            CfvoSpec {
                                kind: "max".to_string(),
                                val: None,
                            },
                        ],
                        show_value: true,
                    },
                    priority: 3,
                    stop_if_true: false,
                    dxf_id: None,
                },
            ],
        });

        // Row 2 (value 100): matches priority 1 (stop_if_true = true) => red fill, no dataBar!
        let mut st_hi = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(2, 0), 0);
        apply_conditional_formatting(&wb, 0, CellCoord::new(2, 0), &mut st_hi);
        assert!(matches!(st_hi.fill, FillStyle::Solid(c) if c == Rgba::rgb(0xFF, 0xCC, 0xCC)));
        assert!(st_hi.data_bar.is_none());

        // Row 1 (value 50): does not match >80, does not match > avg(52.5), gets DataBar frac = (50-10)/90
        let mut st_mid = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(1, 0), 0);
        apply_conditional_formatting(&wb, 0, CellCoord::new(1, 0), &mut st_mid);
        let db = st_mid.data_bar.unwrap();
        assert!((db.fraction - (40.0 / 90.0)).abs() < 1e-6);
    }

    // ------------------------------------------------------------------------
    // 6. Streaming XLSX ZIP End-to-End + Missing Cache + Print Pagination + Viewport
    // ------------------------------------------------------------------------
    fn build_sample_xlsx_zip() -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <workbookPr date1904="0"/>
  <sheets>
    <sheet name="Report" sheetId="1" r:id="rId1"/>
  </sheets>
  <definedNames>
    <definedName name="_xlnm.Print_Titles" localSheetId="0">Report!$1:$1</definedName>
  </definedNames>
</workbook>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/styles.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="4" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
  </cellXfs>
</styleSheet>"#,
            )
            .unwrap();

            zip.start_file("xl/sharedStrings.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
  <si><t>Product</t></si>
  <si><t>Total</t></si>
</sst>"#,
            )
            .unwrap();

            // Build 40 rows + shared formula without `<v>` cache + freeze pane + manual row break + chart
            let mut sheet_xml = String::from(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetViews>
    <sheetView workbookViewId="0" showGridLines="1">
      <pane xSplit="1" ySplit="1" topLeftCell="B2" activePane="bottomRight" state="frozen"/>
    </sheetView>
  </sheetViews>
  <sheetFormatPr defaultRowHeight="20" baseColWidth="8"/>
  <cols>
    <col min="1" max="3" width="14" customWidth="1"/>
  </cols>
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row>
"#,
            );
            for r in 2..=35 {
                let f_tag = if r == 2 {
                    r#"<f t="shared" ref="C2:C35" si="0">B2*2</f>"#.to_string()
                } else {
                    r#"<f t="shared" si="0"/>"#.to_string()
                };
                // Note: NO `<v>` tag on C2..C35 — testing missing cache NEVER defaults to 0.0!
                sheet_xml.push_str(&format!(
                    r#"    <row r="{r}" ht="30" customHeight="1"><c r="A{r}" t="inlineStr"><is><t>Item {r}</t></is></c><c r="B{r}" s="1"><v>{val}</v></c><c r="C{r}" s="1">{f_tag}</c></row>
"#,
                    val = r * 10
                ));
            }
            sheet_xml.push_str(
                r#"  </sheetData>
  <pageMargins left="0.5" right="0.5" top="0.5" bottom="0.5" header="0.3" footer="0.3"/>
  <pageSetup paperSize="9" orientation="portrait" scale="100" pageOrder="downThenOver"/>
  <printOptions gridLines="1" horizontalCentered="1"/>
  <rowBreaks count="1" manualBreakCount="1"><brk id="15" max="16383" man="1"/></rowBreaks>
  <headerFooter><oddHeader>&amp;C&amp;A</oddHeader><oddFooter>&amp;RPage &amp;P of &amp;N</oddFooter></headerFooter>
  <drawing r:id="rIdChart"/>
</worksheet>"#,
            );

            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(sheet_xml.as_bytes()).unwrap();

            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdChart" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/drawing1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
          xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <xdr:twoCellAnchor>
    <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
    <xdr:to><xdr:col>3</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>10</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
    <xdr:graphicFrame>
      <xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="SalesChart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
      <a:graphic><a:graphicData><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId1"/></a:graphicData></a:graphic>
    </xdr:graphicFrame>
  </xdr:twoCellAnchor>
</xdr:wsDr>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/_rels/drawing1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/charts/chart1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart>
    <c:plotArea>
      <c:barChart>
        <c:barDir val="col"/>
        <c:ser>
          <c:tx><c:v>Revenue</c:v></c:tx>
          <c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat>
          <c:val><c:numRef><c:numCache><c:pt idx="0"><c:v>100</c:v></c:pt><c:pt idx="1"><c:v>250</c:v></c:pt></c:numCache></c:numRef></c:val>
        </c:ser>
      </c:barChart>
    </c:plotArea>
  </c:chart>
</c:chartSpace>"#,
            )
            .unwrap();

            zip.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn test_end_to_end_streaming_parse_print_and_freeze_viewport() {
        let xlsx_bytes = build_sample_xlsx_zip();
        let mut wb = parse_xlsx_bytes(&xlsx_bytes).unwrap();
        assert_eq!(wb.sheets.len(), 1);

        // Before evaluation: C2 has formula "B2*2", cached_value MUST be None (never 0.0!)
        let c2_before = wb.sheets[0].cells.get(1, 2).unwrap();
        assert_eq!(c2_before.formula.as_ref().unwrap().expr, "B2*2");
        assert!(c2_before.formula.as_ref().unwrap().cached_value.is_none());

        // Shared formula slave C5 was shifted to "B5*2"
        let c5_before = wb.sheets[0].cells.get(4, 2).unwrap();
        assert_eq!(c5_before.formula.as_ref().unwrap().expr, "B5*2");
        assert!(c5_before.formula.as_ref().unwrap().cached_value.is_none());

        // Evaluate missing caches
        evaluate_workbook(&mut wb, false);
        let c2_after = wb.sheets[0].cells.get(1, 2).unwrap();
        assert_eq!(
            c2_after.formula.as_ref().unwrap().evaluated_value,
            Some(CellRawValue::Number(40.0))
        );
        assert_eq!(c2_after.display_text, "40.00");

        let c35_after = wb.sheets[0].cells.get(34, 2).unwrap();
        assert_eq!(
            c35_after.formula.as_ref().unwrap().evaluated_value,
            Some(CellRawValue::Number(700.0))
        );
        assert_eq!(c35_after.display_text, "700.00");

        // Print pagination (manual break at row 15 + auto break => at least 2 pages, chart embedded)
        let mut fonts = FontManager::new();
        let layout_res = layout_workbook_print(&wb, &mut fonts);
        assert!(layout_res.scene.page_count >= 2);
        assert_eq!(layout_res.sheets_meta.len(), 1);
        let meta = &layout_res.sheets_meta[0];
        assert!(meta.row_page_breaks.contains(&15));
        assert_eq!(meta.chart_bounds_pt.len(), 1);
        assert!(meta.chart_bounds_pt[0][2] > 50.0);
        let json = layout_res.sheets_meta_json().unwrap();
        assert!(json.contains("\"Report\""));

        // 4-Quadrant Freeze Pane viewport (xSplit=1, ySplit=1)
        let vp = layout_viewport(&wb, 0, 50.0, 120.0, 600.0, 400.0, &mut fonts);
        let has_v_divider = vp.cmds.iter().any(
            |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "freeze_divider_v"),
        );
        let has_h_divider = vp.cmds.iter().any(
            |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "freeze_divider_h"),
        );
        assert!(has_v_divider && has_h_divider);
    }

    #[test]
    fn test_numeric_hash_overflow_and_text_overflow() {
        let mut wb = make_wb_with_sheet("Overflow");
        {
            let ws = &mut wb.sheets[0];
            // Very narrow column A (width 2) and normal B, C; C1 occupied to stop overflow
            ws.cols.push(ColDef {
                min: 0,
                max: 0,
                width: Some(2.0),
                hidden: false,
                custom_width: true,
                style: None,
            });
            set_num(ws, 0, 0, 123456789.0);
            set_str(ws, 1, 0, "Long text overflowing into B2");
            set_str(ws, 1, 2, "Stopper");
        }

        let mut fonts = FontManager::new();
        let grid = SheetGridLayout::build(&wb, 0, &ColumnWidthConfig::screen_96(), &mut fonts);
        let st = ResolvedCellStyle::default();

        // A1 numeric overflow -> "###..."
        let r_a1 = grid.cell_rect_pt(CellCoord::new(0, 0));
        let l_a1 = layout_cell_text(
            "123456789",
            &CellRawValue::Number(123456789.0),
            true,
            &st,
            CellCoord::new(0, 0),
            r_a1,
            &grid,
            &wb.sheets[0],
            &mut fonts,
        );
        assert!(l_a1.overflowed_hash);
        assert!(l_a1.lines[0].text.chars().all(|c| c == '#'));

        // A2 text overflow expands clip across empty B2, stops before occupied C2
        let r_a2 = grid.cell_rect_pt(CellCoord::new(1, 0));
        let l_a2 = layout_cell_text(
            "Long text overflowing into B2",
            &CellRawValue::InlineString("Long text overflowing into B2".into()),
            false,
            &st,
            CellCoord::new(1, 0),
            r_a2,
            &grid,
            &wb.sheets[0],
            &mut fonts,
        );
        let max_expected = grid.col_index.offset_of(2);
        assert!(l_a2.clip_w_pt > r_a2[2]);
        assert!(l_a2.clip_x_pt + l_a2.clip_w_pt <= max_expected + 1e-6);
    }

    #[test]
    fn test_column_width_calibration_and_autofit_cap() {
        let mut fonts = FontManager::new();
        let cfg96 = ColumnWidthConfig::screen_96();
        let cfg144 = ColumnWidthConfig::screen_144();

        let mdw96 = compute_mdw_px("Calibri", 11.0, cfg96.dpi, &mut fonts);
        let mdw144 = compute_mdw_px("Calibri", 11.0, cfg144.dpi, &mut fonts);
        assert!(mdw96 >= 1.0);
        assert!(mdw144 >= mdw96);

        let w96 = xml_col_width_to_pt(10.0, mdw96, &cfg96);
        let w144 = xml_col_width_to_pt(10.0, mdw144, &cfg144);
        assert!(w96 > 20.0 && w144 > 20.0);

        // AutoFit with rotated text and huge text capped at 409.5 pt
        let mut rot_style = ResolvedCellStyle::default();
        rot_style.alignment.text_rotation = 45;
        let rot_h = compute_autofit_row_height_pt(
            "Rotated Header Text",
            None,
            &rot_style,
            80.0,
            &mut fonts,
        );
        assert!(rot_h > 20.0 && rot_h <= MAX_ROW_HEIGHT_PT);

        let mut wrap_style = ResolvedCellStyle::default();
        wrap_style.alignment.wrap_text = true;
        let huge_text = "Line\n".repeat(200);
        let capped_h =
            compute_autofit_row_height_pt(&huge_text, None, &wrap_style, 40.0, &mut fonts);
        assert!((capped_h - MAX_ROW_HEIGHT_PT).abs() < 1e-6);
    }

    #[test]
    fn test_print_pagination_fit_to_width_and_page_order() {
        let mut wb = make_wb_with_sheet("Wide");
        {
            let ws = &mut wb.sheets[0];
            for r in 0..45u32 {
                for c in 0..16u32 {
                    set_num(ws, r, c, f64::from(r * 100 + c));
                }
            }
            ws.page_setup.paper_size = 9; // A4 595.25 x 841.85
            ws.page_setup.orientation = PageOrientation::Portrait;
            ws.page_setup.page_order = PageOrder::OverThenDown;
        }

        let mut fonts = FontManager::new();
        let res_multi = layout_workbook_print(&wb, &mut fonts);
        assert!(!res_multi.sheets_meta[0].col_page_breaks.is_empty());
        assert!(res_multi.scene.page_count >= 2);
        let (a4_w, a4_h) = paper_size_pt(9, PageOrientation::Portrait);
        assert!((a4_w - 595.25).abs() < 1e-6);
        assert!((a4_h - 841.85).abs() < 1e-6);

        // Enable fitToWidth = 1 -> all columns fit horizontally on 1 column band!
        wb.sheets[0].page_setup.fit_to_page = true;
        wb.sheets[0].page_setup.fit_to_width = Some(1);
        wb.sheets[0].page_setup.fit_to_height = Some(0);
        let res_fit = layout_workbook_print(&wb, &mut fonts);
        assert!(res_fit.sheets_meta[0].scale < 1.0);
        assert!(res_fit.sheets_meta[0].col_page_breaks.is_empty());
    }

    // ------------------------------------------------------------------------
    // 7. M3.3: 1M-Row SoA Compact Storage + Cached DimensionIndex < 1 ms Jump
    // ------------------------------------------------------------------------
    #[test]
    fn test_compact_soa_one_million_rows_and_cached_viewport_jump() {
        let mut wb = make_wb_with_sheet("BigData");
        wb.shared_strings.push(SharedStringItem {
            plain: "Alpha".to_string(),
            rich: None,
        });
        {
            let ws = &mut wb.sheets[0];
            // Populate 1,000,000 rows x 2 cols = 2,000,000 plain cells in compact SoA chunks
            // (and verify ~19 bytes/cell -> < 50 MB for 2M cells, i.e., ~95 MB for 5M cells)
            for r in 0..1_000_000u32 {
                ws.cells
                    .insert_compact(r, 0, 0, CellRawValue::Number(f64::from(r)));
                ws.cells
                    .insert_compact(r, 1, 0, CellRawValue::SharedString(0));
            }
            ws.cells.finalize_compact();
            assert_eq!(ws.cells.len(), 2_000_000);
            assert_eq!(ws.cells.compact_len(), 2_000_000);
            assert_eq!(ws.cells.max_row(), 999_999);
            assert_eq!(ws.cells.max_col(), 1);

            let bytes = ws.cells.compact_heap_bytes();
            let bytes_per_cell = (bytes as f64) / 2_000_000.0;
            assert!(
                bytes_per_cell <= 22.0,
                "Expected <= 22 B/cell in SoA compact chunks, got {bytes_per_cell:.2} B/cell ({bytes} bytes)"
            );
            // Spot-check O(log N) lookup
            let mid = ws.cells.get_val_fast(500_000, 0).unwrap();
            assert_eq!(mid.effective_value(), &CellRawValue::Number(500_000.0));
            let last = ws.cells.get_val_fast(999_999, 1).unwrap();
            assert_eq!(last.effective_value(), &CellRawValue::SharedString(0));
        }

        let mut fonts = FontManager::new();
        // First viewport call builds and caches the 1M-row Fenwick DimensionIndex
        let vp0 = layout_viewport_cached(&mut wb, 0, 0.0, 0.0, 800.0, 400.0, &mut fonts);
        assert!(!vp0.cmds.is_empty());
        assert!(wb.sheets[0].cached_grid_layout().is_some());

        // Subsequent random jump to row ~500,000 MUST reuse cached DimensionIndex in < 1 ms!
        let t0 = std::time::Instant::now();
        let vp_jump = layout_viewport(&wb, 0, 0.0, 7_500_000.0, 800.0, 400.0, &mut fonts);
        let jump_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(!vp_jump.cmds.is_empty());
        // Verify lazy display formatting rendered text around row 500,000
        let has_500k_text = vp_jump.cmds.iter().any(|c| {
            matches!(c, SceneCmd::DrawText(t) if t.text.starts_with("5000") || t.text == "Alpha")
        });
        assert!(has_500k_text);
        assert!(
            jump_ms < 25.0,
            "Cached random jump took {jump_ms:.2} ms (expected sub-ms in release / <25ms debug)"
        );
    }

    // ------------------------------------------------------------------------
    // 8. M3.4 P0: Dynamic Default Row Height + 12pt Indent Calibration
    // ------------------------------------------------------------------------
    #[test]
    fn test_dynamic_default_row_height_and_indent_calibration() {
        let mut wb = make_wb_with_sheet("ZhSheet");
        wb.styles.fonts.push(FontDef {
            name: "SimSun".to_string(),
            size_pt: 11.0,
            ..FontDef::default()
        });
        assert!((compute_default_row_height_pt(&wb, &wb.sheets[0]) - 14.0).abs() < 1e-6);

        // Chinese name "宋体" 11pt -> 14.0 pt
        wb.styles.fonts[0].name = "宋体".to_string();
        assert!((compute_default_row_height_pt(&wb, &wb.sheets[0]) - 14.0).abs() < 1e-6);

        // Theme minor Calibri 11pt -> 14.0 pt; explicit Calibri 11pt -> 14.5 pt
        wb.styles.fonts[0].name = "Calibri".to_string();
        wb.styles.fonts[0].scheme = Some("minor".to_string());
        assert!((compute_default_row_height_pt(&wb, &wb.sheets[0]) - 14.0).abs() < 1e-6);
        wb.styles.fonts[0].scheme = None;
        assert!((compute_default_row_height_pt(&wb, &wb.sheets[0]) - 14.5).abs() < 1e-6);

        // Scaled non-default font size (24pt SimSun -> 31.0 pt)
        wb.styles.fonts[0].name = "宋体".to_string();
        wb.styles.fonts[0].size_pt = 24.0;
        let h24 = compute_default_row_height_pt(&wb, &wb.sheets[0]);
        assert!((h24 - 31.0).abs() < 1e-6, "got {h24}");

        // Explicit customHeight=true overrides dynamic calculation
        wb.sheets[0].format_pr.default_row_height = 18.5;
        wb.sheets[0].format_pr.custom_height = true;
        assert!((compute_default_row_height_pt(&wb, &wb.sheets[0]) - 18.5).abs() < 1e-6);

        // Verify 12.0 pt per indent level
        wb.sheets[0].format_pr.custom_height = false;
        wb.sheets[0].format_pr.default_row_height = 15.0;
        let mut fonts = FontManager::new();
        let grid = SheetGridLayout::build(&wb, 0, &ColumnWidthConfig::screen_96(), &mut fonts);
        let rect = [0.0, 0.0, 200.0, 20.0];
        let mut st0 = ResolvedCellStyle::default();
        st0.alignment.horizontal = HorizontalAlign::Left;
        let mut st2 = st0.clone();
        st2.alignment.indent = 2;
        let l0 = layout_cell_text(
            "Hello",
            &CellRawValue::InlineString("Hello".into()),
            false,
            &st0,
            CellCoord::new(0, 0),
            rect,
            &grid,
            &wb.sheets[0],
            &mut fonts,
        );
        let l2 = layout_cell_text(
            "Hello",
            &CellRawValue::InlineString("Hello".into()),
            false,
            &st2,
            CellCoord::new(0, 0),
            rect,
            &grid,
            &wb.sheets[0],
            &mut fonts,
        );
        assert!(
            ((l2.lines[0].x_pt - l0.lines[0].x_pt) - 24.0).abs() < 1e-6,
            "Expected 2 * 12.0 = 24.0 pt indent shift"
        );
    }

    // ------------------------------------------------------------------------
    // 9. M3.4: Office DISPIMG, Structured Table, PivotTable, Comments & Multi-Sheet Rayon
    // ------------------------------------------------------------------------
    #[test]
    fn test_dispimg_tables_pivots_comments_and_parallel_parse() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Main" sheetId="1" r:id="rId1"/>
    <sheet name="PivotSheet" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/styles.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="SimSun"/></font></fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs>
</styleSheet>"#,
            )
            .unwrap();

            // Office cellimages.xml + rels + fake PNG media
            zip.start_file("xl/cellimages.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<etc:cellImages xmlns:etc="http://www.wps.cn/officeDocument/2017/etCustomData"
                xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
                xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <etc:cellImage>
    <xdr:pic>
      <xdr:nvPicPr><xdr:cNvPr id="1" name="ID_ABC12345"/><xdr:cNvPicPr/></xdr:nvPicPr>
      <xdr:blipFill><a:blip r:embed="rIdImg1"/></xdr:blipFill>
    </xdr:pic>
  </etc:cellImage>
</etc:cellImages>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/cellimages.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/disp1.png"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/media/disp1.png", opts).unwrap();
            zip.write_all(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
                .unwrap();

            // Sheet1: DISPIMG cell, structured table, hidden AutoFilter row, comment
            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Name</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Photo</t></is></c>
    </row>
    <row r="2" ht="40" customHeight="1">
      <c r="A2" t="inlineStr"><is><t>Alice</t></is></c>
      <c r="B2" t="str"><f>_xlfn.DISPIMG("ID_ABC12345",1)</f><v></v></c>
    </row>
    <row r="3" hidden="1">
      <c r="A3" t="inlineStr"><is><t>HiddenFilteredRow</t></is></c>
      <c r="B3"><v>999</v></c>
    </row>
    <row r="4">
      <c r="A4" t="inlineStr"><is><t>Total</t></is></c>
      <c r="B4"><v>1</v></c>
    </row>
  </sheetData>
  <autoFilter ref="A1:B4"/>
  <tableParts count="1"><tablePart r:id="rIdTbl1"/></tableParts>
</worksheet>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdTbl1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
  <Relationship Id="rIdCmt1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/tables/table1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
       id="1" name="Roster" displayName="Roster" ref="A1:B4" headerRowCount="1" totalsRowCount="1">
  <tableColumns count="2">
    <tableColumn id="1" name="Name"/>
    <tableColumn id="2" name="Photo"/>
  </tableColumns>
  <tableStyleInfo name="TableStyleMedium2" showRowStripes="1" showColumnStripes="0"/>
</table>"#,
            )
            .unwrap();

            zip.start_file("xl/comments1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <commentList>
    <comment ref="A2" authorId="0">
      <text><r><t>Verified employee photo</t></r></text>
    </comment>
  </commentList>
</comments>"#,
            )
            .unwrap();

            // Sheet2: PivotTable cached view
            zip.start_file("xl/worksheets/sheet2.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Sum</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>East</t></is></c><c r="B2"><v>500</v></c></row>
    <row r="3"><c r="A3" t="inlineStr"><is><t>West</t></is></c><c r="B3"><v>700</v></c></row>
    <row r="4"><c r="A4" t="inlineStr"><is><t>Grand Total</t></is></c><c r="B4"><v>1200</v></c></row>
  </sheetData>
</worksheet>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/_rels/sheet2.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdPt1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/pivotTables/pivotTable1.xml", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="SalesPivot" cacheId="1">
  <location ref="A1:B4" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/>
  <pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="1"/>
</pivotTableDefinition>"#,
            )
            .unwrap();

            zip.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&buf.into_inner()).unwrap();
        assert_eq!(wb.sheets.len(), 2);
        assert_eq!(wb.sheets[0].name, "Main");
        assert_eq!(wb.sheets[1].name, "PivotSheet");

        // Verify Office DISPIMG parsed
        assert_eq!(
            wb.disp_images.get("ID_ABC12345").map(String::as_str),
            Some("xl/media/disp1.png")
        );
        assert!(wb.media.contains_key("xl/media/disp1.png"));

        // Verify structured table parsed
        assert_eq!(wb.sheets[0].tables.len(), 1);
        assert_eq!(wb.sheets[0].tables[0].name, "Roster");
        assert_eq!(wb.sheets[0].tables[0].columns, vec!["Name", "Photo"]);

        // Verify comment parsed
        assert_eq!(
            wb.sheets[0].comments.get(&(1, 0)).map(String::as_str),
            Some("Verified employee photo")
        );

        // Verify PivotTable parsed
        assert_eq!(wb.sheets[1].pivot_tables.len(), 1);
        assert_eq!(wb.sheets[1].pivot_tables[0].name, "SalesPivot");
        assert!(wb.sheets[1].pivot_tables[0].show_col_headers);
        assert!(wb.sheets[1].pivot_tables[0].show_row_stripes);

        // Verify Table header & PivotTable header/grand-total styling
        let tbl_hdr = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(0, 0), 0);
        assert!(tbl_hdr.bold);
        assert!(!matches!(tbl_hdr.fill, FillStyle::None));
        let pt_total = resolve_cell_style(&wb, &wb.sheets[1], CellCoord::new(3, 1), 0);
        assert!(pt_total.bold);
        assert_eq!(pt_total.border.bottom.style, BorderStyleKind::Double);

        // Compile print scene and verify:
        // (1) DrawImage emitted for DISPIMG("ID_ABC12345")
        // (2) Red comment indicator triangle emitted on A2
        // (3) Hidden AutoFilter row 3 has height 0.0 and "HiddenFilteredRow" is NOT rendered!
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let p0_cmds = &res.scene.pages[0].cmds;
        assert!(p0_cmds.iter().any(
            |c| matches!(c, SceneCmd::DrawImage { media_key, .. } if media_key == "xl/media/disp1.png")
        ));
        assert!(p0_cmds.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { tag: Some(t), fill: FillStyle::Solid(col), .. }
                if t == "comment_indicator" && *col == Rgba::rgb(0xFF, 0x00, 0x00)
        )));
        assert!(
            !p0_cmds.iter().any(
                |c| matches!(c, SceneCmd::DrawText(t) if t.text.contains("HiddenFilteredRow"))
            )
        );
        assert!((res.sheets_meta[0].row_heights_pt[2] - 0.0).abs() < 1e-6);
    }

    // ------------------------------------------------------------------------
    // 10. M3.4: Vector CF IconSet, Mixed-Sign DataBar, ColorScale & Drawing Bounds Clip
    // ------------------------------------------------------------------------
    #[test]
    fn test_cf_vector_icons_databar_colorscale_and_drawing_print_bounds() {
        let mut wb = make_wb_with_sheet("VisualCF");
        {
            let ws = &mut wb.sheets[0];
            // Column A: IconSet (3Arrows, 3TrafficLights1, 3Flags, 3Symbols, 4Rating, 5Quarters)
            let icon_sets = [
                "3Arrows",
                "3TrafficLights1",
                "3Flags",
                "3Symbols",
                "4Rating",
                "5Quarters",
            ];
            for (c, set_name) in icon_sets.iter().enumerate() {
                set_num(ws, 0, c as u32, 10.0);
                set_num(ws, 1, c as u32, 50.0);
                set_num(ws, 2, c as u32, 90.0);
                ws.conditional_formatting.push(ConditionalFormatting {
                    sqref: vec![CellRange::new(
                        CellCoord::new(0, c as u32),
                        CellCoord::new(2, c as u32),
                    )],
                    rules: vec![CfRule {
                        rule_type: CfRuleType::IconSet {
                            icon_set: (*set_name).to_string(),
                            show_value: true,
                            reverse: false,
                            points: vec![
                                CfvoSpec {
                                    kind: "percent".to_string(),
                                    val: Some("0".to_string()),
                                },
                                CfvoSpec {
                                    kind: "percent".to_string(),
                                    val: Some("33".to_string()),
                                },
                                CfvoSpec {
                                    kind: "percent".to_string(),
                                    val: Some("67".to_string()),
                                },
                            ],
                        },
                        priority: 1,
                        stop_if_true: false,
                        dxf_id: None,
                    }],
                });
            }

            // Column G (col 6): Mixed-sign DataBar (-50..100)
            set_num(ws, 0, 6, -50.0);
            set_num(ws, 1, 6, 100.0);
            ws.conditional_formatting.push(ConditionalFormatting {
                sqref: vec![CellRange::new(CellCoord::new(0, 6), CellCoord::new(1, 6))],
                rules: vec![CfRule {
                    rule_type: CfRuleType::DataBar {
                        color: Some(ColorSpec {
                            rgb: Some(Rgba::rgb(0x44, 0x72, 0xC4)),
                            ..ColorSpec::default()
                        }),
                        points: vec![
                            CfvoSpec {
                                kind: "min".to_string(),
                                val: None,
                            },
                            CfvoSpec {
                                kind: "max".to_string(),
                                val: None,
                            },
                        ],
                        show_value: true,
                    },
                    priority: 2,
                    stop_if_true: false,
                    dxf_id: None,
                }],
            });

            // Column H (col 7): 3-color ColorScale
            set_num(ws, 0, 7, 0.0);
            set_num(ws, 1, 7, 50.0);
            set_num(ws, 2, 7, 100.0);
            ws.conditional_formatting.push(ConditionalFormatting {
                sqref: vec![CellRange::new(CellCoord::new(0, 7), CellCoord::new(2, 7))],
                rules: vec![CfRule {
                    rule_type: CfRuleType::ColorScale {
                        points: vec![
                            CfvoSpec {
                                kind: "min".to_string(),
                                val: None,
                            },
                            CfvoSpec {
                                kind: "percentile".to_string(),
                                val: Some("50".to_string()),
                            },
                            CfvoSpec {
                                kind: "max".to_string(),
                                val: None,
                            },
                        ],
                        colors: vec![
                            ColorSpec {
                                rgb: Some(Rgba::rgb(0xF8, 0x69, 0x6B)),
                                ..ColorSpec::default()
                            },
                            ColorSpec {
                                rgb: Some(Rgba::rgb(0xFF, 0xEB, 0x84)),
                                ..ColorSpec::default()
                            },
                            ColorSpec {
                                rgb: Some(Rgba::rgb(0x63, 0xBE, 0x7B)),
                                ..ColorSpec::default()
                            },
                        ],
                    },
                    priority: 3,
                    stop_if_true: false,
                    dxf_id: None,
                }],
            });

            // Wide OneCellAnchor shape extending far beyond populated cells (col 8 + 700 pt wide)
            ws.drawings.push(DrawingObject {
                anchor: DrawingAnchor::OneCell {
                    from_col: 8,
                    from_col_off_emu: 0,
                    from_row: 0,
                    from_row_off_emu: 0,
                    cx_emu: 700 * 12_700,
                    cy_emu: 120 * 12_700,
                },
                kind: DrawingObjectKind::Shape {
                    name: "WideBanner".to_string(),
                    text: Some("Wide Banner".to_string()),
                    fill: Some(Rgba::rgb(0xEE, 0xF2, 0xFF)),
                    stroke: Some(Rgba::rgb(0x44, 0x72, 0xC4)),
                    prst_geom: None,
                    av_guides: Vec::new(),
                    stroke_width_pt: 0.75,
                    head_end: None,
                    tail_end: None,
                    rot_deg: 0.0,
                    flip_h: false,
                    flip_v: false,
                },
            });
        }

        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        // Drawing physical bounds expanded print area past column 15 -> multi-page horizontal pagination
        assert!(res.sheets_meta[0].used_cols > 15);
        assert!(res.scene.page_count >= 2);

        let p0_cmds = &res.scene.pages[0].cmds;
        let icon_count = p0_cmds
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    SceneCmd::FillPath { tag: Some(t), .. }
                        | SceneCmd::StrokePath { tag: Some(t), .. }
                        if t == "cf_iconset"
                )
            })
            .count();
        assert!(
            icon_count >= 18,
            "Expected vector IconSet commands for all 6 icon sets, got {icon_count}"
        );
        assert!(
            p0_cmds
                .iter()
                .any(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "cf_databar"))
        );
        assert!(p0_cmds.iter().any(
            |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "cf_databar_border")
        ));
        assert!(p0_cmds.iter().any(
            |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "cf_databar_axis")
        ));
        // Verify ColorScale produced interpolated solid cell fills
        let mut mid_cs = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(1, 7), 0);
        apply_conditional_formatting(&wb, 0, CellCoord::new(1, 7), &mut mid_cs);
        assert!(matches!(
            mid_cs.fill,
            FillStyle::Solid(c) if c == Rgba::rgb(0xFF, 0xEB, 0x84)
        ));
        // Verify PushClipRect/PopClip are balanced on every page
        for pg in &res.scene.pages {
            let pushes = pg
                .cmds
                .iter()
                .filter(|c| matches!(c, SceneCmd::PushClipRect { .. }))
                .count();
            let pops = pg
                .cmds
                .iter()
                .filter(|c| matches!(c, SceneCmd::PopClip))
                .count();
            assert_eq!(
                pushes, pops,
                "Unbalanced PushClipRect/PopClip on {}",
                pg.name
            );
        }
    }

    #[test]
    fn test_general_ref_entities_iterative_calc_and_ooxml_rgb() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            z.start_file("xl/workbook.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="S1" sheetId="1" r:id="rId1"/></sheets>
  <calcPr iterate="1" iterateCount="5" iterateDelta="0.001"/>
</workbook>"#,
            )
            .unwrap();

            z.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#,
            )
            .unwrap();

            z.start_file("xl/styles.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Calibri"/><scheme val="minor"/></font></fonts>
  <fills count="3"><fill><patternFill/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="00D9E1F2"/></patternFill></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="0" fillId="2" borderId="0" xfId="0"/></cellXfs>
</styleSheet>"#,
            )
            .unwrap();

            z.start_file("xl/sharedStrings.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="1" uniqueCount="1">
  <si><t>&#23435;&#20307;8pt&amp;&gt;&lt;</t></si>
</sst>"#,
            )
            .unwrap();

            z.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetFormatPr baseColWidth="8" defaultRowHeight="15"/>
  <sheetData>
    <row r="1">
      <c r="A1" s="1" t="s"><v>0</v></c>
      <c r="B1" t="inlineStr"><is><t>&#x5B8B;&#x4F53;8pt&#x884C;&#x9AD8;</t></is></c>
      <c r="C1"><f>&quot;A&quot;&amp;&quot;B&quot;&amp;12</f></c>
      <c r="D1"><f>10&gt;5</f></c>
    </row>
    <row r="2">
      <c r="A2"><f>B2+1</f></c>
      <c r="B2"><f>A2+1</f></c>
      <c r="C2"><v>10</v></c>
      <c r="D2"><f>_xlfn._xlws.FILTER(C2:C4,C2:C4&gt;20)</f></c>
    </row>
    <row r="3"><c r="C3"><v>30</v></c></row>
    <row r="4"><c r="C4"><v>50</v></c></row>
  </sheetData>
</worksheet>"#,
            )
            .unwrap();
            z.finish().unwrap();
        }

        let bytes = cursor.into_inner();
        let mut wb = parse_xlsx_bytes(&bytes).unwrap();
        assert!(wb.calc_iterate);
        assert_eq!(wb.calc_iterate_count, 5);
        assert_eq!(wb.shared_strings[0].plain, "宋体8pt&><");
        assert_eq!(
            wb.sheets[0].cells.get(0, 1).unwrap().display_text,
            "宋体8pt行高"
        );

        // Verify openpyxl `00D9E1F2` fill is parsed as opaque RGB
        let st = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(0, 0), 1);
        assert!(matches!(
            st.fill,
            FillStyle::Solid(c) if c == Rgba::rgb(0xD9, 0xE1, 0xF2)
        ));

        evaluate_workbook(&mut wb, true);
        assert_eq!(wb.sheets[0].cells.get(0, 2).unwrap().display_text, "AB12");
        assert_eq!(wb.sheets[0].cells.get(0, 3).unwrap().display_text, "TRUE");
        assert_eq!(wb.sheets[0].cells.get(1, 0).unwrap().display_text, "9");
        assert_eq!(wb.sheets[0].cells.get(1, 1).unwrap().display_text, "10");
        assert_eq!(wb.sheets[0].cells.get(1, 3).unwrap().display_text, "30");
    }

    #[test]
    fn sparkline_groups_parse_and_emit_line_column_stacked() {
        use std::io::Write;

        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            z.start_file("[Content_Types].xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#,
            )
            .unwrap();

            z.start_file("_rels/.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
            )
            .unwrap();

            z.start_file("xl/workbook.xml", opts).unwrap();
            z.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="财务趋势表" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#
                    .as_bytes(),
            )
            .unwrap();

            z.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            z.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            z.write_all(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main">
  <sheetFormatPr baseColWidth="10" defaultRowHeight="20"/>
  <sheetData>
    <row r="1">
      <c r="A1"><v>10</v></c><c r="B1"><v>25</v></c><c r="C1"><v>15</v></c><c r="D1"><v>40</v></c>
    </row>
    <row r="2">
      <c r="A2"><v>90</v></c><c r="B2"><v>-40</v></c><c r="C2"><v>150</v></c><c r="D2"><v>110</v></c>
    </row>
    <row r="3">
      <c r="A3"><v>120</v></c><c r="B3"><v>-80</v></c><c r="C3"><v>0</v></c><c r="D3"><v>190</v></c>
    </row>
  </sheetData>
  <extLst>
    <ext uri="{05C60535-1F16-4fd2-B633-F4F36F0B64E0}">
      <x14:sparklineGroups>
        <x14:sparklineGroup type="line" displayEmptyCellsAs="gap" lineWeight="1.5" markers="1" high="1" displayXAxis="1">
          <x14:colorSeries rgb="FF1F497D"/>
          <x14:colorMarkers rgb="FFC00000"/>
          <x14:colorHigh rgb="FF00B050"/>
          <x14:colorAxis rgb="FF404040"/>
          <x14:sparklines>
            <x14:sparkline><xm:f>财务趋势表!A1:D1</xm:f><xm:sqref>F1</xm:sqref></x14:sparkline>
          </x14:sparklines>
        </x14:sparklineGroup>
        <x14:sparklineGroup type="column" high="1" negative="1" displayXAxis="1">
          <x14:colorSeries rgb="FF4F81BD"/>
          <x14:colorHigh rgb="FF00B050"/>
          <x14:colorNegative rgb="FFFF0000"/>
          <x14:sparklines>
            <x14:sparkline><xm:f>A2:D2</xm:f><xm:sqref>F2</xm:sqref></x14:sparkline>
          </x14:sparklines>
        </x14:sparklineGroup>
        <x14:sparklineGroup type="stacked">
          <x14:colorSeries rgb="FF0070C0"/>
          <x14:colorNegative rgb="FFFF0000"/>
          <x14:sparklines>
            <x14:sparkline><xm:f>'财务趋势表'!$A$3:$D$3</xm:f><xm:sqref>F3</xm:sqref></x14:sparkline>
          </x14:sparklines>
        </x14:sparklineGroup>
      </x14:sparklineGroups>
    </ext>
  </extLst>
</worksheet>"#
                    .as_bytes(),
            )
            .unwrap();
            z.finish().unwrap();
        }

        let bytes = cursor.into_inner();
        let wb = parse_xlsx_bytes(&bytes).unwrap();
        let ws = &wb.sheets[0];
        assert_eq!(ws.sparkline_groups.len(), 3);

        // Group 0: Line
        let g0 = &ws.sparkline_groups[0];
        assert_eq!(g0.kind, SparklineKind::Line);
        assert!((g0.line_weight_pt - 1.5).abs() < 1e-6);
        assert!(g0.markers);
        assert!(g0.high_point);
        assert!(g0.display_x_axis);
        assert_eq!(
            g0.color_series.as_ref().and_then(|c| c.rgb),
            Some(Rgba::rgb(0x1F, 0x49, 0x7D))
        );
        assert_eq!(g0.sparklines.len(), 1);
        assert_eq!(g0.sparklines[0].formula_range, "财务趋势表!A1:D1");
        assert_eq!(g0.sparklines[0].target_cell, CellCoord::new(0, 5)); // F1

        // Group 1: Column
        let g1 = &ws.sparkline_groups[1];
        assert_eq!(g1.kind, SparklineKind::Column);
        assert!(g1.high_point);
        assert!(g1.negative_points);
        assert_eq!(g1.sparklines[0].target_cell, CellCoord::new(1, 5)); // F2

        // Group 2: Stacked (Win/Loss)
        let g2 = &ws.sparkline_groups[2];
        assert_eq!(g2.kind, SparklineKind::Stacked);
        assert_eq!(g2.sparklines[0].target_cell, CellCoord::new(2, 5)); // F3

        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        // Target column F (col index 5) was outside sheetData A..D; used_cols must cover it.
        assert!(res.sheets_meta[0].used_cols >= 6);
        assert!(!res.scene.pages.is_empty());

        let all_cmds: Vec<&SceneCmd> = res.scene.pages.iter().flat_map(|p| p.cmds.iter()).collect();

        // Line sparkline: 1 polyline stroke + 4 square markers (1 high green, 3 red)
        let line_strokes: Vec<_> = all_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "sparkline_line"),
            )
            .collect();
        assert_eq!(line_strokes.len(), 1);

        let line_markers: Vec<_> = all_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "sparkline_marker"),
            )
            .collect();
        assert_eq!(line_markers.len(), 4);
        assert!(line_markers.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { fill: FillStyle::Solid(col), .. } if *col == Rgba::rgb(0x00, 0xB0, 0x50)
        )));

        // Column sparkline: 4 bars (1 green high, 1 red negative, 2 blue series) + 1 zero axis
        let col_bars: Vec<_> = all_cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "sparkline_column"),
            )
            .collect();
        assert_eq!(col_bars.len(), 4);
        assert!(col_bars.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { fill: FillStyle::Solid(col), .. } if *col == Rgba::rgb(0x00, 0xB0, 0x50)
        )));
        assert!(col_bars.iter().any(|c| matches!(
            c,
            SceneCmd::FillPath { fill: FillStyle::Solid(col), .. } if *col == Rgba::rgb(0xFF, 0x00, 0x00)
        )));

        // Stacked (Win/Loss) sparkline: 3 non-zero bars (2 positive blue above midline, 1 negative red below midline; 0 skipped)
        let stacked_bars: Vec<_> = all_cmds
            .iter()
            .filter(|c| {
                matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "sparkline_stacked")
            })
            .collect();
        assert_eq!(stacked_bars.len(), 3);
        let pos_y: Vec<f64> = stacked_bars
            .iter()
            .filter_map(|c| match c {
                SceneCmd::FillPath {
                    fill: FillStyle::Solid(col),
                    bbox_pt,
                    ..
                } if *col == Rgba::rgb(0x00, 0x70, 0xC0) => Some(bbox_pt[1]),
                _ => None,
            })
            .collect();
        let neg_y: Vec<f64> = stacked_bars
            .iter()
            .filter_map(|c| match c {
                SceneCmd::FillPath {
                    fill: FillStyle::Solid(col),
                    bbox_pt,
                    ..
                } if *col == Rgba::rgb(0xFF, 0x00, 0x00) => Some(bbox_pt[1]),
                _ => None,
            })
            .collect();
        assert_eq!(pos_y.len(), 2);
        assert_eq!(neg_y.len(), 1);
        // Negative bar starts below positive bar top (at midline)
        assert!(neg_y[0] > pos_y[0]);

        // Also verify viewport compilation emits sparklines
        let vp = layout_viewport(&wb, 0, 0.0, 0.0, 600.0, 300.0, &mut fonts);
        assert!(vp.cmds.iter().any(|c| {
            matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "sparkline_line")
        }));
        assert!(vp.cmds.iter().any(|c| {
            matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "sparkline_column")
        }));
        assert!(vp.cmds.iter().any(|c| {
            matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "sparkline_stacked")
        }));
    }

    #[test]
    fn test_wps_at_dispimg_aspect_fit_and_dxf_bg_solid_fill() {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            z.start_file("[Content_Types].xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
</Types>"#,
            )
            .unwrap();

            z.start_file("_rels/.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
            )
            .unwrap();

            z.start_file("xl/workbook.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
            )
            .unwrap();

            z.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId3" Type="http://www.wps.cn/officeDocument/2017/cellImages" Target="cellimages.xml"/>
</Relationships>"#,
            )
            .unwrap();

            // dxf with fgColor indexed="64" (System Foreground) + bgColor light green #E2EFDA
            z.start_file("xl/styles.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts>
  <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
  <borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
  <cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellXfs>
  <dxfs count="1">
    <dxf><fill><patternFill patternType="solid"><fgColor indexed="64"/><bgColor rgb="FFE2EFDA"/></patternFill></fill></dxf>
  </dxfs>
</styleSheet>"#,
            )
            .unwrap();

            z.start_file("xl/cellimages.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<etc:cellImages xmlns:etc="http://www.wps.cn/officeDocument/2017/etCustomData" xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <etc:cellImage>
    <xdr:pic>
      <xdr:nvPicPr><xdr:cNvPr id="1" name="ID_WPS2025"/><xdr:cNvPicPr/></xdr:nvPicPr>
      <xdr:blipFill><a:blip r:embed="rId1"/></xdr:blipFill>
    </xdr:pic>
  </etc:cellImage>
</etc:cellImages>"#,
            )
            .unwrap();

            z.start_file("xl/_rels/cellimages.xml.rels", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
</Relationships>"#,
            )
            .unwrap();

            // Minimal valid PNG header (24 bytes) declaring a 100x200 portrait image (ratio 0.5)
            let mut png = vec![0u8; 24];
            png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
            png[8..12].copy_from_slice(&13u32.to_be_bytes());
            png[12..16].copy_from_slice(b"IHDR");
            png[16..20].copy_from_slice(&100u32.to_be_bytes());
            png[20..24].copy_from_slice(&200u32.to_be_bytes());
            z.start_file("xl/media/image1.png", opts).unwrap();
            z.write_all(&png).unwrap();

            z.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            z.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols><col min="1" max="2" width="24" customWidth="1"/></cols>
  <sheetData>
    <row r="1" ht="60" customHeight="1">
      <c r="A1" t="str"><f>@_xlfn.DISPIMG("ID_WPS2025",1)</f><v></v></c>
      <c r="B1"><v>99</v></c>
    </row>
  </sheetData>
  <conditionalFormatting sqref="B1">
    <cfRule type="cellIs" dxfId="0" priority="1" operator="greaterThan"><formula>50</formula></cfRule>
  </conditionalFormatting>
</worksheet>"#,
            )
            .unwrap();
            z.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse wps dispimg + dxf");
        assert_eq!(
            extract_dispimg_id(Some("=@_xlfn.DISPIMG(\"ID_WPS2025\",1)"), ""),
            Some("ID_WPS2025")
        );
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;

        // 1. Portrait 100x200 DISPIMG inside a wide cell must preserve aspect ratio (w/h ~ 0.5)
        let img_bb = cmds
            .iter()
            .find_map(|c| match c {
                SceneCmd::DrawImage {
                    bbox_pt, media_key, ..
                } if media_key.ends_with("image1.png") => Some(*bbox_pt),
                _ => None,
            })
            .expect("expected WPS @DISPIMG DrawImage");
        let drawn_w = img_bb[2] - img_bb[0];
        let drawn_h = img_bb[3] - img_bb[1];
        assert!(
            ((drawn_w / drawn_h) - 0.5).abs() < 0.05,
            "expected 0.5 portrait aspect ratio, got {drawn_w}x{drawn_h}"
        );

        // 2. Conditional formatting dxf solid fill with fgColor indexed=64 + bgColor #E2EFDA must NOT render black
        assert!(
            cmds.iter().any(|c| matches!(
                c,
                SceneCmd::FillPath {
                    fill: FillStyle::Solid(col),
                    ..
                } if *col == Rgba::rgb(0xE2, 0xEF, 0xDA)
            )),
            "expected dxf bgColor #E2EFDA instead of black indexed=64"
        );
    }

    #[test]
    fn test_case_insensitive_sheet_rels_resolves_one_cell_anchor_chart() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Charts" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/Sheet1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            // Uppercase Sheet1.xml paired with lowercase sheet1.xml.rels (Windows/Cognos/WPS quirk)
            zip.start_file("xl/worksheets/Sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetData/>
  <drawing r:id="rId1"/>
</worksheet>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/drawing1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
          xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <xdr:oneCellAnchor>
    <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
    <xdr:ext cx="3657600" cy="2743200"/>
    <xdr:graphicFrame>
      <xdr:nvGraphicFramePr><xdr:cNvPr id="1" name="Chart 1"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
      <xdr:xfrm><a:off x="0" y="0"/><a:ext cx="3657600" cy="2743200"/></xdr:xfrm>
      <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
        <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId2"/>
      </a:graphicData></a:graphic>
    </xdr:graphicFrame>
    <xdr:clientData/>
  </xdr:oneCellAnchor>
</xdr:wsDr>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/_rels/drawing1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/charts/chart1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
  <c:chart><c:plotArea><c:barChart><c:barDir val="col"/>
    <c:ser><c:idx val="0"/><c:order val="0"/>
      <c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strLit></c:cat>
      <c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>25</c:v></c:pt></c:numLit></c:val>
    </c:ser>
  </c:barChart></c:plotArea></c:chart>
</c:chartSpace>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse xlsx");
        assert_eq!(wb.sheets.len(), 1);
        assert_eq!(wb.sheets[0].drawings.len(), 1);
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        assert!(!res.scene.pages.is_empty());
        assert!(
            res.scene.pages[0].cmds.iter().any(
                |c| matches!(c, SceneCmd::StrokePath { tag: Some(t), .. } if t == "chart_frame")
            )
        );
    }

    #[test]
    fn test_chartex_funnel_inside_mc_alternate_content_skips_fallback() {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Funnel" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Stage</t></is></c></row></sheetData>
  <drawing r:id="rId1"/>
</worksheet>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/drawing1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
          xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
          xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
          xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
  <mc:AlternateContent>
    <mc:Choice Requires="cx1">
      <xdr:twoCellAnchor>
        <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:to><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>15</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
        <xdr:graphicFrame><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex">
          <cx:chart r:id="rId1"/>
        </a:graphicData></a:graphic></xdr:graphicFrame>
      </xdr:twoCellAnchor>
    </mc:Choice>
    <mc:Fallback>
      <xdr:twoCellAnchor>
        <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
        <xdr:to><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>15</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
        <xdr:sp><xdr:txBody><a:p><a:r><a:t>Unsupported fallback placeholder</a:t></a:r></a:p></xdr:txBody></xdr:sp>
      </xdr:twoCellAnchor>
    </mc:Fallback>
  </mc:AlternateContent>
</xdr:wsDr>"#,
            )
            .unwrap();

            zip.start_file("xl/drawings/_rels/drawing1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="../charts/chartEx1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/charts/chartEx1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
  <cx:chartData><cx:data id="0">
    <cx:strDim type="cat"><cx:lvl ptCount="3"><cx:pt idx="0">Leads</cx:pt><cx:pt idx="1">SQL</cx:pt><cx:pt idx="2">Won</cx:pt></cx:lvl></cx:strDim>
    <cx:numDim type="val"><cx:lvl ptCount="3"><cx:pt idx="0">500</cx:pt><cx:pt idx="1">210</cx:pt><cx:pt idx="2">80</cx:pt></cx:lvl></cx:numDim>
  </cx:data></cx:chartData>
  <cx:chart><cx:plotArea><cx:plotAreaRegion>
    <cx:series layoutId="funnel"><cx:dataId val="0"/></cx:series>
  </cx:plotAreaRegion></cx:plotArea></cx:chart>
</cx:chartSpace>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse xlsx chartEx");
        assert_eq!(
            wb.sheets[0].drawings.len(),
            1,
            "mc:Fallback placeholder must be skipped when mc:Choice ChartEx succeeds"
        );
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let funnel_bars = res.scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_funnel_bar"))
            .count();
        assert_eq!(funnel_bars, 3);
    }

    #[test]
    fn test_xlsx_preset_shape_and_arrow_connector_render() {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Shapes" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .unwrap();
            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )
            .unwrap();
            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Flow</t></is></c></row></sheetData><drawing r:id="rId1"/></worksheet>"#,
            )
            .unwrap();
            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#,
            )
            .unwrap();
            zip.start_file("xl/drawings/drawing1.xml", opts).unwrap();
            zip.write_all(
                br#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
                  <xdr:twoCellAnchor>
                    <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
                    <xdr:to><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
                    <xdr:sp>
                      <xdr:spPr><a:prstGeom prst="rightArrow"/><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:ln w="12700"><a:solidFill><a:srgbClr val="1E293B"/></a:solidFill></a:ln></xdr:spPr>
                      <xdr:txBody><a:p><a:r><a:t>Next</a:t></a:r></a:p></xdr:txBody>
                    </xdr:sp>
                  </xdr:twoCellAnchor>
                  <xdr:twoCellAnchor>
                    <xdr:from><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
                    <xdr:to><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>3</xdr:row><xdr:rowOff>127000</xdr:rowOff></xdr:to>
                    <xdr:cxnSp>
                      <xdr:spPr><a:prstGeom prst="straightConnector1"/><a:ln w="19050"><a:solidFill><a:srgbClr val="EF4444"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></xdr:spPr>
                    </xdr:cxnSp>
                  </xdr:twoCellAnchor>
                </xdr:wsDr>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse xlsx shapes");
        assert_eq!(wb.sheets[0].drawings.len(), 2);
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;
        let shapes = cmds
            .iter()
            .filter(
                |c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "drawing_shape"),
            )
            .count();
        let arrows = cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "drawing_shape_arrow"))
            .count();
        assert_eq!(shapes, 1, "rightArrow preset shape must render filled path");
        assert_eq!(
            arrows, 1,
            "cxnSp connector tailEnd=triangle must render arrow head"
        );
    }

    #[test]
    fn test_xlsx_uncached_chartex_formula_hydration_and_hierarchy() {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .unwrap();
            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )
            .unwrap();
            // Sparse 2-column parent/leaf hierarchy in A2:B5 + values in C2:C5 (C5 is an uncached formula =C2+C3!)
            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                  <sheetData>
                    <row r="1">
                      <c r="A1" t="inlineStr"><is><t>Region</t></is></c>
                      <c r="B1" t="inlineStr"><is><t>Product</t></is></c>
                      <c r="C1" t="inlineStr"><is><t>Revenue</t></is></c>
                    </row>
                    <row r="2">
                      <c r="A2" t="inlineStr"><is><t>APAC</t></is></c>
                      <c r="B2" t="inlineStr"><is><t>Cloud</t></is></c>
                      <c r="C2"><v>120</v></c>
                    </row>
                    <row r="3">
                      <c r="B3" t="inlineStr"><is><t>AI</t></is></c>
                      <c r="C3"><v>80</v></c>
                    </row>
                    <row r="4">
                      <c r="A4" t="inlineStr"><is><t>EMEA</t></is></c>
                      <c r="B4" t="inlineStr"><is><t>Cloud</t></is></c>
                      <c r="C4"><v>95</v></c>
                    </row>
                    <row r="5">
                      <c r="B5" t="inlineStr"><is><t>Bundle</t></is></c>
                      <c r="C5"><f>C2+C3</f></c>
                    </row>
                  </sheetData>
                  <drawing r:id="rId1"/>
                </worksheet>"#,
            )
            .unwrap();
            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#,
            )
            .unwrap();
            zip.start_file("xl/drawings/drawing1.xml", opts).unwrap();
            zip.write_all(
                br#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <xdr:twoCellAnchor>
                    <xdr:from><xdr:col>4</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>
                    <xdr:to><xdr:col>10</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>15</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
                    <xdr:graphicFrame><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2014/chartex">
                      <cx:chart r:id="rId1"/>
                    </a:graphicData></a:graphic></xdr:graphicFrame>
                  </xdr:twoCellAnchor>
                </xdr:wsDr>"#,
            )
            .unwrap();
            zip.start_file("xl/drawings/_rels/drawing1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2014/relationships/chartEx" Target="../charts/chartEx1.xml"/></Relationships>"#,
            )
            .unwrap();
            // Zero <cx:lvl>/<cx:pt> cached points — only <cx:f> formula references!
            zip.start_file("xl/charts/chartEx1.xml", opts).unwrap();
            zip.write_all(
                br#"<cx:chartSpace xmlns:cx="http://schemas.microsoft.com/office/drawing/2014/chartex">
                  <cx:chartData>
                    <cx:data id="0">
                      <cx:strDim type="cat"><cx:f>Data!$A$2:$B$5</cx:f></cx:strDim>
                      <cx:numDim type="val"><cx:f>Data!$C$2:$C$5</cx:f></cx:numDim>
                    </cx:data>
                  </cx:chartData>
                  <cx:chart>
                    <cx:plotArea>
                      <cx:plotAreaRegion>
                        <cx:series layoutId="treemap">
                          <cx:tx><cx:txData><cx:f>Data!$C$1</cx:f></cx:txData></cx:tx>
                          <cx:dataId val="0"/>
                        </cx:series>
                      </cx:plotAreaRegion>
                    </cx:plotArea>
                  </cx:chart>
                </cx:chartSpace>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse uncached chartex xlsx");
        assert_eq!(wb.sheets[0].drawings.len(), 1);
        let DrawingObjectKind::Chart { ref chart, .. } = wb.sheets[0].drawings[0].kind else {
            panic!("expected ChartEx drawing object");
        };
        assert_eq!(chart.series.len(), 1);
        let ser = &chart.series[0];
        assert_eq!(ser.name, "Revenue");
        assert_eq!(ser.parent_categories, vec!["APAC", "APAC", "EMEA", "EMEA"]);
        assert_eq!(ser.categories, vec!["Cloud", "AI", "Cloud", "Bundle"]);
        assert_eq!(ser.values, vec![120.0, 80.0, 95.0, 200.0]);

        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let tiles = res.scene.pages[0]
            .cmds
            .iter()
            .filter(|c| matches!(c, SceneCmd::FillPath { tag: Some(t), .. } if t == "chartex_treemap_tile"))
            .count();
        assert_eq!(tiles, 4, "all 4 hydrated treemap leaves must render");
    }

    #[test]
    fn test_xlsx_multilevel_pivot_styles_and_rich_header_footer_codes() {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Summary" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
            )
            .unwrap();
            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
            )
            .unwrap();
            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                  <sheetData>
                    <row r="1"><c r="A1" t="inlineStr"><is><t>Region</t></is></c><c r="B1" t="inlineStr"><is><t>Q1</t></is></c><c r="C1" t="inlineStr"><is><t>Total</t></is></c></row>
                    <row r="2"><c r="A2" t="inlineStr"><is><t>East</t></is></c><c r="B2"><v>100</v></c><c r="C2"><v>100</v></c></row>
                    <row r="3"><c r="A3" t="inlineStr"><is><t>East Subtotal</t></is></c><c r="B3"><v>100</v></c><c r="C3"><v>100</v></c></row>
                    <row r="4"><c r="A4" t="inlineStr"><is><t>Grand Total</t></is></c><c r="B4"><v>100</v></c><c r="C4"><v>100</v></c></row>
                  </sheetData>
                  <headerFooter>
                    <oddHeader>&amp;L&amp;"Arial,Bold"&amp;14&amp;K1E40AF&amp;A&amp;C&amp;D &amp;T&amp;RPage &amp;P+1 / &amp;N</oddHeader>
                  </headerFooter>
                </worksheet>"#
                    .as_bytes(),
            )
            .unwrap();
            zip.start_file("xl/worksheets/_rels/sheet1.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                  <Relationship Id="rIdPt1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable1.xml"/>
                </Relationships>"#,
            )
            .unwrap();
            zip.start_file("xl/pivotTables/pivotTable1.xml", opts)
                .unwrap();
            zip.write_all(
                br#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="RevPivot" cacheId="1">
                  <location ref="A1:C4" firstHeaderRow="0" firstDataRow="1" firstDataCol="1"/>
                  <rowItems count="3">
                    <i><x v="0"/></i>
                    <i t="default"><x v="0"/></i>
                    <i t="grand"><x v="0"/></i>
                  </rowItems>
                  <colItems count="2">
                    <i><x v="0"/></i>
                    <i t="grand"><x v="0"/></i>
                  </colItems>
                  <pivotTableStyleInfo name="PivotStyleMedium9" showRowHeaders="1" showColHeaders="1" showRowStripes="1" showLastColumn="1"/>
                </pivotTableDefinition>"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }

        let wb = parse_xlsx_bytes(&cursor.into_inner()).expect("parse pivot & hf xlsx");
        let pt = &wb.sheets[0].pivot_tables[0];
        assert_eq!(pt.subtotal_row_offsets, vec![1]);
        assert_eq!(pt.grand_total_row_offsets, vec![2]);
        assert_eq!(pt.grand_total_col_offsets, vec![1]);

        // Verify Medium style header (white bold text on solid accent), subtotal row, grand total row, grand total col
        let hdr_style = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(0, 0), 0);
        assert!(hdr_style.bold && hdr_style.font_color == Rgba::WHITE);
        let sub_style = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(2, 1), 0);
        assert!(sub_style.bold && sub_style.border.top.style == BorderStyleKind::Thin);
        let grand_style = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(3, 1), 0);
        assert!(grand_style.bold && grand_style.border.bottom.style == BorderStyleKind::Double);
        let grand_col = resolve_cell_style(&wb, &wb.sheets[0], CellCoord::new(1, 2), 0);
        assert!(grand_col.bold);

        // Verify rich header/footer formatting codes (&"Arial,Bold", &14, &K1E40AF, &A, &D, &T, &P+1, &N)
        let mut fonts = FontManager::new();
        let res = layout_workbook_print(&wb, &mut fonts);
        let cmds = &res.scene.pages[0].cmds;
        let left_hdr = cmds.iter().find_map(|c| match c {
            SceneCmd::DrawText(t) if t.text == "Summary" => Some(t),
            _ => None,
        });
        let lt = left_hdr.expect("left header sheet name must render");
        assert!(lt.bold);
        assert!((lt.size_pt - 14.0).abs() < 1e-6);
        assert_eq!(lt.color, Rgba::rgb(0x1E, 0x40, 0xAF));

        let right_hdr = cmds
            .iter()
            .any(|c| matches!(c, SceneCmd::DrawText(t) if t.text == "Page 2 / 1"));
        assert!(right_hdr, "&P+1 offset must render Page 2 / 1 on page 1");
    }
}

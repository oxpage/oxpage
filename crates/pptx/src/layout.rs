//! Slide Layout & Unified Scene Graph Compiler (`PresentationDoc -> SceneDocument + slides_meta`).

use crate::geometry::{
    build_arrow_head, build_geometry_ops, emu_to_pt, group_child_transform, path_endpoints,
    shape_local_to_slide, shape_text_to_slide, transform_ops, transformed_rect_bbox,
};
use crate::model::{
    ChartNode, ColorSpec, ConnectorNode, EffectList, GeometrySpec, GroupNode, LaidOutChartSummary,
    LaidOutImageSummary, LaidOutShapeSummary, LaidOutTableSummary, LaidOutTextLine, MediaKind,
    ParaProps, PictureNode, PptxFill, PptxLayoutOptions, PptxLayoutResult, PptxLine,
    PresentationDoc, RunProps, ShapeNode, Slide, SlideBackground, SlideElement, SlideLayout,
    SlideLayoutSummary, SlideMaster, SmartArtNode, TableNode, TablePartStyle, TableStyleDef,
    TextAnchor, TextStyleLevels, TextWrap, ThemeData, TileFillProps, Transform2D,
};
use crate::text::{layout_text_body, layout_text_body_with_slide_num};
use crate::theme::{
    InheritedShapeContext, resolve_color, resolve_fill, resolve_line, resolve_shape_fill,
    resolve_shape_inheritance,
};
use oxpage_font::FontManager;
use oxpage_model::{
    Affine2D, FillStyle, PathOp, Rgba, SceneCmd, SceneDocument, SceneEffect, ScenePage,
    StrokeStyle, compute_path_bbox, rect_path_ops,
};
use std::collections::HashMap;

struct SlideCompileCtx<'a> {
    doc: &'a PresentationDoc,
    derived_media: &'a mut HashMap<String, Vec<u8>>,
    slide_num: usize,
    layout: Option<&'a SlideLayout>,
    master: Option<&'a SlideMaster>,
    theme: &'a ThemeData,
    clr_map: &'a HashMap<String, String>,
    cmds: Vec<SceneCmd>,
    shapes_meta: Vec<LaidOutShapeSummary>,
    lines_meta: Vec<LaidOutTextLine>,
    images_meta: Vec<LaidOutImageSummary>,
    tables_meta: Vec<LaidOutTableSummary>,
    charts_meta: Vec<LaidOutChartSummary>,
}

/// Lay out all slides of a `PresentationDoc` into a unified `SceneDocument` + quantitative metadata.
/// Hidden slides (`show="0"`) are excluded from `scene.pages` (matching PDF/slideshow export) while
/// still recorded in `slides_meta` with `hidden: true` and `scene_page_index: None`.
pub fn layout_presentation(doc: &PresentationDoc, fonts: &mut FontManager) -> PptxLayoutResult {
    layout_presentation_with_options(doc, fonts, PptxLayoutOptions::default())
}

/// Same as `layout_presentation`, accepting either `PptxLayoutOptions` or a `bool`
/// (`include_hidden_slides`) for backward compatibility.
pub fn layout_presentation_with_options(
    doc: &PresentationDoc,
    fonts: &mut FontManager,
    options: impl Into<PptxLayoutOptions>,
) -> PptxLayoutResult {
    let opts = options.into();
    let include_hidden = opts.include_hidden_slides;
    let slide_w_pt = emu_to_pt(doc.slide_width_emu).max(1.0);
    let slide_h_pt = emu_to_pt(doc.slide_height_emu).max(1.0);

    let mut pages: Vec<ScenePage> = Vec::new();
    let mut slides_meta: Vec<SlideLayoutSummary> = Vec::with_capacity(doc.slides.len());
    let mut derived_media: HashMap<String, Vec<u8>> = HashMap::new();
    let empty_clr_map: HashMap<String, String> = HashMap::new();

    for slide in &doc.slides {
        let layout = slide
            .layout_path
            .as_deref()
            .and_then(|lp| doc.layouts.get(lp));
        let master = layout
            .and_then(|l| l.master_path.as_deref())
            .and_then(|mp| doc.masters.get(mp))
            .or_else(|| doc.masters.values().next());
        let theme = master
            .and_then(|m| m.theme_path.as_deref())
            .and_then(|tp| doc.themes.get(tp))
            .unwrap_or(&doc.theme);
        let clr_map = master.map(|m| &m.color_map).unwrap_or(&empty_clr_map);

        let mut ctx = SlideCompileCtx {
            doc,
            derived_media: &mut derived_media,
            slide_num: slide.index + 1,
            layout,
            master,
            theme,
            clr_map,
            cmds: Vec::new(),
            shapes_meta: Vec::new(),
            lines_meta: Vec::new(),
            images_meta: Vec::new(),
            tables_meta: Vec::new(),
            charts_meta: Vec::new(),
        };

        // 1. Slide background (Slide -> Layout -> Master -> White), including blipFill image backgrounds
        let bg_fill = resolve_slide_background(slide, layout, master, theme, clr_map);
        let bg_rgb = primary_fill_rgb(&bg_fill);
        ctx.cmds.push(SceneCmd::FillPath {
            ops: rect_path_ops(0.0, 0.0, slide_w_pt, slide_h_pt),
            fill: bg_fill,
            bbox_pt: [0.0, 0.0, slide_w_pt, slide_h_pt],
            tag: Some("slide_bg".to_string()),
        });
        if let Some(PptxFill::Blip {
            media_key,
            crop,
            alpha,
            grayscale,
            bilevel_thresh,
            lum_bright,
            lum_contrast,
            clr_change,
            duotone,
            clr_repl,
            alpha_bilevel_thresh,
            tile,
        }) = resolve_slide_background_blip_ref(slide, layout, master)
        {
            let effects = resolve_blip_effects(
                *bilevel_thresh,
                *lum_bright,
                *lum_contrast,
                clr_change.as_deref(),
                duotone.as_deref(),
                clr_repl.as_deref(),
                *alpha_bilevel_thresh,
                ctx.theme,
                ctx.clr_map,
            );
            let (effective_key, effective_crop) = resolve_blip_media_and_crop(
                media_key,
                *crop,
                effects,
                tile.as_deref(),
                slide_w_pt,
                slide_h_pt,
                &ctx.doc.media,
                ctx.derived_media,
            );
            ctx.cmds.push(SceneCmd::DrawImage {
                bbox_pt: [0.0, 0.0, slide_w_pt, slide_h_pt],
                transform: Affine2D::identity(),
                crop: effective_crop,
                alpha: *alpha,
                grayscale: *grayscale,
                clip_ops: None,
                media_key: effective_key,
            });
        }

        // 2. Non-placeholder Master background shapes
        let show_master = slide.show_master_sp && layout.map(|l| l.show_master_sp).unwrap_or(true);
        if show_master && let Some(m) = master {
            for el in &m.shapes {
                if !is_placeholder_element(el) {
                    compile_element(el, Affine2D::identity(), &mut ctx, fonts, false);
                }
            }
        }

        // 3. Non-placeholder Layout shapes (ECMA-376 §19.3.1.38: `showMasterSp="0"` on <p:sld>
        // suppresses both slideMaster and slideLayout non-placeholder shapes)
        if slide.show_master_sp
            && let Some(l) = layout
        {
            for el in &l.shapes {
                if !is_placeholder_element(el) {
                    compile_element(el, Affine2D::identity(), &mut ctx, fonts, false);
                }
            }
        }

        // 4. Slide elements in exact Z-order
        for el in &slide.elements {
            compile_element(el, Affine2D::identity(), &mut ctx, fonts, true);
        }

        let scene_page_index = if !slide.hidden || include_hidden {
            let pidx = pages.len();
            let fallback_title = format!("Slide {}", slide.index + 1);
            let bookmark_title = ctx
                .lines_meta
                .iter()
                .map(|l| l.text.trim())
                .find(|t| !t.is_empty())
                .map(|t| t.chars().take(80).collect::<String>())
                .unwrap_or_else(|| fallback_title.clone());
            ctx.cmds.push(SceneCmd::OutlineBookmark {
                title: bookmark_title,
                level: 1,
                y_pt: 0.0,
            });
            pages.push(ScenePage {
                page_index: pidx,
                name: fallback_title,
                width_pt: slide_w_pt,
                height_pt: slide_h_pt,
                cmds: ctx.cmds,
            });
            Some(pidx)
        } else {
            None
        };

        let char_count: usize = ctx.lines_meta.iter().map(|l| l.chars.len()).sum();
        slides_meta.push(SlideLayoutSummary {
            slide_index: slide.index,
            slide_id: slide.slide_id,
            scene_page_index,
            name: format!("Slide {}", slide.index + 1),
            hidden: slide.hidden,
            width_pt: slide_w_pt,
            height_pt: slide_h_pt,
            background_rgb: bg_rgb,
            shape_count: ctx.shapes_meta.len(),
            line_count: ctx.lines_meta.len(),
            char_count,
            image_count: ctx.images_meta.len(),
            shapes: ctx.shapes_meta,
            lines: ctx.lines_meta,
            images: ctx.images_meta,
            tables: ctx.tables_meta,
            charts: ctx.charts_meta,
            animation: slide.animation.clone(),
        });
    }

    let mut media = doc.media.clone();
    media.extend(derived_media);
    let page_count = pages.len();
    PptxLayoutResult {
        scene: SceneDocument {
            format: "pptx".to_string(),
            page_count,
            pages,
            media,
        },
        slides_meta,
    }
}

fn is_placeholder_element(el: &SlideElement) -> bool {
    match el {
        SlideElement::Shape(sp) => sp.placeholder.is_some(),
        SlideElement::Picture(pic) => pic.placeholder.is_some(),
        _ => false,
    }
}

fn resolve_bg_spec(
    bg: &SlideBackground,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Option<FillStyle> {
    if let Some(ref f) = bg.fill {
        let resolved = resolve_fill(f, theme, clr_map);
        if !matches!(resolved, FillStyle::None) {
            return Some(resolved);
        }
    }
    if let Some(ref c) = bg.bg_ref_color {
        return Some(FillStyle::Solid(resolve_color(c, theme, clr_map)));
    }
    None
}

fn resolve_slide_background_blip_ref<'a>(
    slide: &'a Slide,
    layout: Option<&'a SlideLayout>,
    master: Option<&'a SlideMaster>,
) -> Option<&'a PptxFill> {
    let extract = |bg: &'a SlideBackground| -> Option<&'a PptxFill> {
        match bg.fill.as_ref() {
            Some(f @ PptxFill::Blip { .. }) => Some(f),
            _ => None,
        }
    };
    if let Some(ref bg) = slide.background {
        if let Some(blip) = extract(bg) {
            return Some(blip);
        }
        if bg.fill.is_some() || bg.bg_ref_color.is_some() {
            return None;
        }
    }
    if let Some(bg) = layout.and_then(|l| l.background.as_ref()) {
        if let Some(blip) = extract(bg) {
            return Some(blip);
        }
        if bg.fill.is_some() || bg.bg_ref_color.is_some() {
            return None;
        }
    }
    if let Some(bg) = master.and_then(|m| m.background.as_ref()) {
        return extract(bg);
    }
    None
}

fn resolve_slide_background(
    slide: &Slide,
    layout: Option<&SlideLayout>,
    master: Option<&SlideMaster>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> FillStyle {
    if let Some(ref bg) = slide.background
        && let Some(f) = resolve_bg_spec(bg, theme, clr_map)
    {
        return f;
    }
    if let Some(bg) = layout.and_then(|l| l.background.as_ref())
        && let Some(f) = resolve_bg_spec(bg, theme, clr_map)
    {
        return f;
    }
    if let Some(bg) = master.and_then(|m| m.background.as_ref())
        && let Some(f) = resolve_bg_spec(bg, theme, clr_map)
    {
        return f;
    }
    FillStyle::Solid(Rgba::WHITE)
}

fn primary_fill_rgb(fill: &FillStyle) -> Option<[u8; 3]> {
    match fill {
        FillStyle::None => None,
        FillStyle::Solid(c) => Some([c.r, c.g, c.b]),
        FillStyle::LinearGradient { stops, .. }
        | FillStyle::RadialGradient { stops, .. }
        | FillStyle::PathGradient { stops, .. } => {
            stops.first().map(|s| [s.color.r, s.color.g, s.color.b])
        }
        FillStyle::Pattern { fg, .. } => Some([fg.r, fg.g, fg.b]),
    }
}

fn primary_fill_alpha(fill: &FillStyle) -> Option<u8> {
    match fill {
        FillStyle::None => None,
        FillStyle::Solid(c) => Some(c.a),
        FillStyle::LinearGradient { stops, .. }
        | FillStyle::RadialGradient { stops, .. }
        | FillStyle::PathGradient { stops, .. } => stops.first().map(|s| s.color.a),
        FillStyle::Pattern { fg, .. } => Some(fg.a),
    }
}

fn compile_element(
    el: &SlideElement,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
    resolve_inheritance: bool,
) {
    match el {
        SlideElement::Shape(sp) => {
            if !sp.hidden {
                compile_shape(sp, parent_tf, ctx, fonts, resolve_inheritance);
            }
        }
        SlideElement::Connector(cxn) => {
            if !cxn.hidden {
                compile_connector(cxn, parent_tf, ctx);
            }
        }
        SlideElement::Picture(pic) => {
            if !pic.hidden {
                compile_picture(pic, parent_tf, ctx);
            }
        }
        SlideElement::Group(grp) => {
            if !grp.hidden {
                compile_group(grp, parent_tf, ctx, fonts, resolve_inheritance);
            }
        }
        SlideElement::Table(tbl) => {
            if !tbl.hidden {
                compile_table(tbl, parent_tf, ctx, fonts);
            }
        }
        SlideElement::Chart(ch) => {
            if !ch.hidden {
                compile_chart(ch, parent_tf, ctx, fonts);
            }
        }
        SlideElement::SmartArt(sa) => {
            if !sa.hidden {
                compile_smartart(sa, parent_tf, ctx, fonts);
            }
        }
    }
}

/// Compute slide-space shadow direction in degrees, honoring `rotWithShape`:
/// - `rotWithShape="0"` locks shadow direction in slide coordinates (countering shape flip/rot).
/// - `rotWithShape="1"` (default) rotates and flips the shadow vector along with the shape.
fn effective_shadow_dir_deg(
    dir_60k: i64,
    rot_with_shape: bool,
    shape_xfrm: Option<&Transform2D>,
) -> f64 {
    let base_deg = dir_60k as f64 / 60000.0;
    if !rot_with_shape {
        return base_deg;
    }
    let Some(xf) = shape_xfrm else {
        return base_deg;
    };
    let rot_deg = xf.rot_60k as f64 / 60000.0;
    if !xf.flip_h && !xf.flip_v && rot_deg.abs() < 1e-6 {
        return base_deg;
    }
    let rad = base_deg.to_radians();
    let mut vx = rad.cos();
    let mut vy = rad.sin();
    if xf.flip_h {
        vx = -vx;
    }
    if xf.flip_v {
        vy = -vy;
    }
    if rot_deg.abs() >= 1e-6 {
        let r = rot_deg.to_radians();
        let (sr, cr) = r.sin_cos();
        let nx = vx * cr - vy * sr;
        let ny = vx * sr + vy * cr;
        vx = nx;
        vy = ny;
    }
    vy.atan2(vx).to_degrees().rem_euclid(360.0)
}

fn collect_scene_effects(
    effects: &EffectList,
    shape_xfrm: Option<&Transform2D>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> Vec<SceneEffect> {
    let mut out = Vec::new();
    if let Some(ref shdw) = effects.outer_shadow {
        out.push(SceneEffect::OuterShadow {
            blur_pt: emu_to_pt(shdw.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(shdw.dist_emu).max(0.0),
            dir_deg: effective_shadow_dir_deg(shdw.dir_60k, shdw.rot_with_shape, shape_xfrm),
            color: shdw
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(0, 0, 0, 102)),
        });
    }
    if let Some(ref shdw) = effects.inner_shadow {
        out.push(SceneEffect::InnerShadow {
            blur_pt: emu_to_pt(shdw.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(shdw.dist_emu).max(0.0),
            dir_deg: effective_shadow_dir_deg(shdw.dir_60k, shdw.rot_with_shape, shape_xfrm),
            color: shdw
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(0, 0, 0, 128)),
        });
    }
    if let Some(ref glow) = effects.glow {
        out.push(SceneEffect::Glow {
            rad_pt: emu_to_pt(glow.rad_emu).max(0.0),
            color: glow
                .color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(255, 192, 0, 128)),
        });
    }
    if let Some(se_emu) = effects.soft_edge_emu {
        out.push(SceneEffect::SoftEdge {
            rad_pt: emu_to_pt(se_emu).max(0.0),
        });
    }
    if let Some(ref refl) = effects.reflection {
        out.push(SceneEffect::Reflection {
            blur_pt: emu_to_pt(refl.blur_rad_emu).max(0.0),
            dist_pt: emu_to_pt(refl.dist_emu).max(0.0),
            start_alpha: refl.start_alpha,
            end_alpha: refl.end_alpha,
            fade_dir_deg: refl.fade_dir_60k as f64 / 60000.0,
        });
    } else if effects.has_reflection {
        out.push(SceneEffect::Reflection {
            blur_pt: 0.5,
            dist_pt: 0.0,
            start_alpha: 0.5,
            end_alpha: 0.0,
            fade_dir_deg: 90.0,
        });
    }
    if let Some(ref bev) = effects.bevel_3d {
        out.push(SceneEffect::Bevel3D {
            width_pt: emu_to_pt(bev.width_emu).max(1.0),
            height_pt: emu_to_pt(bev.height_emu).max(1.0),
            highlight: bev
                .highlight_color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(255, 255, 255, 160)),
            shadow: bev
                .shadow_color
                .as_ref()
                .map(|c| resolve_color(c, theme, clr_map))
                .unwrap_or(Rgba::new(0, 0, 0, 120)),
        });
    } else if effects.has_bevel_3d {
        out.push(SceneEffect::Bevel3D {
            width_pt: 6.0,
            height_pt: 6.0,
            highlight: Rgba::new(255, 255, 255, 160),
            shadow: Rgba::new(0, 0, 0, 120),
        });
    }
    out
}

fn compile_shape(
    sp: &ShapeNode,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
    resolve_inheritance: bool,
) {
    let inherited = if resolve_inheritance {
        resolve_shape_inheritance(sp, ctx.layout, ctx.master, ctx.doc)
    } else {
        InheritedShapeContext {
            xfrm: sp.xfrm.clone(),
            geometry: sp.geometry.clone().unwrap_or_default(),
            fill: sp.fill.as_ref(),
            line: sp.line.as_ref(),
            style: sp.style.as_ref(),
            body_pr: sp
                .text_body
                .as_ref()
                .map(|tb| tb.body_pr.clone())
                .unwrap_or_default(),
            is_placeholder: sp.placeholder.is_some(),
            layout_ph: None,
            master_ph: None,
            master_tx_style: None,
            default_text_style: Some(&ctx.doc.default_text_style),
        }
    };

    let eff_xfrm = inherited.xfrm.clone();
    let (_, orig_w, orig_h) = shape_local_to_slide(parent_tf, &eff_xfrm);
    if orig_w <= 0.01 && orig_h <= 0.01 {
        return;
    }

    // Run text layout against the stored shape dimensions. On static file open, Office preserves
    // the serialized xfrm.ext.cy even when <a:spAutoFit/> is set (verified on p4_03/p4_03b/p4_03c),
    // while `res.adjusted_box_height_pt` remains available for edit-time reflow.
    let mut text_res = None;
    if let Some(ref tb) = sp.text_body {
        let base_text_tf = shape_text_to_slide(parent_tf, &eff_xfrm);
        let res = layout_text_body_with_slide_num(
            &sp.id,
            tb,
            &inherited.body_pr,
            &inherited,
            orig_w,
            orig_h,
            base_text_tf,
            ctx.slide_num,
            ctx.theme,
            ctx.clr_map,
            fonts,
        );
        text_res = Some(res);
    }

    let (total_tf, w_pt, h_pt) = shape_local_to_slide(parent_tf, &eff_xfrm);
    let local_ops = build_geometry_ops(&inherited.geometry, w_pt, h_pt);
    let ops = transform_ops(&local_ops, total_tf);
    let bbox = compute_path_bbox(&ops);

    let mut fill = resolve_shape_fill(
        sp.fill.as_ref(),
        inherited.fill,
        inherited.style,
        ctx.theme,
        ctx.clr_map,
    );
    // ECMA-376 §20.1.8.41 `<a:lin ang="..." scaled="1"/>`: aspect-ratio scale diagonal
    // linear gradient angle to match the shape's (w, h) bounding box.
    let is_scaled_lin_grad = matches!(
        sp.fill.as_ref().or(inherited.fill),
        Some(PptxFill::LinearGradient { scaled: true, .. })
    );
    if is_scaled_lin_grad
        && w_pt > 0.01
        && h_pt > 0.01
        && let FillStyle::LinearGradient {
            ref mut angle_deg, ..
        } = fill
    {
        let rad = angle_deg.to_radians();
        *angle_deg = (rad.sin() * w_pt)
            .atan2(rad.cos() * h_pt)
            .to_degrees()
            .rem_euclid(360.0);
    }
    let stroke = inherited
        .line
        .and_then(|ln| resolve_line(ln, inherited.style, ctx.theme, ctx.clr_map))
        .or_else(|| {
            if inherited.line.is_none() {
                inherited
                    .style
                    .and_then(|st| crate::theme::resolve_style_line(st, ctx.theme, ctx.clr_map))
            } else {
                None
            }
        });

    // Emit SceneCmd::PushEffectLayer wrappers for active shape effects.
    // Explicit <a:effectLst> wraps the shape; otherwise <p:style><a:effectRef idx="N">
    // inherits theme effectStyleLst[N-1] and applies to the shape body (fill + stroke), not text.
    let explicit_effects =
        collect_scene_effects(&sp.effects, Some(&eff_xfrm), ctx.theme, ctx.clr_map);
    let style_effects = if !sp.effects.has_explicit_effect_lst && explicit_effects.is_empty() {
        inherited
            .style
            .and_then(|st| st.effect_ref_idx)
            .filter(|&idx| idx >= 1)
            .and_then(|idx| ctx.theme.effect_styles.get((idx - 1) as usize))
            .map(|eff| collect_scene_effects(eff, Some(&eff_xfrm), ctx.theme, ctx.clr_map))
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    for eff in &explicit_effects {
        ctx.cmds.push(SceneCmd::PushEffectLayer {
            effect: eff.clone(),
            bbox_pt: bbox,
        });
    }
    for eff in &style_effects {
        ctx.cmds.push(SceneCmd::PushEffectLayer {
            effect: eff.clone(),
            bbox_pt: bbox,
        });
    }

    let effective_raw_fill = sp.fill.as_ref().or(inherited.fill);
    if let Some(PptxFill::Blip {
        media_key,
        crop,
        alpha,
        grayscale,
        bilevel_thresh,
        lum_bright,
        lum_contrast,
        clr_change,
        duotone,
        clr_repl,
        alpha_bilevel_thresh,
        tile,
    }) = effective_raw_fill
    {
        let clip_ops = match &inherited.geometry {
            GeometrySpec::Preset { name, .. } if name == "rect" => None,
            _ if !ops.is_empty() => Some(ops.clone()),
            _ => None,
        };
        let rect_bb = transformed_rect_bbox(total_tf, w_pt, h_pt);
        let (img_bbox, img_tf) = if crate::geometry::is_pure_translation(total_tf) {
            (rect_bb, Affine2D::identity())
        } else {
            ([0.0, 0.0, w_pt, h_pt], total_tf)
        };
        let effects = resolve_blip_effects(
            *bilevel_thresh,
            *lum_bright,
            *lum_contrast,
            clr_change.as_deref(),
            duotone.as_deref(),
            clr_repl.as_deref(),
            *alpha_bilevel_thresh,
            ctx.theme,
            ctx.clr_map,
        );
        let (effective_key, effective_crop) = resolve_blip_media_and_crop(
            media_key,
            *crop,
            effects,
            tile.as_deref(),
            w_pt,
            h_pt,
            &ctx.doc.media,
            ctx.derived_media,
        );
        let has_clip_mask = clip_ops.is_some();
        ctx.cmds.push(SceneCmd::DrawImage {
            bbox_pt: img_bbox,
            transform: img_tf,
            crop: effective_crop,
            alpha: *alpha,
            grayscale: *grayscale,
            clip_ops,
            media_key: effective_key,
        });
        ctx.images_meta.push(LaidOutImageSummary {
            id: sp.id.clone(),
            name: sp.name.clone(),
            media_key: media_key.clone(),
            bbox_pt: rect_bb,
            width_pt: (rect_bb[2] - rect_bb[0]).max(0.0),
            height_pt: (rect_bb[3] - rect_bb[1]).max(0.0),
            crop: *crop,
            alpha: *alpha,
            grayscale: *grayscale,
            has_clip_mask,
        });
    } else if !matches!(fill, FillStyle::None) && !ops.is_empty() {
        ctx.cmds.push(SceneCmd::FillPath {
            ops: ops.clone(),
            fill: fill.clone(),
            bbox_pt: bbox,
            tag: Some(format!("shape_{}", sp.id)),
        });
    }

    if let Some(ref st) = stroke
        && !ops.is_empty()
    {
        ctx.cmds.push(SceneCmd::StrokePath {
            ops: ops.clone(),
            stroke: st.clone(),
            tag: Some(format!("stroke_{}", sp.id)),
        });
    }

    for _ in 0..style_effects.len() {
        ctx.cmds.push(SceneCmd::PopEffectLayer);
    }

    let (font_scale, ln_spc_reduction) = if let Some(res) = text_res {
        let fs = res.used_font_scale;
        let lsr = res.used_ln_spc_reduction;
        ctx.cmds.extend(res.cmds);
        ctx.lines_meta.extend(res.lines);
        (Some(fs), Some(lsr))
    } else {
        (None, None)
    };

    for _ in 0..explicit_effects.len() {
        ctx.cmds.push(SceneCmd::PopEffectLayer);
    }

    let geom_kind = match &inherited.geometry {
        GeometrySpec::Preset { name, .. } => name.clone(),
        GeometrySpec::Custom { .. } | GeometrySpec::CustomFormula { .. } => "custGeom".to_string(),
    };

    ctx.shapes_meta.push(LaidOutShapeSummary {
        id: sp.id.clone(),
        name: sp.name.clone(),
        kind: geom_kind,
        bbox_pt: bbox,
        width_pt: (bbox[2] - bbox[0]).max(0.0),
        height_pt: (bbox[3] - bbox[1]).max(0.0),
        fill_rgb: primary_fill_rgb(&fill),
        fill_alpha: primary_fill_alpha(&fill),
        stroke_rgb: stroke.as_ref().map(|s| [s.color.r, s.color.g, s.color.b]),
        stroke_width_pt: stroke.as_ref().map(|s| s.width_pt),
        path_ops_count: ops.len(),
        font_scale,
        ln_spc_reduction,
    });
}

fn compile_connector(cxn: &ConnectorNode, parent_tf: Affine2D, ctx: &mut SlideCompileCtx<'_>) {
    let (total_tf, w_pt, h_pt) = shape_local_to_slide(parent_tf, &cxn.xfrm);
    let local_ops = build_geometry_ops(&cxn.geometry, w_pt, h_pt);
    let ops = transform_ops(&local_ops, total_tf);
    if ops.is_empty() {
        return;
    }

    let stroke = cxn
        .line
        .as_ref()
        .and_then(|ln| resolve_line(ln, cxn.style.as_ref(), ctx.theme, ctx.clr_map))
        .unwrap_or_else(|| StrokeStyle {
            color: ctx
                .style_line_color(cxn.style.as_ref())
                .unwrap_or(Rgba::rgb(0x44, 0x72, 0xC4)),
            width_pt: 1.0,
            dash: Vec::new(),
            round_cap: false,
        });

    let cmpd = cxn.line.as_ref().and_then(|l| l.cmpd.as_deref());
    let mut emitted_compound = false;
    if let Some(cmpd_kind) = cmpd
        && cmpd_kind != "sng"
        && let Some(ep) = path_endpoints(&ops)
    {
        let dx = ep.end.0 - ep.start.0;
        let dy = ep.end.1 - ep.start.1;
        let seg_len = dx.hypot(dy);
        if seg_len > 1e-3 && ops.len() == 2 {
            let nx = -dy / seg_len;
            let ny = dx / seg_len;
            let w = stroke.width_pt;
            let bands: &[(f64, f64)] = match cmpd_kind {
                "dbl" => &[(-0.325, 0.35), (0.325, 0.35)],
                "thickThin" => &[(-0.25, 0.50), (0.375, 0.25)],
                "thinThick" => &[(-0.375, 0.25), (0.25, 0.50)],
                "tri" => &[(-0.40, 0.20), (0.0, 0.35), (0.40, 0.20)],
                _ => &[],
            };
            if !bands.is_empty() {
                for &(off_frac, w_frac) in bands {
                    let ox = nx * w * off_frac;
                    let oy = ny * w * off_frac;
                    let sub_ops = vec![
                        PathOp::MoveTo(ep.start.0 + ox, ep.start.1 + oy),
                        PathOp::LineTo(ep.end.0 + ox, ep.end.1 + oy),
                    ];
                    let mut sub_st = stroke.clone();
                    sub_st.width_pt = (w * w_frac).max(0.5);
                    ctx.cmds.push(SceneCmd::StrokePath {
                        ops: sub_ops,
                        stroke: sub_st,
                        tag: Some(format!("connector_{}", cxn.id)),
                    });
                }
                emitted_compound = true;
            }
        }
    }
    if !emitted_compound {
        ctx.cmds.push(SceneCmd::StrokePath {
            ops: ops.clone(),
            stroke: stroke.clone(),
            tag: Some(format!("connector_{}", cxn.id)),
        });
    }

    // Render arrowheads on connector start/end
    if let (Some(ln), Some(ep)) = (&cxn.line, path_endpoints(&ops)) {
        if let Some(ref he) = ln.head_end
            && let Some(a_ops) = build_arrow_head(
                ep.start,
                ep.next,
                stroke.width_pt,
                &he.kind,
                &he.width,
                &he.len,
            )
        {
            let bb = compute_path_bbox(&a_ops);
            ctx.cmds.push(SceneCmd::FillPath {
                ops: a_ops,
                fill: FillStyle::Solid(stroke.color),
                bbox_pt: bb,
                tag: Some(format!("arrow_head_{}", cxn.id)),
            });
        }
        if let Some(ref te) = ln.tail_end
            && let Some(a_ops) = build_arrow_head(
                ep.end,
                ep.prev,
                stroke.width_pt,
                &te.kind,
                &te.width,
                &te.len,
            )
        {
            let bb = compute_path_bbox(&a_ops);
            ctx.cmds.push(SceneCmd::FillPath {
                ops: a_ops,
                fill: FillStyle::Solid(stroke.color),
                bbox_pt: bb,
                tag: Some(format!("arrow_tail_{}", cxn.id)),
            });
        }
    }

    let bbox = compute_path_bbox(&ops);
    let kind = match &cxn.geometry {
        GeometrySpec::Preset { name, .. } => name.clone(),
        GeometrySpec::Custom { .. } | GeometrySpec::CustomFormula { .. } => "custGeom".to_string(),
    };
    ctx.shapes_meta.push(LaidOutShapeSummary {
        id: cxn.id.clone(),
        name: cxn.name.clone(),
        kind,
        bbox_pt: bbox,
        width_pt: (bbox[2] - bbox[0]).max(0.0),
        height_pt: (bbox[3] - bbox[1]).max(0.0),
        fill_rgb: None,
        fill_alpha: None,
        stroke_rgb: Some([stroke.color.r, stroke.color.g, stroke.color.b]),
        stroke_width_pt: Some(stroke.width_pt),
        path_ops_count: ops.len(),
        font_scale: None,
        ln_spc_reduction: None,
    });
}

impl SlideCompileCtx<'_> {
    fn style_line_color(&self, style: Option<&crate::model::ShapeStyleRef>) -> Option<Rgba> {
        style
            .and_then(|s| s.ln_ref_color.as_ref())
            .map(|c| resolve_color(c, self.theme, self.clr_map))
    }
}

fn compile_picture(pic: &PictureNode, parent_tf: Affine2D, ctx: &mut SlideCompileCtx<'_>) {
    let (total_tf, w_pt, h_pt) = shape_local_to_slide(parent_tf, &pic.xfrm);
    if w_pt <= 0.01 || h_pt <= 0.01 {
        return;
    }

    let bbox = transformed_rect_bbox(total_tf, w_pt, h_pt);

    // Build shape clip mask if picture uses non-rect geometry (e.g. ellipse, roundRect, star5)
    let clip_ops = pic.geometry.as_ref().and_then(|g| match g {
        GeometrySpec::Preset { name, .. } if name == "rect" => None,
        other => {
            let local = build_geometry_ops(other, w_pt, h_pt);
            if local.is_empty() {
                None
            } else {
                Some(transform_ops(&local, total_tf))
            }
        }
    });

    // Note: DrawImage expects `bbox_pt` in local/unrotated coords if `transform` carries rotation,
    // or slide coords if `transform` is identity. See `oxpage-render/src/scene_render.rs`
    // draws DrawImage: pass unrotated local box `[0, 0, w, h]` when `total_tf` has non-translation,
    // OR slide box `[tx, ty, tx+w, ty+h]` with identity transform when pure translation!
    let (img_bbox, img_tf) = if crate::geometry::is_pure_translation(total_tf) {
        (bbox, Affine2D::identity())
    } else {
        ([0.0, 0.0, w_pt, h_pt], total_tf)
    };

    let pic_effects = collect_scene_effects(&pic.effects, Some(&pic.xfrm), ctx.theme, ctx.clr_map);
    for eff in &pic_effects {
        ctx.cmds.push(SceneCmd::PushEffectLayer {
            effect: eff.clone(),
            bbox_pt: bbox,
        });
    }

    let effects = resolve_blip_effects(
        pic.bilevel_thresh,
        pic.lum_bright,
        pic.lum_contrast,
        pic.clr_change.as_ref(),
        pic.duotone.as_ref(),
        pic.clr_repl.as_ref(),
        pic.alpha_bilevel_thresh,
        ctx.theme,
        ctx.clr_map,
    );
    let (effective_media_key, effective_crop) = resolve_blip_media_and_crop(
        &pic.media_key,
        pic.src_rect,
        effects,
        pic.tile.as_ref(),
        w_pt,
        h_pt,
        &ctx.doc.media,
        ctx.derived_media,
    );

    let has_poster = !pic.media_key.is_empty() && ctx.doc.media.contains_key(&pic.media_key);
    if has_poster || pic.media_kind.is_none() {
        ctx.cmds.push(SceneCmd::DrawImage {
            bbox_pt: img_bbox,
            transform: img_tf,
            crop: effective_crop,
            alpha: pic.alpha,
            grayscale: pic.grayscale,
            clip_ops: clip_ops.clone(),
            media_key: effective_media_key,
        });
    }

    if let Some(mk) = pic.media_kind {
        let bg_ops = clip_ops
            .clone()
            .unwrap_or_else(|| transform_ops(&rect_path_ops(0.0, 0.0, w_pt, h_pt), total_tf));
        if !has_poster {
            let bg_col = match mk {
                MediaKind::Video => Rgba::rgb(0x1E, 0x29, 0x3B),
                MediaKind::Audio => Rgba::rgb(0xF1, 0xF5, 0xF9),
            };
            ctx.cmds.push(SceneCmd::FillPath {
                ops: bg_ops.clone(),
                fill: FillStyle::Solid(bg_col),
                bbox_pt: bbox,
                tag: Some("media_placeholder_bg".to_string()),
            });
            ctx.cmds.push(SceneCmd::StrokePath {
                ops: bg_ops,
                stroke: StrokeStyle {
                    color: Rgba::rgb(0x94, 0xA3, 0xB8),
                    width_pt: 0.75,
                    dash: Vec::new(),
                    round_cap: false,
                },
                tag: Some("media_placeholder_border".to_string()),
            });
        }
        // Subtle centered play badge for videos (and speaker badge for poster-less audio)
        if mk == MediaKind::Video || !has_poster {
            let cx = (bbox[0] + bbox[2]) * 0.5;
            let cy = (bbox[1] + bbox[3]) * 0.5;
            let r = (w_pt.min(h_pt) * 0.18).clamp(10.0, 28.0);
            let badge_ops = crate::preset_shapes::ellipse_ops(cx, cy, r, r, true);
            ctx.cmds.push(SceneCmd::FillPath {
                ops: badge_ops,
                fill: FillStyle::Solid(Rgba::new(0x0F, 0x17, 0x2A, 178)),
                bbox_pt: [cx - r, cy - r, cx + r, cy + r],
                tag: Some("media_play_badge".to_string()),
            });
            let tri = vec![
                PathOp::MoveTo(cx - r * 0.30, cy - r * 0.42),
                PathOp::LineTo(cx + r * 0.48, cy),
                PathOp::LineTo(cx - r * 0.30, cy + r * 0.42),
                PathOp::Close,
            ];
            ctx.cmds.push(SceneCmd::FillPath {
                ops: tri,
                fill: FillStyle::Solid(Rgba::WHITE),
                bbox_pt: [cx - r * 0.35, cy - r * 0.45, cx + r * 0.5, cy + r * 0.45],
                tag: Some(match mk {
                    MediaKind::Video => "media_play_icon".to_string(),
                    MediaKind::Audio => "media_audio_icon".to_string(),
                }),
            });
        }
    }

    // Optional border stroke on picture
    if let Some(ref ln) = pic.line
        && let Some(st) = resolve_line(ln, None, ctx.theme, ctx.clr_map)
    {
        let border_ops = clip_ops
            .clone()
            .unwrap_or_else(|| transform_ops(&rect_path_ops(0.0, 0.0, w_pt, h_pt), total_tf));
        ctx.cmds.push(SceneCmd::StrokePath {
            ops: border_ops,
            stroke: st,
            tag: Some(format!("pic_border_{}", pic.id)),
        });
    }

    for _ in 0..pic_effects.len() {
        ctx.cmds.push(SceneCmd::PopEffectLayer);
    }

    ctx.images_meta.push(LaidOutImageSummary {
        id: pic.id.clone(),
        name: pic.name.clone(),
        media_key: pic.media_key.clone(),
        bbox_pt: bbox,
        width_pt: (bbox[2] - bbox[0]).max(0.0),
        height_pt: (bbox[3] - bbox[1]).max(0.0),
        crop: pic.src_rect,
        alpha: pic.alpha,
        grayscale: pic.grayscale,
        has_clip_mask: clip_ops.is_some(),
    });
}

fn compile_group(
    grp: &GroupNode,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
    resolve_inheritance: bool,
) {
    let child_tf = group_child_transform(parent_tf, &grp.xfrm);
    for child in &grp.children {
        compile_element(child, child_tf, ctx, fonts, resolve_inheritance);
    }
}

#[derive(Default)]
struct ResolvedTableCellStyle<'a> {
    fill: Option<&'a PptxFill>,
    bdr_t: Option<&'a PptxLine>,
    bdr_r: Option<&'a PptxLine>,
    bdr_b: Option<&'a PptxLine>,
    bdr_l: Option<&'a PptxLine>,
    bdr_tl2br: Option<&'a PptxLine>,
    bdr_bl2tr: Option<&'a PptxLine>,
    text_color: Option<&'a ColorSpec>,
    bold: Option<bool>,
    italic: Option<bool>,
}

#[allow(clippy::too_many_arguments)]
fn resolve_table_cell_style<'a>(
    style_def: &'a TableStyleDef,
    tbl: &TableNode,
    ri: usize,
    r_end: usize,
    n_rows: usize,
    ci: usize,
    c_end: usize,
    n_cols: usize,
) -> ResolvedTableCellStyle<'a> {
    let mut res = ResolvedTableCellStyle::default();
    let mut apply_part = |part: &'a TablePartStyle,
                          is_top_outer: bool,
                          is_bot_outer: bool,
                          is_left_outer: bool,
                          is_right_outer: bool| {
        if let Some(ref f) = part.fill {
            res.fill = Some(f);
        }
        if let Some(ref c) = part.text_color {
            res.text_color = Some(c);
        }
        if part.bold.is_some() {
            res.bold = part.bold;
        }
        if part.italic.is_some() {
            res.italic = part.italic;
        }
        let top_ln = if is_top_outer {
            part.tc_bdr_t.as_ref()
        } else {
            part.tc_bdr_inside_h.as_ref().or(part.tc_bdr_t.as_ref())
        };
        let bot_ln = if is_bot_outer {
            part.tc_bdr_b.as_ref()
        } else {
            part.tc_bdr_inside_h.as_ref().or(part.tc_bdr_b.as_ref())
        };
        let left_ln = if is_left_outer {
            part.tc_bdr_l.as_ref()
        } else {
            part.tc_bdr_inside_v.as_ref().or(part.tc_bdr_l.as_ref())
        };
        let right_ln = if is_right_outer {
            part.tc_bdr_r.as_ref()
        } else {
            part.tc_bdr_inside_v.as_ref().or(part.tc_bdr_r.as_ref())
        };
        if top_ln.is_some() {
            res.bdr_t = top_ln;
        }
        if bot_ln.is_some() {
            res.bdr_b = bot_ln;
        }
        if left_ln.is_some() {
            res.bdr_l = left_ln;
        }
        if right_ln.is_some() {
            res.bdr_r = right_ln;
        }
        if part.tc_bdr_tl2br.is_some() {
            res.bdr_tl2br = part.tc_bdr_tl2br.as_ref();
        }
        if part.tc_bdr_bl2tr.is_some() {
            res.bdr_bl2tr = part.tc_bdr_bl2tr.as_ref();
        }
    };

    let is_first_row = tbl.first_row && ri == 0;
    let is_last_row = tbl.last_row && r_end == n_rows && !(tbl.first_row && n_rows == 1);
    let is_first_col = tbl.first_col && ci == 0;
    let is_last_col = tbl.last_col && c_end == n_cols && !(tbl.first_col && n_cols == 1);

    // 1. wholeTbl
    if let Some(ref p) = style_def.whole_tbl {
        apply_part(p, ri == 0, r_end == n_rows, ci == 0, c_end == n_cols);
    }
    // 2. Column banding (`band1V` / `band2V`)
    if tbl.band_col && !is_first_col && !is_last_col {
        let data_col = if tbl.first_col {
            ci.saturating_sub(1)
        } else {
            ci
        };
        let part_opt = if data_col % 2 == 0 {
            style_def.band1_v.as_ref()
        } else {
            style_def.band2_v.as_ref()
        };
        if let Some(p) = part_opt {
            apply_part(p, true, true, true, true);
        }
    }
    // 3. Row banding (`band1H` / `band2H`)
    if tbl.band_row && !is_first_row && !is_last_row {
        let data_row = if tbl.first_row {
            ri.saturating_sub(1)
        } else {
            ri
        };
        let part_opt = if data_row % 2 == 0 {
            style_def.band1_h.as_ref()
        } else {
            style_def.band2_h.as_ref()
        };
        if let Some(p) = part_opt {
            apply_part(p, true, true, true, true);
        }
    }
    // 4. firstCol / lastCol
    if is_first_col && let Some(ref p) = style_def.first_col {
        apply_part(p, ri == 0, r_end == n_rows, true, true);
    }
    if is_last_col && let Some(ref p) = style_def.last_col {
        apply_part(p, ri == 0, r_end == n_rows, true, true);
    }
    // 5. firstRow / lastRow
    if is_first_row && let Some(ref p) = style_def.first_row {
        apply_part(p, true, true, ci == 0, c_end == n_cols);
    }
    if is_last_row && let Some(ref p) = style_def.last_row {
        apply_part(p, true, true, ci == 0, c_end == n_cols);
    }
    // 6. Four corner cells (NW / NE / SW / SE — highest style-table priority below explicit cell props)
    if is_first_row
        && is_first_col
        && let Some(ref p) = style_def.nw_cell
    {
        apply_part(p, true, true, true, true);
    }
    if is_first_row
        && is_last_col
        && let Some(ref p) = style_def.ne_cell
    {
        apply_part(p, true, true, true, true);
    }
    if is_last_row
        && is_first_col
        && let Some(ref p) = style_def.sw_cell
    {
        apply_part(p, true, true, true, true);
    }
    if is_last_row
        && is_last_col
        && let Some(ref p) = style_def.se_cell
    {
        apply_part(p, true, true, true, true);
    }
    res
}

/// Non-inset table cell border half-width outward expansion quantized to Twips (`635 EMU = 1 Twip = 0.05 pt`):
/// `ext_twip = floor(floor(width_emu * 0.5) / 635.0 + 0.5)` (`CellVisual::getBorderExt`).
pub(crate) fn table_border_ext_pt(width_emu: i64, is_inset: bool) -> f64 {
    if is_inset || width_emu <= 0 {
        return 0.0;
    }
    let half_emu = (width_emu as f64 * 0.5).floor();
    let ext_twip = (half_emu / 635.0 + 0.5).floor();
    ext_twip * 0.05
}

fn compile_table(
    tbl: &TableNode,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
) {
    let (frame_tf, frame_w, _frame_h) = shape_local_to_slide(parent_tf, &tbl.xfrm);
    let n_rows = tbl.rows.len();
    let n_cols = tbl
        .grid_cols_emu
        .len()
        .max(tbl.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0));
    if n_rows == 0 || n_cols == 0 {
        return;
    }

    // Column widths from a:gridCol (or evenly split across frame_w)
    let mut col_widths: Vec<f64> = if !tbl.grid_cols_emu.is_empty() {
        tbl.grid_cols_emu
            .iter()
            .map(|&w| emu_to_pt(w).max(8.0))
            .collect()
    } else {
        vec![(frame_w / n_cols as f64).max(16.0); n_cols]
    };
    while col_widths.len() < n_cols {
        col_widths.push(72.0);
    }

    let mut col_x: Vec<f64> = Vec::with_capacity(n_cols + 1);
    let mut acc_x = 0.0;
    for &cw in &col_widths {
        col_x.push(acc_x);
        acc_x += cw;
    }
    col_x.push(acc_x);

    // Resolve tableStyleId from ppt/tableStyles.xml (case-insensitive GUID match) before Pass 1
    // so Pass 1 auto row-height probing uses the exact same bold/font inheritance as Pass 2.
    let matched_style: Option<&TableStyleDef> = tbl
        .style_id
        .as_deref()
        .and_then(|sid| ctx.doc.table_styles.get(&sid.trim().to_ascii_uppercase()));

    let build_cell_tx_levels = |styled: Option<&ResolvedTableCellStyle<'_>>,
                                is_accent_cell: bool|
     -> Option<TextStyleLevels> {
        if let Some(st) = styled {
            if st.text_color.is_some() || st.bold.is_some() || st.italic.is_some() {
                Some(TextStyleLevels {
                    def_ppr: Some(ParaProps {
                        def_rpr: RunProps {
                            color: st.text_color.cloned(),
                            bold: st.bold,
                            italic: st.italic,
                            ..RunProps::default()
                        },
                        ..ParaProps::default()
                    }),
                    levels: HashMap::new(),
                })
            } else {
                None
            }
        } else if tbl.style_id.is_some() && is_accent_cell {
            Some(TextStyleLevels {
                def_ppr: Some(ParaProps {
                    def_rpr: RunProps {
                        color: Some(crate::model::ColorSpec::srgb(Rgba::WHITE)),
                        bold: Some(true),
                        ..RunProps::default()
                    },
                    ..ParaProps::default()
                }),
                levels: HashMap::new(),
            })
        } else {
            None
        }
    };

    // Pass 1: compute auto row heights by measuring each cell's wrapped text height
    let mut row_heights: Vec<f64> = tbl
        .rows
        .iter()
        .map(|r| emu_to_pt(r.height_emu).max(16.0))
        .collect();

    for (ri, row) in tbl.rows.iter().enumerate() {
        for (ci, cell) in row.cells.iter().enumerate() {
            if cell.h_merge || cell.v_merge || ci >= n_cols {
                continue;
            }
            let c_end = (ci + cell.grid_span).min(n_cols);
            let span_w = (col_x[c_end] - col_x[ci]).max(8.0);
            let r_end = (ri + cell.row_span).min(n_rows);

            let styled = matched_style
                .map(|sd| resolve_table_cell_style(sd, tbl, ri, r_end, n_rows, ci, c_end, n_cols));
            let is_first_row = tbl.first_row && ri == 0;
            let is_last_row = tbl.last_row && r_end == n_rows && !(tbl.first_row && n_rows == 1);
            let is_first_col = tbl.first_col && ci == 0;
            let is_last_col = tbl.last_col && c_end == n_cols && !(tbl.first_col && n_cols == 1);
            let is_accent_cell = is_first_row || is_last_row || is_first_col || is_last_col;
            let style_tx_levels = build_cell_tx_levels(styled.as_ref(), is_accent_cell);
            let probe_ctx = InheritedShapeContext {
                default_text_style: Some(&ctx.doc.default_text_style),
                master_tx_style: style_tx_levels.as_ref(),
                ..InheritedShapeContext::default()
            };

            let mut body_pr = cell.text_body.body_pr.clone();
            body_pr.l_ins_emu = cell.mar_l_emu.or(body_pr.l_ins_emu).or(Some(91440));
            body_pr.r_ins_emu = cell.mar_r_emu.or(body_pr.r_ins_emu).or(Some(91440));
            body_pr.t_ins_emu = cell.mar_t_emu.or(body_pr.t_ins_emu).or(Some(45720));
            body_pr.b_ins_emu = cell.mar_b_emu.or(body_pr.b_ins_emu).or(Some(45720));
            body_pr.wrap = Some(TextWrap::Square);

            let t_ins = emu_to_pt(body_pr.t_ins_emu.unwrap_or(45720));
            let b_ins = emu_to_pt(body_pr.b_ins_emu.unwrap_or(45720));

            let probe = layout_text_body(
                &tbl.id,
                &cell.text_body,
                &body_pr,
                &probe_ctx,
                span_w,
                1000.0,
                Affine2D::identity(),
                ctx.theme,
                ctx.clr_map,
                fonts,
            );
            let req_h = probe.content_height_pt + t_ins + b_ins;
            let cur_span_h: f64 = row_heights[ri..r_end].iter().sum();
            if req_h > cur_span_h {
                let extra = req_h - cur_span_h;
                row_heights[r_end - 1] += extra;
            }
        }
    }

    let mut row_y: Vec<f64> = Vec::with_capacity(n_rows + 1);
    let mut acc_y = 0.0;
    for &rh in &row_heights {
        row_y.push(acc_y);
        acc_y += rh;
    }
    row_y.push(acc_y);

    // Built-in PowerPoint Medium Style 2 - Accent 1 fallback when ppt/tableStyles.xml omits the GUID definition
    let accent_fill = ctx
        .theme
        .color_scheme
        .get("accent1")
        .copied()
        .unwrap_or(Rgba::rgb(0x4F, 0x81, 0xBD));
    let blend_white = |c: Rgba, factor: f64| -> Rgba {
        let r = (f64::from(c.r) * factor + 255.0 * (1.0 - factor))
            .round()
            .clamp(0.0, 255.0) as u8;
        let g = (f64::from(c.g) * factor + 255.0 * (1.0 - factor))
            .round()
            .clamp(0.0, 255.0) as u8;
        let b = (f64::from(c.b) * factor + 255.0 * (1.0 - factor))
            .round()
            .clamp(0.0, 255.0) as u8;
        Rgba::rgb(r, g, b)
    };
    let band_dark = blend_white(accent_fill, 0.27);
    let band_light = blend_white(accent_fill, 0.13);

    // Pass 2: render cells (fill, borders, text)
    for (ri, row) in tbl.rows.iter().enumerate() {
        for (ci, cell) in row.cells.iter().enumerate() {
            if cell.h_merge || cell.v_merge || ci >= n_cols {
                continue;
            }
            let c_end = (ci + cell.grid_span).min(n_cols);
            let r_end = (ri + cell.row_span).min(n_rows);
            let cx = col_x[ci];
            let cy = row_y[ri];
            let cw = (col_x[c_end] - cx).max(1.0);
            let ch = (row_y[r_end] - cy).max(1.0);

            let cell_tf = frame_tf.multiply(Affine2D::translate(cx, cy));
            let cell_ops = transform_ops(&rect_path_ops(0.0, 0.0, cw, ch), cell_tf);
            let cell_bb = compute_path_bbox(&cell_ops);

            let styled = matched_style
                .map(|sd| resolve_table_cell_style(sd, tbl, ri, r_end, n_rows, ci, c_end, n_cols));

            let is_first_row = tbl.first_row && ri == 0;
            let is_last_row = tbl.last_row && r_end == n_rows && !(tbl.first_row && n_rows == 1);
            let is_first_col = tbl.first_col && ci == 0;
            let is_last_col = tbl.last_col && c_end == n_cols && !(tbl.first_col && n_cols == 1);
            let is_accent_cell = is_first_row || is_last_row || is_first_col || is_last_col;

            // Cell fill: explicit cell fill -> tableStyles.xml fill -> built-in Office Accent1 style
            let raw_cell_fill = cell
                .fill
                .as_ref()
                .or_else(|| styled.as_ref().and_then(|st| st.fill));
            if let Some(PptxFill::Blip {
                media_key,
                crop,
                alpha,
                grayscale,
                bilevel_thresh,
                lum_bright,
                lum_contrast,
                clr_change,
                duotone,
                clr_repl,
                alpha_bilevel_thresh,
                tile,
            }) = raw_cell_fill
            {
                let (img_bbox, img_tf) = if crate::geometry::is_pure_translation(cell_tf) {
                    (cell_bb, Affine2D::identity())
                } else {
                    ([0.0, 0.0, cw, ch], cell_tf)
                };
                let effects = resolve_blip_effects(
                    *bilevel_thresh,
                    *lum_bright,
                    *lum_contrast,
                    clr_change.as_deref(),
                    duotone.as_deref(),
                    clr_repl.as_deref(),
                    *alpha_bilevel_thresh,
                    ctx.theme,
                    ctx.clr_map,
                );
                let (effective_key, effective_crop) = resolve_blip_media_and_crop(
                    media_key,
                    *crop,
                    effects,
                    tile.as_deref(),
                    cw,
                    ch,
                    &ctx.doc.media,
                    ctx.derived_media,
                );
                ctx.cmds.push(SceneCmd::DrawImage {
                    bbox_pt: img_bbox,
                    transform: img_tf,
                    crop: effective_crop,
                    alpha: *alpha,
                    grayscale: *grayscale,
                    clip_ops: None,
                    media_key: effective_key,
                });
            } else {
                let fill = if let Some(ref f) = cell.fill {
                    resolve_fill(f, ctx.theme, ctx.clr_map)
                } else if let Some(ref st) = styled {
                    st.fill
                        .map(|f| resolve_fill(f, ctx.theme, ctx.clr_map))
                        .unwrap_or(FillStyle::None)
                } else if tbl.style_id.is_some() {
                    if is_accent_cell {
                        FillStyle::Solid(accent_fill)
                    } else {
                        let data_row = if tbl.first_row {
                            ri.saturating_sub(1)
                        } else {
                            ri
                        };
                        let data_col = if tbl.first_col {
                            ci.saturating_sub(1)
                        } else {
                            ci
                        };
                        let hit_band_h = tbl.band_row && data_row % 2 == 0;
                        let hit_band_v = tbl.band_col && data_col % 2 == 0;
                        if hit_band_h || hit_band_v {
                            FillStyle::Solid(band_dark)
                        } else {
                            FillStyle::Solid(band_light)
                        }
                    }
                } else {
                    FillStyle::None
                };
                if !matches!(fill, FillStyle::None) {
                    ctx.cmds.push(SceneCmd::FillPath {
                        ops: cell_ops,
                        fill,
                        bbox_pt: cell_bb,
                        tag: Some(format!("tbl_cell_{}_{}_{}", tbl.id, ri, ci)),
                    });
                }
            }

            // Cell borders (top, right, bottom, left)
            let edges = [
                (
                    0.0,
                    0.0,
                    cw,
                    0.0,
                    cell.ln_t
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_t)),
                    if is_last_row { 2.25 } else { 1.0 },
                ),
                (
                    cw,
                    0.0,
                    cw,
                    ch,
                    cell.ln_r
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_r)),
                    1.0,
                ),
                (
                    0.0,
                    ch,
                    cw,
                    ch,
                    cell.ln_b
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_b)),
                    if is_first_row { 2.25 } else { 1.0 },
                ),
                (
                    0.0,
                    0.0,
                    0.0,
                    ch,
                    cell.ln_l
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_l)),
                    1.0,
                ),
            ];
            for (x0, y0, x1, y1, ln_opt, default_w) in edges {
                let st_opt = match ln_opt {
                    Some(ln) => resolve_line(ln, None, ctx.theme, ctx.clr_map).map(|mut st| {
                        let is_inset = ln.align.as_deref() == Some("in");
                        if !is_inset && let Some(w_emu) = ln.width_emu {
                            let ext_pt = table_border_ext_pt(w_emu, false);
                            if ext_pt > 0.0 {
                                st.width_pt = (ext_pt * 2.0).max(0.25);
                            }
                        }
                        st
                    }),
                    None if matched_style.is_some() => None,
                    None => Some(StrokeStyle {
                        color: Rgba::WHITE,
                        width_pt: default_w,
                        dash: Vec::new(),
                        round_cap: false,
                    }),
                };
                if let Some(stroke) = st_opt {
                    let p0 = cell_tf.transform_point(x0, y0);
                    let p1 = cell_tf.transform_point(x1, y1);
                    ctx.cmds.push(SceneCmd::StrokePath {
                        ops: vec![PathOp::MoveTo(p0.0, p0.1), PathOp::LineTo(p1.0, p1.1)],
                        stroke,
                        tag: Some(format!("tbl_border_{}_{}_{}", tbl.id, ri, ci)),
                    });
                }
            }

            // Diagonal cell borders (`<a:lnTlToBr>` and `<a:lnBlToTr>`)
            let diagonals = [
                (
                    0.0,
                    0.0,
                    cw,
                    ch,
                    cell.ln_tl_to_br
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_tl2br)),
                ),
                (
                    0.0,
                    ch,
                    cw,
                    0.0,
                    cell.ln_bl_to_tr
                        .as_ref()
                        .or_else(|| styled.as_ref().and_then(|s| s.bdr_bl2tr)),
                ),
            ];
            for (x0, y0, x1, y1, diag_ln) in diagonals {
                if let Some(ln) = diag_ln
                    && let Some(mut stroke) = resolve_line(ln, None, ctx.theme, ctx.clr_map)
                {
                    let is_inset = ln.align.as_deref() == Some("in");
                    if !is_inset && let Some(w_emu) = ln.width_emu {
                        let ext_pt = table_border_ext_pt(w_emu, false);
                        if ext_pt > 0.0 {
                            stroke.width_pt = (ext_pt * 2.0).max(0.25);
                        }
                    }
                    let p0 = cell_tf.transform_point(x0, y0);
                    let p1 = cell_tf.transform_point(x1, y1);
                    ctx.cmds.push(SceneCmd::StrokePath {
                        ops: vec![PathOp::MoveTo(p0.0, p0.1), PathOp::LineTo(p1.0, p1.1)],
                        stroke,
                        tag: Some(format!("tbl_diag_{}_{}_{}", tbl.id, ri, ci)),
                    });
                }
            }

            // Cell text layout (inject tableStyles.xml or built-in Office header/col bold white text)
            let style_tx_levels = build_cell_tx_levels(styled.as_ref(), is_accent_cell);
            let cell_ctx = InheritedShapeContext {
                default_text_style: Some(&ctx.doc.default_text_style),
                master_tx_style: style_tx_levels.as_ref(),
                ..InheritedShapeContext::default()
            };

            let mut body_pr = cell.text_body.body_pr.clone();
            body_pr.l_ins_emu = cell.mar_l_emu.or(body_pr.l_ins_emu).or(Some(91440));
            body_pr.r_ins_emu = cell.mar_r_emu.or(body_pr.r_ins_emu).or(Some(91440));
            body_pr.t_ins_emu = cell.mar_t_emu.or(body_pr.t_ins_emu).or(Some(45720));
            body_pr.b_ins_emu = cell.mar_b_emu.or(body_pr.b_ins_emu).or(Some(45720));
            body_pr.anchor = cell.anchor.or(body_pr.anchor).or(Some(TextAnchor::Top));
            body_pr.wrap = Some(TextWrap::Square);

            let res = layout_text_body(
                &format!("{}_r{}_c{}", tbl.id, ri, ci),
                &cell.text_body,
                &body_pr,
                &cell_ctx,
                cw,
                ch,
                cell_tf,
                ctx.theme,
                ctx.clr_map,
                fonts,
            );
            ctx.cmds.extend(res.cmds);
            ctx.lines_meta.extend(res.lines);
        }
    }

    let tbl_bbox = transformed_rect_bbox(frame_tf, acc_x, acc_y);
    ctx.tables_meta.push(LaidOutTableSummary {
        id: tbl.id.clone(),
        name: tbl.name.clone(),
        bbox_pt: tbl_bbox,
        row_count: n_rows,
        col_count: n_cols,
        col_widths_pt: col_widths,
        row_heights_pt: row_heights,
    });
}

fn compile_chart(
    ch: &ChartNode,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
) {
    let (frame_tf, w_pt, h_pt) = shape_local_to_slide(parent_tf, &ch.xfrm);
    let bbox = transformed_rect_bbox(frame_tf, w_pt, h_pt);
    let bw = (bbox[2] - bbox[0]).max(1.0);
    let bh = (bbox[3] - bbox[1]).max(1.0);
    let defaults = oxpage_chart::DEFAULT_CHART_PALETTE;
    let theme_accents = [
        ctx.theme
            .color_scheme
            .get("accent1")
            .copied()
            .unwrap_or(defaults[0]),
        ctx.theme
            .color_scheme
            .get("accent2")
            .copied()
            .unwrap_or(defaults[1]),
        ctx.theme
            .color_scheme
            .get("accent3")
            .copied()
            .unwrap_or(defaults[2]),
        ctx.theme
            .color_scheme
            .get("accent4")
            .copied()
            .unwrap_or(defaults[3]),
        ctx.theme
            .color_scheme
            .get("accent5")
            .copied()
            .unwrap_or(defaults[4]),
        ctx.theme
            .color_scheme
            .get("accent6")
            .copied()
            .unwrap_or(defaults[5]),
    ];
    let has_bg_img = if let Some(ref bg_path) = ch.bg_image_path
        && ctx.doc.media.contains_key(bg_path)
    {
        ctx.cmds.push(SceneCmd::DrawImage {
            media_key: bg_path.clone(),
            bbox_pt: bbox,
            transform: Affine2D::identity(),
            crop: [0.0; 4],
            alpha: 1.0,
            grayscale: false,
            clip_ops: None,
        });
        true
    } else {
        false
    };
    let scale_guard = (bh / 300.0).clamp(0.55, 1.0);
    let opts = oxpage_chart::ChartRenderOptions {
        theme_accents: Some(theme_accents),
        base_font_pt: 18.0 * scale_guard,
        title_font_pt: 21.6 * scale_guard,
        draw_outer_border: false,
        transparent_bg: has_bg_img,
    };
    let chart_cmds = oxpage_chart::render_chart_to_scene_with_options(
        &ch.model,
        [bbox[0], bbox[1], bw, bh],
        &opts,
        fonts,
    );
    ctx.cmds.extend(chart_cmds);

    ctx.charts_meta.push(LaidOutChartSummary {
        id: ch.id.clone(),
        name: ch.name.clone(),
        bbox_pt: bbox,
        title: ch.model.title.clone(),
        primary_kind: format!("{:?}", ch.model.primary_kind),
        series_count: ch.model.series.len(),
    });
}

fn compile_smartart(
    sa: &SmartArtNode,
    parent_tf: Affine2D,
    ctx: &mut SlideCompileCtx<'_>,
    fonts: &mut FontManager,
) {
    let (frame_tf, _w_pt, _h_pt) = shape_local_to_slide(parent_tf, &sa.xfrm);
    for child in &sa.fallback_elements {
        compile_element(child, frame_tf, ctx, fonts, false);
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct ResolvedBlipEffects {
    bilevel_thresh: Option<f32>,
    lum_bright: f32,
    lum_contrast: f32,
    clr_change: Option<(Rgba, Rgba)>,
    duotone: Option<(Rgba, Rgba)>,
    clr_repl: Option<Rgba>,
    alpha_bilevel_thresh: Option<f32>,
}

impl ResolvedBlipEffects {
    fn is_noop(&self) -> bool {
        self.bilevel_thresh.is_none()
            && self.lum_bright.abs() <= 1e-4
            && self.lum_contrast.abs() <= 1e-4
            && self.clr_change.is_none()
            && self.duotone.is_none()
            && self.clr_repl.is_none()
            && self.alpha_bilevel_thresh.is_none()
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_blip_effects(
    bilevel_thresh: Option<f32>,
    lum_bright: f32,
    lum_contrast: f32,
    clr_change: Option<&(ColorSpec, ColorSpec)>,
    duotone: Option<&(ColorSpec, ColorSpec)>,
    clr_repl: Option<&ColorSpec>,
    alpha_bilevel_thresh: Option<f32>,
    theme: &ThemeData,
    clr_map: &HashMap<String, String>,
) -> ResolvedBlipEffects {
    ResolvedBlipEffects {
        bilevel_thresh,
        lum_bright,
        lum_contrast,
        clr_change: clr_change.map(|(f, t)| {
            (
                resolve_color(f, theme, clr_map),
                resolve_color(t, theme, clr_map),
            )
        }),
        duotone: duotone.map(|(c0, c1)| {
            (
                resolve_color(c0, theme, clr_map),
                resolve_color(c1, theme, clr_map),
            )
        }),
        clr_repl: clr_repl.map(|c| resolve_color(c, theme, clr_map)),
        alpha_bilevel_thresh,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_blip_media_and_crop(
    media_key: &str,
    crop: [f64; 4],
    effects: ResolvedBlipEffects,
    tile: Option<&TileFillProps>,
    w_pt: f64,
    h_pt: f64,
    doc_media: &HashMap<String, Vec<u8>>,
    derived_media: &mut HashMap<String, Vec<u8>>,
) -> (String, [f64; 4]) {
    let transformed_key =
        resolve_transformed_media_key(media_key, effects, doc_media.get(media_key), derived_media);
    let Some(tile_props) = tile else {
        return (transformed_key, crop);
    };
    let tiled_key = resolve_tiled_media_key(
        &transformed_key,
        tile_props,
        crop,
        w_pt,
        h_pt,
        doc_media,
        derived_media,
    );
    if tiled_key != transformed_key {
        (tiled_key, [0.0; 4])
    } else {
        (transformed_key, crop)
    }
}

fn resolve_transformed_media_key(
    media_key: &str,
    effects: ResolvedBlipEffects,
    raw_bytes: Option<&Vec<u8>>,
    derived_media: &mut HashMap<String, Vec<u8>>,
) -> String {
    if effects.is_noop() {
        return media_key.to_string();
    }
    let cc_tag = match effects.clr_change {
        Some((f, t)) => format!(
            "_cc{:02x}{:02x}{:02x}_{:02x}{:02x}{:02x}{:02x}",
            f.r, f.g, f.b, t.r, t.g, t.b, t.a
        ),
        None => String::new(),
    };
    let dt_tag = match effects.duotone {
        Some((c0, c1)) => format!(
            "_dt{:02x}{:02x}{:02x}_{:02x}{:02x}{:02x}",
            c0.r, c0.g, c0.b, c1.r, c1.g, c1.b
        ),
        None => String::new(),
    };
    let cr_tag = match effects.clr_repl {
        Some(c) => format!("_cr{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a),
        None => String::new(),
    };
    let ab_tag = match effects.alpha_bilevel_thresh {
        Some(t) => format!("_ab{}", (t * 100000.0).round() as i32),
        None => String::new(),
    };
    let derived_key = format!(
        "{}#bl{}_b{}_c{}{}{}{}{}",
        media_key,
        effects
            .bilevel_thresh
            .map(|t| (t * 100000.0).round() as i32)
            .unwrap_or(-1),
        (effects.lum_bright * 100000.0).round() as i32,
        (effects.lum_contrast * 100000.0).round() as i32,
        cc_tag,
        dt_tag,
        cr_tag,
        ab_tag,
    );
    if !derived_media.contains_key(&derived_key)
        && let Some(raw) = raw_bytes
        && let Some(transformed) = transform_image_effects(raw, effects)
    {
        derived_media.insert(derived_key.clone(), transformed);
    }
    if derived_media.contains_key(&derived_key) {
        derived_key
    } else {
        media_key.to_string()
    }
}

/// Apply DrawingML `<a:clrChange>`, `<a:lum>`, `<a:duotone>`, `<a:clrRepl>`,
/// `<a:biLevel>`, and `<a:alphaBiLevel>` pixel transforms to any supported image format
/// (JPEG, PNG, GIF, BMP, WebP), returning an RGBA PNG byte buffer.
fn transform_image_effects(raw_bytes: &[u8], effects: ResolvedBlipEffects) -> Option<Vec<u8>> {
    let dyn_img = image::load_from_memory(raw_bytes).ok()?;
    let mut rgba = dyn_img.to_rgba8();
    let has_lum = effects.lum_bright.abs() > 1e-4 || effects.lum_contrast.abs() > 1e-4;
    let b_f = f64::from(effects.lum_bright);
    let c_f = f64::from(effects.lum_contrast);
    let slope = if c_f >= 0.0 {
        1.0 / (1.0 - c_f.min(0.99))
    } else {
        1.0 + c_f.max(-1.0)
    };
    let apply_lum_ch = |ch: u8| -> u8 {
        let v = f64::from(ch) / 255.0;
        let out = (v - 0.5 * (1.0 - b_f)) * slope + 0.5 * (1.0 + b_f);
        (out * 255.0).round().clamp(0.0, 255.0) as u8
    };

    // Per-channel tolerance for `<a:clrChange>` ("Set Transparent Color"): handles
    // both exact lossless PNGs and lossy JPEG background ringing (~18/255).
    const CLR_CHANGE_TOL: i16 = 18;

    for px in rgba.pixels_mut() {
        let mut r = px[0];
        let mut g = px[1];
        let mut b = px[2];
        let mut a = px[3];

        if let Some((from, to)) = effects.clr_change
            && (i16::from(r) - i16::from(from.r)).abs() <= CLR_CHANGE_TOL
            && (i16::from(g) - i16::from(from.g)).abs() <= CLR_CHANGE_TOL
            && (i16::from(b) - i16::from(from.b)).abs() <= CLR_CHANGE_TOL
        {
            r = to.r;
            g = to.g;
            b = to.b;
            a = ((u16::from(a) * u16::from(to.a)) / 255) as u8;
        }
        if has_lum {
            r = apply_lum_ch(r);
            g = apply_lum_ch(g);
            b = apply_lum_ch(b);
        }
        if let Some((c0, c1)) = effects.duotone {
            let lum = ((0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b))
                / 255.0)
                .clamp(0.0, 1.0);
            let lerp = |s: u8, h: u8| -> u8 {
                (f64::from(s) * (1.0 - lum) + f64::from(h) * lum)
                    .round()
                    .clamp(0.0, 255.0) as u8
            };
            r = lerp(c0.r, c1.r);
            g = lerp(c0.g, c1.g);
            b = lerp(c0.b, c1.b);
        }
        if let Some(target) = effects.clr_repl {
            r = target.r;
            g = target.g;
            b = target.b;
            a = ((u16::from(a) * u16::from(target.a)) / 255) as u8;
        }
        if let Some(thresh) = effects.bilevel_thresh {
            let lum =
                (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) / 255.0;
            let v = if lum >= f64::from(thresh) { 255u8 } else { 0u8 };
            r = v;
            g = v;
            b = v;
        }
        if let Some(thresh) = effects.alpha_bilevel_thresh {
            let af = f32::from(a) / 255.0;
            a = if af >= thresh { 255u8 } else { 0u8 };
        }
        px[0] = r;
        px[1] = g;
        px[2] = b;
        px[3] = a;
    }

    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

/// Tile a decoded RGBA image across a shape's dimensions per ECMA-376 §20.1.8.58 (`<a:tile>`),
/// honoring `sx`/`sy` scale factors, `tx`/`ty` EMU offsets, `flip` (`none`/`x`/`y`/`xy`),
/// and `algn` (`tl`, `t`, `tr`, `l`, `ctr`, `r`, `bl`, `b`, `br`).
fn resolve_tiled_media_key(
    base_media_key: &str,
    tile: &TileFillProps,
    crop: [f64; 4],
    w_pt: f64,
    h_pt: f64,
    doc_media: &HashMap<String, Vec<u8>>,
    derived_media: &mut HashMap<String, Vec<u8>>,
) -> String {
    if w_pt <= 0.1 || h_pt <= 0.1 {
        return base_media_key.to_string();
    }
    // Render tiled canvas at 144 DPI (2.0 px/pt), uniformly capped at 2048 px on the longest side.
    const BASE_PX_PER_PT: f64 = 2.0;
    const MAX_DIM_PX: f64 = 2048.0;
    let raw_w = (w_pt * BASE_PX_PER_PT).max(1.0);
    let raw_h = (h_pt * BASE_PX_PER_PT).max(1.0);
    let cap_scale = (MAX_DIM_PX / raw_w.max(raw_h)).min(1.0);
    let out_w = (raw_w * cap_scale).round().clamp(1.0, MAX_DIM_PX) as u32;
    let out_h = (raw_h * cap_scale).round().clamp(1.0, MAX_DIM_PX) as u32;
    let px_per_pt = BASE_PX_PER_PT * cap_scale;

    let tiled_key = format!(
        "{}#tile_{}x{}_tx{}_ty{}_sx{}_sy{}_f{}_a{}_cr{}_{}_{}_{}",
        base_media_key,
        out_w,
        out_h,
        tile.tx_emu,
        tile.ty_emu,
        (tile.sx * 100000.0).round() as i64,
        (tile.sy * 100000.0).round() as i64,
        tile.flip,
        tile.algn,
        (crop[0] * 10000.0).round() as i64,
        (crop[1] * 10000.0).round() as i64,
        (crop[2] * 10000.0).round() as i64,
        (crop[3] * 10000.0).round() as i64,
    );

    if !derived_media.contains_key(&tiled_key) {
        let raw_opt = derived_media
            .get(base_media_key)
            .or_else(|| doc_media.get(base_media_key));
        if let Some(raw_bytes) = raw_opt
            && let Some(png_bytes) =
                render_tiled_image(raw_bytes, tile, crop, out_w, out_h, px_per_pt)
        {
            derived_media.insert(tiled_key.clone(), png_bytes);
        }
    }

    if derived_media.contains_key(&tiled_key) {
        tiled_key
    } else {
        base_media_key.to_string()
    }
}

fn render_tiled_image(
    raw_bytes: &[u8],
    tile: &TileFillProps,
    crop: [f64; 4],
    out_w: u32,
    out_h: u32,
    px_per_pt: f64,
) -> Option<Vec<u8>> {
    let dyn_img = image::load_from_memory(raw_bytes).ok()?;
    let mut src_rgba = dyn_img.to_rgba8();
    let (orig_w, orig_h) = src_rgba.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return None;
    }

    // Apply positive srcRect crop to the tile before scaling/tiling.
    let cl = crop[0].clamp(0.0, 0.99);
    let ct = crop[1].clamp(0.0, 0.99);
    let cr = crop[2].clamp(0.0, 0.99);
    let cb = crop[3].clamp(0.0, 0.99);
    if (cl > 1e-4 || ct > 1e-4 || cr > 1e-4 || cb > 1e-4) && cl + cr < 0.99 && ct + cb < 0.99 {
        let x0 = (cl * f64::from(orig_w)).round() as u32;
        let y0 = (ct * f64::from(orig_h)).round() as u32;
        let cw = ((1.0 - cl - cr) * f64::from(orig_w)).round().max(1.0) as u32;
        let ch = ((1.0 - ct - cb) * f64::from(orig_h)).round().max(1.0) as u32;
        let cw = cw.min(orig_w.saturating_sub(x0)).max(1);
        let ch = ch.min(orig_h.saturating_sub(y0)).max(1);
        src_rgba = image::imageops::crop_imm(&src_rgba, x0, y0, cw, ch).to_image();
    }

    let (src_w, src_h) = src_rgba.dimensions();
    // At base 144 DPI (px_per_pt = 2.0), a 100% tile maps 1 source pixel to 1 canvas pixel.
    let rel_scale = px_per_pt / 2.0;
    let tw = (f64::from(src_w) * tile.sx * rel_scale)
        .round()
        .clamp(1.0, 2048.0) as u32;
    let th = (f64::from(src_h) * tile.sy * rel_scale)
        .round()
        .clamp(1.0, 2048.0) as u32;

    let tile_img = if tw != src_w || th != src_h {
        image::imageops::resize(&src_rgba, tw, th, image::imageops::FilterType::Triangle)
    } else {
        src_rgba
    };

    let tw_f = f64::from(tw);
    let th_f = f64::from(th);
    let out_w_f = f64::from(out_w);
    let out_h_f = f64::from(out_h);

    let origin_x = match tile.algn.as_str() {
        "t" | "ctr" | "b" => (out_w_f - tw_f) * 0.5,
        "tr" | "r" | "br" => out_w_f - tw_f,
        _ => 0.0,
    };
    let origin_y = match tile.algn.as_str() {
        "l" | "ctr" | "r" => (out_h_f - th_f) * 0.5,
        "bl" | "b" | "br" => out_h_f - th_f,
        _ => 0.0,
    };
    let ox = (origin_x + emu_to_pt(tile.tx_emu) * px_per_pt).round() as i64;
    let oy = (origin_y + emu_to_pt(tile.ty_emu) * px_per_pt).round() as i64;

    let flip_x = matches!(tile.flip.as_str(), "x" | "xy");
    let flip_y = matches!(tile.flip.as_str(), "y" | "xy");
    let tw_i = i64::from(tw);
    let th_i = i64::from(th);

    let mut canvas = image::RgbaImage::new(out_w, out_h);
    let tile_raw = tile_img.as_raw();
    let canvas_raw = canvas.as_mut();
    let tw_us = tw as usize;
    let out_w_us = out_w as usize;

    for y in 0..out_h {
        let ry = i64::from(y) - oy;
        let iy = ry.div_euclid(th_i);
        let mut sy = ry.rem_euclid(th_i) as u32;
        if flip_y && (iy & 1) != 0 {
            sy = th - 1 - sy;
        }
        let src_row_off = (sy as usize) * tw_us * 4;
        let dst_row_off = (y as usize) * out_w_us * 4;
        for x in 0..out_w {
            let rx = i64::from(x) - ox;
            let ix = rx.div_euclid(tw_i);
            let mut sx = rx.rem_euclid(tw_i) as u32;
            if flip_x && (ix & 1) != 0 {
                sx = tw - 1 - sx;
            }
            let sp = src_row_off + (sx as usize) * 4;
            let dp = dst_row_off + (x as usize) * 4;
            canvas_raw[dp..dp + 4].copy_from_slice(&tile_raw[sp..sp + 4]);
        }
    }

    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(canvas)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

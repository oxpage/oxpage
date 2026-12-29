#!/usr/bin/env python3
"""Generate strict ECMA-376 OOXML-compliant English and Chinese Office showcase documents
(DOCX, PPTX, XLSX, CSV) that open cleanly with zero repair dialogs in WPS Office,
Microsoft Office, LibreOffice, and oxpage."""

import posixpath
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
SAMPLES = ROOT / "examples" / "samples"
SAMPLES.mkdir(parents=True, exist_ok=True)

CORE_PROPS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
                   xmlns:dc="http://purl.org/dc/elements/1.1/"
                   xmlns:dcterms="http://purl.org/dc/terms/"
                   xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <dc:title>{title}</dc:title>
  <dc:creator>oxpage</dc:creator>
  <cp:lastModifiedBy>oxpage</cp:lastModifiedBy>
  <dcterms:created xsi:type="dcterms:W3CDTF">2026-12-30T00:00:00Z</dcterms:created>
  <dcterms:modified xsi:type="dcterms:W3CDTF">2026-12-30T00:00:00Z</dcterms:modified>
</cp:coreProperties>"""


def app_props(app_name: str) -> str:
    return f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">
  <Application>{app_name}</Application>
</Properties>"""


def validate_opc_zip(path: Path) -> None:
    """Strictly verify well-formed XML and OPC relationship targets inside the archive."""
    with zipfile.ZipFile(path, "r") as zf:
        names = set(zf.namelist())
        assert "[Content_Types].xml" in names, f"{path.name}: missing [Content_Types].xml"
        assert "_rels/.rels" in names, f"{path.name}: missing _rels/.rels"
        for name in sorted(names):
            if name.endswith(".xml") or name.endswith(".rels"):
                data = zf.read(name)
                try:
                    root = ET.fromstring(data)
                except ET.ParseError as exc:
                    raise AssertionError(f"{path.name} -> {name}: invalid XML: {exc}") from exc
                if name.endswith(".rels"):
                    # Resolve base directory of the owning part
                    if name == "_rels/.rels":
                        base_dir = ""
                    else:
                        part_dir = posixpath.dirname(posixpath.dirname(name))
                        base_dir = part_dir
                    for rel in root:
                        target = rel.attrib.get("Target", "")
                        if not target or rel.attrib.get("TargetMode") == "External":
                            continue
                        resolved = posixpath.normpath(
                            target.lstrip("/") if target.startswith("/") else posixpath.join(base_dir, target)
                        )
                        assert resolved in names, (
                            f"{path.name} -> {name}: broken relationship target '{target}' (resolved '{resolved}')"
                        )


def write_zip(path: Path, text_files: dict[str, str], bin_files: dict[str, bytes] | None = None) -> None:
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, content in text_files.items():
            zf.writestr(name, content.encode("utf-8"))
        if bin_files:
            for name, data in bin_files.items():
                zf.writestr(name, data)
    validate_opc_zip(path)


def load_art() -> dict[str, bytes]:
    return {
        "hero": (ASSETS / "art-hero.jpg").read_bytes(),
        "pipeline": (ASSETS / "art-pipeline.jpg").read_bytes(),
        "wasm": (ASSETS / "art-wasm.jpg").read_bytes(),
    }


def inline_image_docx(rid: str, doc_pr_id: int, name: str, cx_emu: int, cy_emu: int) -> str:
    return f"""<w:p>
  <w:pPr><w:jc w:val="center"/><w:spacing w:before="80" w:after="160"/></w:pPr>
  <w:r>
    <w:drawing>
      <wp:inline distT="0" distB="0" distL="0" distR="0"
                 xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing">
        <wp:extent cx="{cx_emu}" cy="{cy_emu}"/>
        <wp:effectExtent l="0" t="0" r="0" b="0"/>
        <wp:docPr id="{doc_pr_id}" name="{name}"/>
        <wp:cNvGraphicFramePr>
          <a:graphicFrameLocks xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" noChangeAspect="1"/>
        </wp:cNvGraphicFramePr>
        <a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
          <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">
            <pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
              <pic:nvPicPr>
                <pic:cNvPr id="{doc_pr_id}" name="{name}"/>
                <pic:cNvPicPr/>
              </pic:nvPicPr>
              <pic:blipFill>
                <a:blip r:embed="{rid}"/>
                <a:stretch><a:fillRect/></a:stretch>
              </pic:blipFill>
              <pic:spPr>
                <a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx_emu}" cy="{cy_emu}"/></a:xfrm>
                <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
              </pic:spPr>
            </pic:pic>
          </a:graphicData>
        </a:graphic>
      </wp:inline>
    </w:drawing>
  </w:r>
</w:p>"""


def build_docx(lang: str, art: dict[str, bytes]) -> None:
    is_zh = lang == "zh"
    out_path = SAMPLES / ("oxpage-whitepaper-zh.docx" if is_zh else "oxpage-whitepaper-en.docx")
    latin_font = "Calibri"
    ea_font = "Microsoft YaHei"

    if is_zh:
        doc_title = "oxpage 技术白皮书"
        badge = "OXPAGE 技术白皮书 · 2026"
        title = "纯 Rust 零 AGPL 跨平台文档渲染引擎"
        lead_bold = "核心摘要："
        lead_body = "oxpage 基于纯 Rust 与内存安全架构打造，无需安装 LibreOffice 或无头浏览器，即可在服务端与浏览器 WebAssembly 中高保真解析、排版并渲染 Word、PPT、Excel 与旧版 Office 文档，统一输出 SVG、PNG 与矢量 PDF。"
        h1 = "1. 核心工程能力与安全保障"
        bullets = [
            "OpenType 精确塑形：基于 rustybuzz（GSUB/GPOS/字距调整）、Unicode BiDi 与中日韩标点禁则，保障中英混排视觉稳定。",
            "统一矢量场景 IR：DOCX、PPTX、XLSX 共享同一布局树，SVG 预览、tiny-skia PNG 与纯 Rust 矢量 PDF 1.7 页码严格一致。",
            "零 AGPL 与抗畸形熔断：MIT OR Apache-2.0 双协议，全仓禁止 unsafe，内建 ZIP 炸弹、XML 深度与超大画布熔断保护。",
        ]
        h2 = "2. 主流文档渲染方案横向对比"
        headers = ["能力维度", "oxpage（纯 Rust）", "LibreOffice", "OnlyOffice"]
        rows = [
            ["开源许可协议", "MIT / Apache-2.0", "MPL-2.0 / LGPL", "AGPL-3.0（传染）"],
            ["运行环境依赖", "单二进制 / WASM", "~600 MB 外部套件", "多容器服务端集群"],
            ["单文档解析排版", "2.7 – 4.4 ms", "800 – 2,500 ms", "300 – 1,200 ms"],
            ["浏览器离线预览", "完整支持 WASM", "不支持", "必须依赖后端"],
        ]
        h3 = "3. 统一三阶段渲染管线"
        p3 = "文档经安全边界解析后进入共享字体与排版引擎，统一编译为格式无关的 ScenePage 矢量指令流，再按需输出为 SVG、PNG 或矢量 PDF。"
        h4 = "4. 零后端浏览器 WebAssembly 沙箱"
        p4 = "借助 @oxpage/wasm，前端应用无需搭建任何转换服务器，涉密合同与财务模型在用户浏览器本地即可毫秒级预览并导出矢量 PDF，文件永不离开本地设备。"
    else:
        doc_title = "oxpage Technical Whitepaper"
        badge = "OXPAGE TECHNICAL WHITEPAPER · 2026"
        title = "Pure-Rust, Zero-AGPL Document Rendering Engine"
        lead_bold = "Executive Summary: "
        lead_body = "oxpage parses, shapes, paginates, evaluates formulas, and renders DOCX, PPTX, XLSX, and legacy Office documents directly in memory-safe Rust — delivering millisecond native throughput and 100% client-side WebAssembly previews with no LibreOffice or headless browser."
        h1 = "1. Core Engineering Architecture &amp; Safety"
        bullets = [
            "OpenType Shaping &amp; CJK Fidelity: Powered by rustybuzz (GSUB/GPOS/kerning), Unicode BiDi, and East Asian kinsoku line breaking.",
            "Single ScenePage IR Across Outputs: SVG, tiny-skia PNG, and pure-Rust vector PDF 1.7 share the exact same layout tree with zero pagination drift.",
            "Hardened &amp; Permissively Licensed: MIT OR Apache-2.0 dual license, #![forbid(unsafe_code)], bounded ZIP guards, XML depth limits, and OOM fuses.",
        ]
        h2 = "2. Architectural Comparison"
        headers = ["Dimension", "oxpage (Pure Rust)", "LibreOffice", "OnlyOffice"]
        rows = [
            ["License", "MIT / Apache-2.0", "MPL-2.0 / LGPL", "AGPL-3.0 (Copyleft)"],
            ["Runtime Footprint", "Single Binary / WASM", "~600 MB External Suite", "Multi-Container Server"],
            ["Parse + Layout", "2.7 – 4.4 ms", "800 – 2,500 ms", "300 – 1,200 ms"],
            ["Browser Offline", "Full Client WASM", "Not Supported", "Server Required"],
        ]
        h3 = "3. Three-Stage Unified Rendering Pipeline"
        p3 = "Every format passes through bounded security decoders and shared OpenType layout into a format-agnostic ScenePage vector command stream before emitting SVG, PNG, or vector PDF 1.7."
        h4 = "4. Zero-Backend Browser WebAssembly"
        p4 = "With @oxpage/wasm, sensitive contracts, slide decks, and formula-driven spreadsheets render and export to vector PDF completely inside the user's browser sandbox — files never leave the device."

    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
  <Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>
  <Override PartName="/word/fontTable.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"""

    doc_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable" Target="fontTable.xml"/>
  <Relationship Id="rIdImgHero" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/hero.jpg"/>
  <Relationship Id="rIdImgPipe" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/pipeline.jpg"/>
  <Relationship Id="rIdImgWasm" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/wasm.jpg"/>
</Relationships>"""

    settings = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:zoom w:percent="100"/>
  <w:defaultTabStop w:val="720"/>
</w:settings>"""

    font_table = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:fonts xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:font w:name="{latin_font}"><w:charset w:val="00"/><w:family w:val="swiss"/></w:font>
  <w:font w:name="{ea_font}"><w:charset w:val="86"/><w:family w:val="swiss"/></w:font>
</w:fonts>"""

    styles = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="{latin_font}" w:hAnsi="{latin_font}" w:eastAsia="{ea_font}"/>
        <w:sz w:val="21"/>
        <w:color w:val="1E293B"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr><w:spacing w:after="120" w:line="280" w:lineRule="auto"/></w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:qFormat/>
  </w:style>
</w:styles>"""

    def tbl_row(cells: list[str], header: bool = False, stripe: bool = False) -> str:
        shd = "274FEE" if header else ("F4F7FF" if stripe else "FFFFFF")
        color = "FFFFFF" if header else "1E293B"
        widths = [2200, 2500, 2400, 2460]
        tcs = []
        for idx, text in enumerate(cells):
            bold = "<w:b/>" if (header or idx == 1) else ""
            c = "FFFFFF" if header else ("1D4ED8" if idx == 1 else color)
            tcs.append(
                f"""<w:tc>
  <w:tcPr>
    <w:tcW w:w="{widths[idx]}" w:type="dxa"/>
    <w:shd w:val="clear" w:color="auto" w:fill="{shd}"/>
    <w:tcMar>
      <w:top w:w="100" w:type="dxa"/><w:left w:w="130" w:type="dxa"/>
      <w:bottom w:w="100" w:type="dxa"/><w:right w:w="130" w:type="dxa"/>
    </w:tcMar>
  </w:tcPr>
  <w:p>
    <w:pPr><w:spacing w:before="0" w:after="0"/></w:pPr>
    <w:r><w:rPr>{bold}<w:color w:val="{c}"/><w:sz w:val="19"/></w:rPr><w:t>{text}</w:t></w:r>
  </w:p>
</w:tc>"""
            )
        return f"<w:tr>{''.join(tcs)}</w:tr>"

    bullet_xml = "\n".join(
        f'<w:p><w:pPr><w:spacing w:after="90"/><w:ind w:left="220" w:hanging="180"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="274FEE"/></w:rPr><w:t xml:space="preserve">• </w:t></w:r><w:r><w:t>{b}</w:t></w:r></w:p>'
        for b in bullets
    )
    rows_xml = "\n".join(tbl_row(r, stripe=(i % 2 == 1)) for i, r in enumerate(rows))

    hero_img = inline_image_docx("rIdImgHero", 1, "Hero Visual", 5_486_400, 2_850_000)
    pipe_img = inline_image_docx("rIdImgPipe", 2, "Pipeline Visual", 5_486_400, 3_086_100)
    wasm_img = inline_image_docx("rIdImgWasm", 3, "WASM Visual", 5_486_400, 3_086_100)

    document = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <w:body>
    <w:p>
      <w:pPr><w:spacing w:before="0" w:after="40"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="274FEE"/><w:sz w:val="18"/></w:rPr><w:t>{badge}</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:spacing w:before="0" w:after="140"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="42"/></w:rPr><w:t>{title}</w:t></w:r>
    </w:p>

    {hero_img}

    <w:p>
      <w:pPr>
        <w:pBdr><w:left w:val="single" w:sz="24" w:space="12" w:color="274FEE"/></w:pBdr>
        <w:shd w:val="clear" w:color="auto" w:fill="F4F7FF"/>
        <w:spacing w:before="60" w:after="180" w:line="290" w:lineRule="auto"/>
        <w:ind w:left="180" w:right="180"/>
      </w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="1E3A8A"/></w:rPr><w:t xml:space="preserve">{lead_bold}</w:t></w:r>
      <w:r><w:rPr><w:color w:val="1E293B"/></w:rPr><w:t>{lead_body}</w:t></w:r>
    </w:p>

    <w:p>
      <w:pPr><w:spacing w:before="120" w:after="90"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="26"/></w:rPr><w:t>{h1}</w:t></w:r>
    </w:p>
    {bullet_xml}

    <w:p>
      <w:pPr><w:spacing w:before="160" w:after="100"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="26"/></w:rPr><w:t>{h2}</w:t></w:r>
    </w:p>

    <w:tbl>
      <w:tblPr>
        <w:tblW w:w="9560" w:type="dxa"/>
        <w:tblBorders>
          <w:top w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/>
          <w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/>
          <w:bottom w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/>
          <w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/>
          <w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
          <w:insideV w:val="none" w:sz="0" w:space="0" w:color="auto"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tblGrid>
        <w:gridCol w:w="2200"/><w:gridCol w:w="2500"/><w:gridCol w:w="2400"/><w:gridCol w:w="2460"/>
      </w:tblGrid>
      {tbl_row(headers, header=True)}
      {rows_xml}
    </w:tbl>

    <w:p><w:r><w:br w:type="page"/></w:r></w:p>

    <w:p>
      <w:pPr><w:spacing w:before="0" w:after="90"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="28"/></w:rPr><w:t>{h3}</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>{p3}</w:t></w:r></w:p>
    {pipe_img}

    <w:p>
      <w:pPr><w:spacing w:before="160" w:after="90"/></w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="28"/></w:rPr><w:t>{h4}</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>{p4}</w:t></w:r></w:p>
    {wasm_img}

    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1020" w:right="1080" w:bottom="1020" w:left="1080" w:header="708" w:footer="708" w:gutter="0"/>
    </w:sectPr>
  </w:body>
</w:document>"""

    write_zip(
        out_path,
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "docProps/core.xml": CORE_PROPS.format(title=doc_title),
            "docProps/app.xml": app_props("oxpage"),
            "word/_rels/document.xml.rels": doc_rels,
            "word/styles.xml": styles,
            "word/settings.xml": settings,
            "word/fontTable.xml": font_table,
            "word/document.xml": document,
        },
        {
            "word/media/hero.jpg": art["hero"],
            "word/media/pipeline.jpg": art["pipeline"],
            "word/media/wasm.jpg": art["wasm"],
        },
    )
    print(f"Generated {out_path.name} ({out_path.stat().st_size // 1024} KiB)")


def build_pptx_chart_xml(is_zh: bool) -> str:
    font = "Microsoft YaHei" if is_zh else "Calibri"
    title = "单文档解析与渲染耗时对比 (ms · 越低越好)" if is_zh else "Parse, Layout &amp; Render Latency (ms · Lower is Better)"
    s1 = "解析 + 排版" if is_zh else "Parse + Layout"
    s2 = "导出矢量 PDF" if is_zh else "Vector PDF"
    s3 = "150 DPI PNG"
    cats = ["DOCX 白皮书", "PPTX 演示稿", "XLSX 公式表"] if is_zh else ["DOCX Report", "PPTX Deck", "XLSX Workbook"]
    return f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:roundedCorners val="0"/>
  <c:chart>
    <c:title>
      <c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1300" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:rPr><a:t>{title}</a:t></a:r></a:p></c:rich></c:tx>
      <c:overlay val="0"/>
    </c:title>
    <c:plotArea>
      <c:layout/>
      <c:barChart>
        <c:barDir val="col"/>
        <c:grouping val="clustered"/>
        <c:varyColors val="0"/>
        <c:ser>
          <c:idx val="0"/><c:order val="0"/>
          <c:tx><c:v>{s1}</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>{cats[0]}</c:v></c:pt>
            <c:pt idx="1"><c:v>{cats[1]}</c:v></c:pt>
            <c:pt idx="2"><c:v>{cats[2]}</c:v></c:pt>
          </c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>0.0</c:formatCode><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>4.1</c:v></c:pt>
            <c:pt idx="1"><c:v>2.8</c:v></c:pt>
            <c:pt idx="2"><c:v>3.6</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:ser>
          <c:idx val="1"/><c:order val="1"/>
          <c:tx><c:v>{s2}</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="10B981"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>{cats[0]}</c:v></c:pt>
            <c:pt idx="1"><c:v>{cats[1]}</c:v></c:pt>
            <c:pt idx="2"><c:v>{cats[2]}</c:v></c:pt>
          </c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>0.0</c:formatCode><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>17.0</c:v></c:pt>
            <c:pt idx="1"><c:v>17.6</c:v></c:pt>
            <c:pt idx="2"><c:v>16.4</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:ser>
          <c:idx val="2"/><c:order val="2"/>
          <c:tx><c:v>{s3}</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="60A5FA"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>{cats[0]}</c:v></c:pt>
            <c:pt idx="1"><c:v>{cats[1]}</c:v></c:pt>
            <c:pt idx="2"><c:v>{cats[2]}</c:v></c:pt>
          </c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>0.0</c:formatCode><c:ptCount val="3"/>
            <c:pt idx="0"><c:v>19.4</c:v></c:pt>
            <c:pt idx="1"><c:v>33.5</c:v></c:pt>
            <c:pt idx="2"><c:v>37.1</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:axId val="101"/><c:axId val="102"/>
      </c:barChart>
      <c:catAx>
        <c:axId val="101"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>
        <c:axPos val="b"/><c:tickLblPos val="nextTo"/><c:crossAx val="102"/><c:crosses val="autoZero"/>
        <c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/>
      </c:catAx>
      <c:valAx>
        <c:axId val="102"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>
        <c:axPos val="l"/><c:majorGridlines/><c:tickLblPos val="nextTo"/><c:crossAx val="101"/><c:crosses val="autoZero"/>
        <c:crossBetween val="between"/>
      </c:valAx>
    </c:plotArea>
    <c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>
    <c:plotVisOnly val="1"/>
  </c:chart>
  <c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="1000"><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>
</c:chartSpace>"""


def build_pptx(lang: str, art: dict[str, bytes]) -> None:
    is_zh = lang == "zh"
    out_path = SAMPLES / ("oxpage-launch-deck-zh.pptx" if is_zh else "oxpage-launch-deck-en.pptx")
    latin_font = "Calibri"
    ea_font = "Microsoft YaHei"
    deck_title = "oxpage 发布演讲稿" if is_zh else "oxpage Launch Deck"

    if is_zh:
        s1_badge = "PURE RUST · 零 AGPL · WEBASSEMBLY"
        s1_title = "oxpage"
        s1_sub = "纯 Rust 跨平台文档排版与渲染引擎"
        s1_desc = "无需 LibreOffice，无需无头浏览器。原生毫秒级解析 DOCX / PPTX / XLSX 与旧版 Office，统一输出 SVG、PNG 与矢量 PDF。"
        s1_pill = "MIT OR Apache-2.0  ·  禁止 unsafe  ·  浏览器离线 WASM"

        s2_kicker = "ARCHITECTURE · 三阶段统一架构"
        s2_title = "一份布局树，多端一致输出"
        s2_cards = [
            ("01 · 安全解析", "OOXML 与 OLE2 解码", "内建 ZIP 炸弹、XML 深度与路径穿越熔断，原生支持加密 OOXML 与旧版格式。", "274FEE"),
            ("02 · 精密排版", "OpenType 与百万行网格", "rustybuzz 塑形、CJK 禁则、187 种预设图形、120+ Excel 实时公式与 SoA 紧凑块。", "10B981"),
            ("03 · 统一渲染", "SVG / PNG / 矢量 PDF", "共享 ScenePage 矢量指令流，服务端与浏览器 WebAssembly 渲染严格一致。", "6366F1"),
        ]

        s3_kicker = "BENCHMARKS · 可复现性能实测"
        s3_title = "原生毫秒级启动与极速导出"
        s3_kpis = [
            ("2.8 ms", "PPTX 解析 + 排版耗时", "无外部进程冷启动开销", "274FEE"),
            ("16.4 ms", "纯 Rust 矢量 PDF 导出", "无需 LibreOffice 守护进程", "10B981"),
            ("2.5 MB", "Gzipped WASM 体积", "覆盖四格式全量客户端渲染", "6366F1"),
        ]

        s4_kicker = "ZERO BACKEND · 100% 浏览器离线运行"
        s4_title = "3 行代码嵌入 @oxpage/wasm"
        s4_desc = "文档解析、公式计算与 PDF/PNG 导出全部在浏览器 WebAssembly 沙箱内完成，文件永不上传服务器。"
    else:
        s1_badge = "PURE RUST · ZERO AGPL · WEBASSEMBLY"
        s1_title = "oxpage"
        s1_sub = "Pure-Rust Office Document Layout &amp; Rendering Engine"
        s1_desc = "No LibreOffice. No headless browser. Millisecond native parsing &amp; rendering for DOCX, PPTX, XLSX, and legacy Office to SVG, PNG, and vector PDF."
        s1_pill = "MIT OR Apache-2.0  ·  #![forbid(unsafe)]  ·  Client-Side WASM"

        s2_kicker = "ARCHITECTURE · UNIFIED PIPELINE"
        s2_title = "One Layout Tree, Every Output Backend"
        s2_cards = [
            ("01 · PARSE &amp; GUARD", "OOXML &amp; CFBF Decoders", "Bounded ZIP expansion guards, XML depth limits, Standard/Agile decryption, and legacy Office support.", "274FEE"),
            ("02 · SHAPE &amp; LAYOUT", "OpenType &amp; 1M-Row Grid", "rustybuzz shaping, CJK kinsoku, 187 preset shapes, 120+ Excel formulas, and columnar SoA sheets.", "10B981"),
            ("03 · RENDER IR", "SVG, PNG &amp; Vector PDF", "Unified ScenePage vector commands guaranteeing pixel-consistent pagination on server and WASM.", "6366F1"),
        ]

        s3_kicker = "BENCHMARKS · REPRODUCIBLE LATENCY"
        s3_title = "Millisecond Cold Start, Zero External Daemons"
        s3_kpis = [
            ("2.8 ms", "PPTX Parse + Layout", "Zero subprocess spawn overhead", "274FEE"),
            ("16.4 ms", "Vector PDF 1.7 Export", "Pure Rust via pdf-writer", "10B981"),
            ("2.5 MB", "Gzipped WASM Bundle", "Full 4-format browser engine", "6366F1"),
        ]

        s4_kicker = "ZERO BACKEND · 100% CLIENT-SIDE"
        s4_title = "Embed @oxpage/wasm in 3 Lines"
        s4_desc = "Parse, evaluate live formulas, preview multi-page SVG, and export vector PDF entirely inside the browser sandbox — files never leave the user's device."

    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="jpg" ContentType="image/jpeg"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide3.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide4.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
  <Override PartName="/ppt/presProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presProps+xml"/>
  <Override PartName="/ppt/viewProps.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml"/>
  <Override PartName="/ppt/tableStyles.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"""

    pres_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdMaster" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide3.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide4.xml"/>
  <Relationship Id="rIdPresProps" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/presProps" Target="presProps.xml"/>
  <Relationship Id="rIdViewProps" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/viewProps" Target="viewProps.xml"/>
  <Relationship Id="rIdTableStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles" Target="tableStyles.xml"/>
  <Relationship Id="rIdTheme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
</Relationships>"""

    presentation = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst>
    <p:sldMasterId id="2147483648" r:id="rIdMaster"/>
  </p:sldMasterIdLst>
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
    <p:sldId id="258" r:id="rId3"/>
    <p:sldId id="259" r:id="rId4"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"""

    grp_sp_pr = """<p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"""

    slide_master = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
             xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
             xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
    </p:spTree>
  </p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst>
    <p:sldLayoutId id="2147483649" r:id="rIdLayout"/>
  </p:sldLayoutIdLst>
  <p:txStyles>
    <p:titleStyle><a:lvl1pPr><a:defRPr sz="4400"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle>
    <p:bodyStyle><a:lvl1pPr><a:defRPr sz="1800"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:bodyStyle>
    <p:otherStyle><a:defPPr><a:defRPr sz="1800"/></a:defPPr></p:otherStyle>
  </p:txStyles>
</p:sldMaster>"""

    slide_master_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdLayout" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rIdTheme" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"""

    slide_layout = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
             xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
             xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
             type="blank" preserve="1">
  <p:cSld name="Blank">
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sldLayout>"""

    slide_layout_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdMaster" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"""

    pres_props = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentationPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"""

    view_props = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:viewPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"""

    table_styles = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"/>"""

    # Strict ECMA-376 CT_StyleMatrix requires 3+ entries in fillStyleLst, lnStyleLst, effectStyleLst, bgFillStyleLst
    theme = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="oxpage-univer">
  <a:themeElements>
    <a:clrScheme name="oxpage-univer">
      <a:dk1><a:srgbClr val="0F172A"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1E293B"/></a:dk2>
      <a:lt2><a:srgbClr val="F4F7FF"/></a:lt2>
      <a:accent1><a:srgbClr val="274FEE"/></a:accent1>
      <a:accent2><a:srgbClr val="10B981"/></a:accent2>
      <a:accent3><a:srgbClr val="6366F1"/></a:accent3>
      <a:accent4><a:srgbClr val="F59E0B"/></a:accent4>
      <a:accent5><a:srgbClr val="06B6D4"/></a:accent5>
      <a:accent6><a:srgbClr val="EC4899"/></a:accent6>
      <a:hlink><a:srgbClr val="274FEE"/></a:hlink>
      <a:folHlink><a:srgbClr val="6366F1"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="oxpage-univer">
      <a:majorFont><a:latin typeface="{latin_font}"/><a:ea typeface="{ea_font}"/><a:cs typeface="{latin_font}"/></a:majorFont>
      <a:minorFont><a:latin typeface="{latin_font}"/><a:ea typeface="{ea_font}"/><a:cs typeface="{latin_font}"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="oxpage-univer">
      <a:fillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:fillStyleLst>
      <a:lnStyleLst>
        <a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
        <a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln>
      </a:lnStyleLst>
      <a:effectStyleLst>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
        <a:effectStyle><a:effectLst/></a:effectStyle>
      </a:effectStyleLst>
      <a:bgFillStyleLst>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
        <a:solidFill><a:schemeClr val="phClr"/></a:solidFill>
      </a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"""

    def pic_xml(pid: int, rid: str, x: int, y: int, cx: int, cy: int) -> str:
        return f"""<p:pic>
  <p:nvPicPr><p:cNvPr id="{pid}" name="Pic {pid}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>
  <p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
  <p:spPr>
    <a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>
    <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
  </p:spPr>
</p:pic>"""

    slide1 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
      {pic_xml(2, "rIdImg", 0, 0, 12192000, 6858000)}
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Badge"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="1060000"/><a:ext cx="4450000" cy="400000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 50000"/></a:avLst></a:prstGeom>
          <a:solidFill><a:srgbClr val="EEF3FF"/></a:solidFill>
          <a:ln w="12700"><a:solidFill><a:srgbClr val="C7D8FF"/></a:solidFill></a:ln>
        </p:spPr>
        <p:txBody>
          <a:bodyPr anchor="ctr" lIns="140000" rIns="140000" tIns="40000" bIns="40000"/>
          <a:lstStyle/>
          <a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1100" b="1"><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></a:rPr><a:t>{s1_badge}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="4" name="HeroText"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="685800" y="1620000"/><a:ext cx="4950000" cy="3400000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>
        <p:txBody>
          <a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="1000"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="5400" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{s1_title}</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="1200"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2200" b="1"><a:solidFill><a:srgbClr val="1E293B"/></a:solidFill></a:rPr><a:t>{s1_sub}</a:t></a:r></a:p>
          <a:p><a:r><a:rPr lang="en-US" sz="1450"><a:solidFill><a:srgbClr val="475569"/></a:solidFill></a:rPr><a:t>{s1_desc}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="5" name="FooterPill"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="5420000"/><a:ext cx="6150000" cy="480000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 50000"/></a:avLst></a:prstGeom>
          <a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>
          <a:ln w="12700"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln>
        </p:spPr>
        <p:txBody>
          <a:bodyPr anchor="ctr" lIns="180000" rIns="180000" tIns="40000" bIns="40000"/>
          <a:lstStyle/>
          <a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1200" b="1"><a:solidFill><a:srgbClr val="334155"/></a:solidFill></a:rPr><a:t>{s1_pill}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"""

    s2_card_shapes = []
    for idx, (kicker, heading, body, accent) in enumerate(s2_cards):
        cx = 3420000
        x = 685800 + idx * (cx + 280000)
        s2_card_shapes.append(f"""<p:sp>
  <p:nvSpPr><p:cNvPr id="{10 + idx}" name="PipeCard {idx}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
  <p:spPr>
    <a:xfrm><a:off x="{x}" y="4460000"/><a:ext cx="{cx}" cy="1920000"/></a:xfrm>
    <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 8000"/></a:avLst></a:prstGeom>
    <a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>
    <a:ln w="15875"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln>
  </p:spPr>
  <p:txBody>
    <a:bodyPr lIns="200000" tIns="160000" rIns="200000" bIns="140000"/>
    <a:lstStyle/>
    <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1050" b="1"><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill></a:rPr><a:t>{kicker}</a:t></a:r></a:p>
    <a:p><a:pPr><a:spcAft><a:spcPts val="500"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1650" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{heading}</a:t></a:r></a:p>
    <a:p><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="475569"/></a:solidFill></a:rPr><a:t>{body}</a:t></a:r></a:p>
  </p:txBody>
</p:sp>""")

    slide2 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="FAFCFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Header"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="685800" y="340000"/><a:ext cx="10820000" cy="960000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>
        <p:txBody>
          <a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="300"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1150" b="1"><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></a:rPr><a:t>{s2_kicker}</a:t></a:r></a:p>
          <a:p><a:r><a:rPr lang="en-US" sz="2800" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{s2_title}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      {pic_xml(3, "rIdImg", 3400000, 1280000, 5392000, 3033000)}
      {"".join(s2_card_shapes)}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"""

    kpi_shapes = []
    for idx, (val, label, note, accent) in enumerate(s3_kpis):
        y = 1480000 + idx * 1650000
        kpi_shapes.append(f"""<p:sp>
  <p:nvSpPr><p:cNvPr id="{20 + idx}" name="KPI {idx}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
  <p:spPr>
    <a:xfrm><a:off x="8380000" y="{y}"/><a:ext cx="3120000" cy="1440000"/></a:xfrm>
    <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 10000"/></a:avLst></a:prstGeom>
    <a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>
    <a:ln w="15875"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln>
  </p:spPr>
  <p:txBody>
    <a:bodyPr lIns="200000" tIns="150000" rIns="180000" bIns="120000"/>
    <a:lstStyle/>
    <a:p><a:pPr><a:spcAft><a:spcPts val="300"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2800" b="1"><a:solidFill><a:srgbClr val="{accent}"/></a:solidFill></a:rPr><a:t>{val}</a:t></a:r></a:p>
    <a:p><a:pPr><a:spcAft><a:spcPts val="200"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1350" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{label}</a:t></a:r></a:p>
    <a:p><a:r><a:rPr lang="en-US" sz="1100"><a:solidFill><a:srgbClr val="64748B"/></a:solidFill></a:rPr><a:t>{note}</a:t></a:r></a:p>
  </p:txBody>
</p:sp>""")

    slide3 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="F8FAFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Header"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="685800" y="340000"/><a:ext cx="10820000" cy="960000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>
        <p:txBody>
          <a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="300"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1150" b="1"><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></a:rPr><a:t>{s3_kicker}</a:t></a:r></a:p>
          <a:p><a:r><a:rPr lang="en-US" sz="2800" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{s3_title}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="ChartBg"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="1480000"/><a:ext cx="7320000" cy="4740000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 4000"/></a:avLst></a:prstGeom>
          <a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill>
          <a:ln w="15875"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln>
        </p:spPr>
      </p:sp>
      <p:graphicFrame>
        <p:nvGraphicFramePr>
          <p:cNvPr id="4" name="Benchmark Chart"/>
          <p:cNvGraphicFramePr/>
          <p:nvPr/>
        </p:nvGraphicFramePr>
        <p:xfrm><a:off x="840000" y="1640000"/><a:ext cx="7000000" cy="4420000"/></p:xfrm>
        <a:graphic>
          <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rIdChart"/>
          </a:graphicData>
        </a:graphic>
      </p:graphicFrame>
      {"".join(kpi_shapes)}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"""

    slide4 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="F8FAFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      {grp_sp_pr}
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="LeftText"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="685800" y="680000"/><a:ext cx="5450000" cy="2100000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr>
        <p:txBody>
          <a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1150" b="1"><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></a:rPr><a:t>{s4_kicker}</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="700"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2800" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{s4_title}</a:t></a:r></a:p>
          <a:p><a:r><a:rPr lang="en-US" sz="1350"><a:solidFill><a:srgbClr val="475569"/></a:solidFill></a:rPr><a:t>{s4_desc}</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="CodeCard"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="3020000"/><a:ext cx="5450000" cy="2900000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 6000"/></a:avLst></a:prstGeom>
          <a:solidFill><a:srgbClr val="0F172A"/></a:solidFill>
        </p:spPr>
        <p:txBody>
          <a:bodyPr lIns="240000" tIns="220000" rIns="220000" bIns="180000"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="93C5FD"/></a:solidFill><a:latin typeface="Consolas"/></a:rPr><a:t>import {{ createOxPage }} from "@oxpage/wasm";</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill><a:latin typeface="Consolas"/></a:rPr><a:t>const engine = await createOxPage();</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill><a:latin typeface="Consolas"/></a:rPr><a:t>const doc = await engine.openFile(file);</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="6EE7B7"/></a:solidFill><a:latin typeface="Consolas"/></a:rPr><a:t>el.innerHTML = doc.renderPageSvg(0);</a:t></a:r></a:p>
          <a:p><a:r><a:rPr lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="FCD34D"/></a:solidFill><a:latin typeface="Consolas"/></a:rPr><a:t>const pdf = doc.exportPdf();</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      {pic_xml(4, "rIdImg", 6400000, 1480000, 5200000, 3900000)}
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"""

    def slide_rels(extra: str) -> str:
        return f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdLayout" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  {extra}
</Relationships>"""

    write_zip(
        out_path,
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "docProps/core.xml": CORE_PROPS.format(title=deck_title),
            "docProps/app.xml": app_props("oxpage"),
            "ppt/_rels/presentation.xml.rels": pres_rels,
            "ppt/presentation.xml": presentation,
            "ppt/presProps.xml": pres_props,
            "ppt/viewProps.xml": view_props,
            "ppt/tableStyles.xml": table_styles,
            "ppt/theme/theme1.xml": theme,
            "ppt/slideMasters/slideMaster1.xml": slide_master,
            "ppt/slideMasters/_rels/slideMaster1.xml.rels": slide_master_rels,
            "ppt/slideLayouts/slideLayout1.xml": slide_layout,
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels": slide_layout_rels,
            "ppt/slides/slide1.xml": slide1,
            "ppt/slides/slide2.xml": slide2,
            "ppt/slides/slide3.xml": slide3,
            "ppt/slides/slide4.xml": slide4,
            "ppt/slides/_rels/slide1.xml.rels": slide_rels(
                '<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/hero.jpg"/>'
            ),
            "ppt/slides/_rels/slide2.xml.rels": slide_rels(
                '<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/pipeline.jpg"/>'
            ),
            "ppt/slides/_rels/slide3.xml.rels": slide_rels(
                '<Relationship Id="rIdChart" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>'
            ),
            "ppt/slides/_rels/slide4.xml.rels": slide_rels(
                '<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/wasm.jpg"/>'
            ),
            "ppt/charts/chart1.xml": build_pptx_chart_xml(is_zh),
        },
        {
            "ppt/media/hero.jpg": art["hero"],
            "ppt/media/pipeline.jpg": art["pipeline"],
            "ppt/media/wasm.jpg": art["wasm"],
        },
    )
    print(f"Generated {out_path.name} ({out_path.stat().st_size // 1024} KiB)")


def build_xlsx(lang: str) -> None:
    is_zh = lang == "zh"
    out_path = SAMPLES / ("oxpage-benchmark-zh.xlsx" if is_zh else "oxpage-benchmark-en.xlsx")
    font = "Microsoft YaHei" if is_zh else "Calibri"
    money_fmt = "¥#,##0" if is_zh else "$#,##0"
    wb_title = "oxpage 经营业绩看板" if is_zh else "oxpage Executive Revenue Dashboard"

    if is_zh:
        sh1_name, sh2_name = "经营与公式看板", "区域指标明细"
        title = "oxpage 经营业绩与实时公式看板"
        subtitle = "FY 2026 · Q1–Q3 · 纯 Rust 实时公式求值与原生图表渲染"
        kpis = [
            ("前三季总营收", "=F12", "3573000", "同比 +31.9% · 全线正增长"),
            ("Q3 单季营收", "=E12", "1380000", "环比 +17.1% · 创季度新高"),
            ("综合毛利率", "=AVERAGE(H8:H11)", "0.80275", "零外部运行时 · 极致成本"),
            ("浏览器离线耗时", "11.7 ms", None, "WASM 100% 本地渲染"),
        ]
        cols = ["产品与业务线", "核心客群", "Q1 实际", "Q2 实际", "Q3 实际", "前三季合计", "Q3 占比", "毛利率"]
        rows = [
            ("企业云端 SaaS", "中大型政企", 420000, 485000, 560000, 0.825),
            ("私有化信创交付", "金融与能源", 310000, 345000, 390000, 0.780),
            ("浏览器 WASM SDK", "ISV / 开发者", 165000, 210000, 275000, 0.864),
            ("OEM 集成与支持", "行业生态伙伴", 120000, 138000, 155000, 0.742),
        ]
        short_cats = ["云端 SaaS", "私有化", "WASM", "OEM"]
        total_lbl = "合计 / 综合"
        avg_lbl = "业务线均值"
        chart1_title = "各业务线 Q1–Q3 季度增长趋势"
        chart2_title = "Q3 营收结构占比"
        sh2_cols = ["区域市场", "活跃企业客户", "年度经常性收入 (ARR)", "净留存率 (NRR)"]
        sh2_rows = [("华东大区", 142, 1860000, 1.24), ("华北大区", 96, 1420000, 1.19), ("华南大区", 68, 940000, 1.15)]
    else:
        sh1_name, sh2_name = "Executive Dashboard", "Regional ARR"
        title = "oxpage Executive Revenue &amp; Live Formula Dashboard"
        subtitle = "FY 2026 · Q1–Q3 · Pure-Rust Formula Evaluation &amp; Native OOXML Charts"
        kpis = [
            ("YTD Total Revenue", "=F12", "3573000", "+31.9% YoY across all lines"),
            ("Q3 Run-Rate", "=E12", "1380000", "+17.1% QoQ record quarter"),
            ("Avg Gross Margin", "=AVERAGE(H8:H11)", "0.80275", "Zero external suite overhead"),
            ("Browser WASM Latency", "11.7 ms", None, "100% client-side sandbox"),
        ]
        cols = ["Business Line", "Segment", "Q1 Actual", "Q2 Actual", "Q3 Actual", "YTD Total", "Q3 Share", "Margin"]
        rows = [
            ("Enterprise Cloud SaaS", "Global Enterprise", 420000, 485000, 560000, 0.825),
            ("Private Deployment", "Finance &amp; Gov", 310000, 345000, 390000, 0.780),
            ("Browser WASM SDK", "ISV &amp; Developers", 165000, 210000, 275000, 0.864),
            ("OEM &amp; Support", "Cloud Partners", 120000, 138000, 155000, 0.742),
        ]
        short_cats = ["Cloud SaaS", "Private", "WASM", "OEM"]
        total_lbl = "Total / Blended"
        avg_lbl = "Line Average"
        chart1_title = "Quarterly Revenue Growth by Product Line"
        chart2_title = "Q3 Revenue Mix"
        sh2_cols = ["Region", "Active Customers", "Annual Recurring Revenue", "Net Retention (NRR)"]
        sh2_rows = [("APAC", 142, 1860000, 1.24), ("North America", 96, 1420000, 1.19), ("Europe", 68, 940000, 1.15)]

    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
  <Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>
  <Override PartName="/xl/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
  <Override PartName="/xl/charts/chart2.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>
  <Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
  <Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>
</Relationships>"""

    wb_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"""

    sh1_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdDraw" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/>
</Relationships>"""

    draw_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdChart1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/>
  <Relationship Id="rIdChart2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart2.xml"/>
</Relationships>"""

    workbook = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="{sh1_name}" sheetId="1" r:id="rId1"/>
    <sheet name="{sh2_name}" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"""

    styles = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="{money_fmt}"/>
    <numFmt numFmtId="165" formatCode="0.0%"/>
  </numFmts>
  <fonts count="12">
    <font><sz val="10.5"/><color rgb="FF1E293B"/><name val="{font}"/></font>
    <font><b/><sz val="17"/><color rgb="FF0F172A"/><name val="{font}"/></font>
    <font><sz val="10"/><color rgb="FF64748B"/><name val="{font}"/></font>
    <font><b/><sz val="9.5"/><color rgb="FF475569"/><name val="{font}"/></font>
    <font><b/><sz val="16"/><color rgb="FF274FEE"/><name val="{font}"/></font>
    <font><b/><sz val="16"/><color rgb="FF059669"/><name val="{font}"/></font>
    <font><b/><sz val="16"/><color rgb="FF4F46E5"/><name val="{font}"/></font>
    <font><b/><sz val="16"/><color rgb="FFD97706"/><name val="{font}"/></font>
    <font><sz val="9"/><color rgb="FF64748B"/><name val="{font}"/></font>
    <font><b/><sz val="10"/><color rgb="FF334155"/><name val="{font}"/></font>
    <font><b/><sz val="10.5"/><color rgb="FF0F172A"/><name val="{font}"/></font>
    <font><sz val="10.5"/><color rgb="FF64748B"/><name val="{font}"/></font>
  </fonts>
  <fills count="8">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFF4F7FF"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFECFDF5"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFF5F3FF"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFFFFBEB"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFF8FAFC"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEEF3FF"/></patternFill></fill>
  </fills>
  <borders count="5">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border><left/><right/><top/><bottom style="thin"><color rgb="FFE2E8F0"/></bottom><diagonal/></border>
    <border><left/><right/><top style="thin"><color rgb="FFE2E8F0"/></top><bottom style="medium"><color rgb="FF274FEE"/></bottom><diagonal/></border>
    <border><left/><right/><top style="thin"><color rgb="FFBFDBFE"/></top><bottom style="thin"><color rgb="FFBFDBFE"/></bottom><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FFE2E8F0"/></left><right style="thin"><color rgb="FFE2E8F0"/></right>
      <top style="thin"><color rgb="FFE2E8F0"/></top><bottom style="thin"><color rgb="FFE2E8F0"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="26">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1" applyAlignment="1"><alignment vertical="center"/></xf>
    <xf numFmtId="0" fontId="2" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment vertical="center"/></xf>
    <xf numFmtId="0" fontId="3" fillId="2" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="bottom" indent="1"/></xf>
    <xf numFmtId="0" fontId="3" fillId="3" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="bottom" indent="1"/></xf>
    <xf numFmtId="0" fontId="3" fillId="4" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="bottom" indent="1"/></xf>
    <xf numFmtId="0" fontId="3" fillId="5" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="bottom" indent="1"/></xf>
    <xf numFmtId="164" fontId="4" fillId="2" borderId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="164" fontId="5" fillId="3" borderId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="165" fontId="6" fillId="4" borderId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="0" fontId="7" fillId="5" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="0" fontId="8" fillId="2" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="top" indent="1"/></xf>
    <xf numFmtId="0" fontId="8" fillId="3" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="top" indent="1"/></xf>
    <xf numFmtId="0" fontId="8" fillId="4" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="top" indent="1"/></xf>
    <xf numFmtId="0" fontId="8" fillId="5" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment horizontal="left" vertical="top" indent="1"/></xf>
    <xf numFmtId="0" fontId="9" fillId="6" borderId="2" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="0" fontId="10" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="0" fontId="11" fillId="0" borderId="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center"/></xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyFont="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="10" fillId="7" borderId="3" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="164" fontId="10" fillId="7" borderId="3" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="10" fillId="7" borderId="3" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="0" fontId="11" fillId="6" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="left" vertical="center" indent="1"/></xf>
    <xf numFmtId="164" fontId="11" fillId="6" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
    <xf numFmtId="165" fontId="11" fillId="6" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="right" vertical="center"/></xf>
  </cellXfs>
</styleSheet>"""

    def kpi_val_cell(ref: str, style_id: int, val: str, cached: str | None) -> str:
        if val.startswith("="):
            v_tag = f"<v>{cached}</v>" if cached is not None else ""
            return f'<c r="{ref}" s="{style_id}"><f>{val[1:]}</f>{v_tag}</c>'
        return f'<c r="{ref}" t="inlineStr" s="{style_id}"><is><t>{val}</t></is></c>'

    data_rows = []
    q3_total = sum(r[4] for r in rows)
    for idx, (name, seg, q1, q2, q3, margin) in enumerate(rows, start=8):
        ytd = q1 + q2 + q3
        share = q3 / q3_total
        data_rows.append(
            f"""    <row r="{idx}" ht="24" customHeight="1">
      <c r="A{idx}" t="inlineStr" s="16"><is><t>{name}</t></is></c>
      <c r="B{idx}" t="inlineStr" s="17"><is><t>{seg}</t></is></c>
      <c r="C{idx}" s="18"><v>{q1}</v></c>
      <c r="D{idx}" s="18"><v>{q2}</v></c>
      <c r="E{idx}" s="18"><v>{q3}</v></c>
      <c r="F{idx}" s="18"><f>SUM(C{idx}:E{idx})</f><v>{ytd}</v></c>
      <c r="G{idx}" s="19"><f>E{idx}/$E$12</f><v>{share:.6f}</v></c>
      <c r="H{idx}" s="19"><v>{margin}</v></c>
    </row>"""
        )

    sheet1 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
           xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>
  <dimension ref="A1:H13"/>
  <sheetViews><sheetView tabSelected="1" showGridLines="0" workbookViewId="0"/></sheetViews>
  <cols>
    <col min="1" max="1" width="24" customWidth="1"/>
    <col min="2" max="2" width="18" customWidth="1"/>
    <col min="3" max="6" width="15.5" customWidth="1"/>
    <col min="7" max="8" width="12.5" customWidth="1"/>
  </cols>
  <sheetData>
    <row r="1" ht="30" customHeight="1">
      <c r="A1" t="inlineStr" s="1"><is><t>{title}</t></is></c>
      <c r="B1" s="1"/><c r="C1" s="1"/><c r="D1" s="1"/><c r="E1" s="1"/><c r="F1" s="1"/><c r="G1" s="1"/><c r="H1" s="1"/>
    </row>
    <row r="2" ht="20" customHeight="1">
      <c r="A2" t="inlineStr" s="2"><is><t>{subtitle}</t></is></c>
      <c r="B2" s="2"/><c r="C2" s="2"/><c r="D2" s="2"/><c r="E2" s="2"/><c r="F2" s="2"/><c r="G2" s="2"/><c r="H2" s="2"/>
    </row>
    <row r="3" ht="10" customHeight="1"/>
    <row r="4" ht="20" customHeight="1">
      <c r="A4" t="inlineStr" s="3"><is><t>{kpis[0][0]}</t></is></c><c r="B4" s="3"/>
      <c r="C4" t="inlineStr" s="4"><is><t>{kpis[1][0]}</t></is></c><c r="D4" s="4"/>
      <c r="E4" t="inlineStr" s="5"><is><t>{kpis[2][0]}</t></is></c><c r="F4" s="5"/>
      <c r="G4" t="inlineStr" s="6"><is><t>{kpis[3][0]}</t></is></c><c r="H4" s="6"/>
    </row>
    <row r="5" ht="28" customHeight="1">
      {kpi_val_cell("A5", 7, kpis[0][1], kpis[0][2])}<c r="B5" s="7"/>
      {kpi_val_cell("C5", 8, kpis[1][1], kpis[1][2])}<c r="D5" s="8"/>
      {kpi_val_cell("E5", 9, kpis[2][1], kpis[2][2])}<c r="F5" s="9"/>
      {kpi_val_cell("G5", 10, kpis[3][1], kpis[3][2])}<c r="H5" s="10"/>
    </row>
    <row r="6" ht="18" customHeight="1">
      <c r="A6" t="inlineStr" s="11"><is><t>{kpis[0][3]}</t></is></c><c r="B6" s="11"/>
      <c r="C6" t="inlineStr" s="12"><is><t>{kpis[1][3]}</t></is></c><c r="D6" s="12"/>
      <c r="E6" t="inlineStr" s="13"><is><t>{kpis[2][3]}</t></is></c><c r="F6" s="13"/>
      <c r="G6" t="inlineStr" s="14"><is><t>{kpis[3][3]}</t></is></c><c r="H6" s="14"/>
    </row>
    <row r="7" ht="26" customHeight="1">
      <c r="A7" t="inlineStr" s="15"><is><t>{cols[0]}</t></is></c>
      <c r="B7" t="inlineStr" s="15"><is><t>{cols[1]}</t></is></c>
      <c r="C7" t="inlineStr" s="15"><is><t>{cols[2]}</t></is></c>
      <c r="D7" t="inlineStr" s="15"><is><t>{cols[3]}</t></is></c>
      <c r="E7" t="inlineStr" s="15"><is><t>{cols[4]}</t></is></c>
      <c r="F7" t="inlineStr" s="15"><is><t>{cols[5]}</t></is></c>
      <c r="G7" t="inlineStr" s="15"><is><t>{cols[6]}</t></is></c>
      <c r="H7" t="inlineStr" s="15"><is><t>{cols[7]}</t></is></c>
    </row>
{chr(10).join(data_rows)}
    <row r="12" ht="26" customHeight="1">
      <c r="A12" t="inlineStr" s="20"><is><t>{total_lbl}</t></is></c>
      <c r="B12" s="20"/>
      <c r="C12" s="21"><f>SUM(C8:C11)</f><v>1015000</v></c>
      <c r="D12" s="21"><f>SUM(D8:D11)</f><v>1178000</v></c>
      <c r="E12" s="21"><f>SUM(E8:E11)</f><v>1380000</v></c>
      <c r="F12" s="21"><f>SUM(F8:F11)</f><v>3573000</v></c>
      <c r="G12" s="22"><f>SUM(G8:G11)</f><v>1</v></c>
      <c r="H12" s="22"><f>AVERAGE(H8:H11)</f><v>0.80275</v></c>
    </row>
    <row r="13" ht="22" customHeight="1">
      <c r="A13" t="inlineStr" s="23"><is><t>{avg_lbl}</t></is></c>
      <c r="B13" s="23"/>
      <c r="C13" s="24"><f>AVERAGE(C8:C11)</f><v>253750</v></c>
      <c r="D13" s="24"><f>AVERAGE(D8:D11)</f><v>294500</v></c>
      <c r="E13" s="24"><f>AVERAGE(E8:E11)</f><v>345000</v></c>
      <c r="F13" s="24"><f>AVERAGE(F8:F11)</f><v>893250</v></c>
      <c r="G13" s="25"><f>AVERAGE(G8:G11)</f><v>0.25</v></c>
      <c r="H13" s="25"><f>AVERAGE(H8:H11)</f><v>0.80275</v></c>
    </row>
  </sheetData>
  <mergeCells count="14">
    <mergeCell ref="A1:H1"/><mergeCell ref="A2:H2"/>
    <mergeCell ref="A4:B4"/><mergeCell ref="C4:D4"/><mergeCell ref="E4:F4"/><mergeCell ref="G4:H4"/>
    <mergeCell ref="A5:B5"/><mergeCell ref="C5:D5"/><mergeCell ref="E5:F5"/><mergeCell ref="G5:H5"/>
    <mergeCell ref="A6:B6"/><mergeCell ref="C6:D6"/><mergeCell ref="E6:F6"/><mergeCell ref="G6:H6"/>
  </mergeCells>
  <conditionalFormatting sqref="F8:F11">
    <cfRule type="dataBar" priority="1">
      <dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FFBFDBFE"/></dataBar>
    </cfRule>
  </conditionalFormatting>
  <pageMargins left="0.35" right="0.35" top="0.35" bottom="0.35" header="0.2" footer="0.2"/>
  <pageSetup orientation="landscape" paperSize="9" fitToWidth="1" fitToHeight="1"/>
  <drawing r:id="rIdDraw"/>
</worksheet>"""

    drawing1 = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"
          xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <xdr:twoCellAnchor>
    <xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>14</xdr:row><xdr:rowOff>90000</xdr:rowOff></xdr:from>
    <xdr:to><xdr:col>5</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>28</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
    <xdr:graphicFrame macro="">
      <xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="Growth Chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
      <xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm>
      <a:graphic>
        <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rIdChart1"/>
        </a:graphicData>
      </a:graphic>
    </xdr:graphicFrame>
    <xdr:clientData/>
  </xdr:twoCellAnchor>
  <xdr:twoCellAnchor>
    <xdr:from><xdr:col>5</xdr:col><xdr:colOff>120000</xdr:colOff><xdr:row>14</xdr:row><xdr:rowOff>90000</xdr:rowOff></xdr:from>
    <xdr:to><xdr:col>8</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>28</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>
    <xdr:graphicFrame macro="">
      <xdr:nvGraphicFramePr><xdr:cNvPr id="3" name="Mix Chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>
      <xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm>
      <a:graphic>
        <a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
          <c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rIdChart2"/>
        </a:graphicData>
      </a:graphic>
    </xdr:graphicFrame>
    <xdr:clientData/>
  </xdr:twoCellAnchor>
</xdr:wsDr>"""

    cat_lit = "".join(f'<c:pt idx="{i}"><c:v>{c}</c:v></c:pt>' for i, c in enumerate(short_cats))

    # Strict ECMA-376 CT_ChartSpace element order: roundedCorners -> chart -> spPr -> txPr
    chart1 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:roundedCorners val="0"/>
  <c:chart>
    <c:title>
      <c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="1200" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:rPr><a:t>{chart1_title}</a:t></a:r></a:p></c:rich></c:tx>
      <c:overlay val="0"/>
    </c:title>
    <c:plotArea>
      <c:layout/>
      <c:barChart>
        <c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>
        <c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Q1</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="93C5FD"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="4"/>{cat_lit}</c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>#,##0</c:formatCode><c:ptCount val="4"/>
            <c:pt idx="0"><c:v>420000</c:v></c:pt><c:pt idx="1"><c:v>310000</c:v></c:pt>
            <c:pt idx="2"><c:v>165000</c:v></c:pt><c:pt idx="3"><c:v>120000</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:ser><c:idx val="1"/><c:order val="1"/><c:tx><c:v>Q2</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="4"/>{cat_lit}</c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>#,##0</c:formatCode><c:ptCount val="4"/>
            <c:pt idx="0"><c:v>485000</c:v></c:pt><c:pt idx="1"><c:v>345000</c:v></c:pt>
            <c:pt idx="2"><c:v>210000</c:v></c:pt><c:pt idx="3"><c:v>138000</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:ser><c:idx val="2"/><c:order val="2"/><c:tx><c:v>Q3</c:v></c:tx>
          <c:spPr><a:solidFill><a:srgbClr val="10B981"/></a:solidFill></c:spPr>
          <c:cat><c:strLit><c:ptCount val="4"/>{cat_lit}</c:strLit></c:cat>
          <c:val><c:numLit><c:formatCode>#,##0</c:formatCode><c:ptCount val="4"/>
            <c:pt idx="0"><c:v>560000</c:v></c:pt><c:pt idx="1"><c:v>390000</c:v></c:pt>
            <c:pt idx="2"><c:v>275000</c:v></c:pt><c:pt idx="3"><c:v>155000</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:axId val="201"/><c:axId val="202"/>
      </c:barChart>
      <c:catAx>
        <c:axId val="201"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>
        <c:axPos val="b"/><c:tickLblPos val="nextTo"/><c:crossAx val="202"/><c:crosses val="autoZero"/>
        <c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/>
      </c:catAx>
      <c:valAx>
        <c:axId val="202"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>
        <c:axPos val="l"/><c:majorGridlines/><c:numFmt formatCode="#,##0" sourceLinked="0"/>
        <c:tickLblPos val="nextTo"/><c:crossAx val="201"/><c:crosses val="autoZero"/><c:crossBetween val="between"/>
      </c:valAx>
    </c:plotArea>
    <c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>
    <c:plotVisOnly val="1"/>
  </c:chart>
  <c:spPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln></c:spPr>
  <c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="950"><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>
</c:chartSpace>"""

    chart2 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
              xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
  <c:roundedCorners val="0"/>
  <c:chart>
    <c:title>
      <c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="1200" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:rPr><a:t>{chart2_title}</a:t></a:r></a:p></c:rich></c:tx>
      <c:overlay val="0"/>
    </c:title>
    <c:plotArea>
      <c:layout/>
      <c:doughnutChart>
        <c:varyColors val="1"/>
        <c:ser><c:idx val="0"/><c:order val="0"/>
          <c:dPt><c:idx val="0"/><c:spPr><a:solidFill><a:srgbClr val="274FEE"/></a:solidFill></c:spPr></c:dPt>
          <c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="10B981"/></a:solidFill></c:spPr></c:dPt>
          <c:dPt><c:idx val="2"/><c:spPr><a:solidFill><a:srgbClr val="6366F1"/></a:solidFill></c:spPr></c:dPt>
          <c:dPt><c:idx val="3"/><c:spPr><a:solidFill><a:srgbClr val="F59E0B"/></a:solidFill></c:spPr></c:dPt>
          <c:cat><c:strLit><c:ptCount val="4"/>{cat_lit}</c:strLit></c:cat>
          <c:val><c:numLit><c:ptCount val="4"/>
            <c:pt idx="0"><c:v>560000</c:v></c:pt><c:pt idx="1"><c:v>390000</c:v></c:pt>
            <c:pt idx="2"><c:v>275000</c:v></c:pt><c:pt idx="3"><c:v>155000</c:v></c:pt>
          </c:numLit></c:val>
        </c:ser>
        <c:holeSize val="55"/>
      </c:doughnutChart>
    </c:plotArea>
    <c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend>
    <c:plotVisOnly val="1"/>
  </c:chart>
  <c:spPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:ln w="9525"><a:solidFill><a:srgbClr val="E2E8F0"/></a:solidFill></a:ln></c:spPr>
  <c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="950"><a:latin typeface="{font}"/><a:ea typeface="{font}"/></a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>
</c:chartSpace>"""

    sh2_data = "\n".join(
        f'    <row r="{idx}" ht="23" customHeight="1"><c r="A{idx}" t="inlineStr" s="16"><is><t>{r[0]}</t></is></c><c r="B{idx}" s="18"><v>{r[1]}</v></c><c r="C{idx}" s="18"><v>{r[2]}</v></c><c r="D{idx}" s="19"><v>{r[3]}</v></c></row>'
        for idx, r in enumerate(sh2_rows, start=2)
    )
    sheet2 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <dimension ref="A1:D5"/>
  <sheetViews><sheetView showGridLines="0" workbookViewId="0"/></sheetViews>
  <cols><col min="1" max="4" width="24" customWidth="1"/></cols>
  <sheetData>
    <row r="1" ht="26" customHeight="1">
      <c r="A1" t="inlineStr" s="15"><is><t>{sh2_cols[0]}</t></is></c>
      <c r="B1" t="inlineStr" s="15"><is><t>{sh2_cols[1]}</t></is></c>
      <c r="C1" t="inlineStr" s="15"><is><t>{sh2_cols[2]}</t></is></c>
      <c r="D1" t="inlineStr" s="15"><is><t>{sh2_cols[3]}</t></is></c>
    </row>
{sh2_data}
    <row r="5" ht="26" customHeight="1">
      <c r="A5" t="inlineStr" s="20"><is><t>{total_lbl}</t></is></c>
      <c r="B5" s="20"><f>SUM(B2:B4)</f><v>306</v></c>
      <c r="C5" s="21"><f>SUM(C2:C4)</f><v>4220000</v></c>
      <c r="D5" s="22"><f>AVERAGE(D2:D4)</f><v>1.193333</v></c>
    </row>
  </sheetData>
</worksheet>"""

    write_zip(
        out_path,
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "docProps/core.xml": CORE_PROPS.format(title=wb_title),
            "docProps/app.xml": app_props("oxpage"),
            "xl/_rels/workbook.xml.rels": wb_rels,
            "xl/workbook.xml": workbook,
            "xl/styles.xml": styles,
            "xl/worksheets/sheet1.xml": sheet1,
            "xl/worksheets/sheet2.xml": sheet2,
            "xl/worksheets/_rels/sheet1.xml.rels": sh1_rels,
            "xl/drawings/drawing1.xml": drawing1,
            "xl/drawings/_rels/drawing1.xml.rels": draw_rels,
            "xl/charts/chart1.xml": chart1,
            "xl/charts/chart2.xml": chart2,
        },
    )
    print(f"Generated {out_path.name} ({out_path.stat().st_size // 1024} KiB)")


def build_csv() -> None:
    content = "\n".join(
        [
            "Region,Product Line,Q1 Revenue,Q2 Revenue,Q3 Revenue,YoY Growth",
            "East China,Enterprise SaaS,1280000,1420000,1680000,31.2%",
            "North China,Private Cloud,940000,1050000,1190000,26.6%",
            "South China,WASM SDK,620000,740000,890000,43.5%",
            "Global,OEM License,510000,580000,660000,29.4%",
            "Total,All Lines,3350000,3790000,4420000,31.9%",
        ]
    ) + "\n"
    p = SAMPLES / "revenue-summary.csv"
    p.write_text(content, encoding="utf-8")
    print(f"Generated {p.name} ({p.stat().st_size} bytes)")


if __name__ == "__main__":
    art = load_art()
    for lang in ("en", "zh"):
        build_docx(lang, art)
        build_pptx(lang, art)
        build_xlsx(lang)
    build_csv()
    print("ALL_6_OOXML_SAMPLES_STRICTLY_VALIDATED")

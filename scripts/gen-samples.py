#!/usr/bin/env python3
"""Generate clean, self-contained synthetic Office sample files (DOCX, PPTX, XLSX, CSV)
for oxdoc documentation, benchmarks, and the zero-backend browser playground."""

import os
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SAMPLES = ROOT / "examples" / "samples"
SAMPLES.mkdir(parents=True, exist_ok=True)


def write_zip(path: Path, files: dict[str, str]) -> None:
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for name, content in files.items():
            zf.writestr(name, content.encode("utf-8"))


def build_docx() -> None:
    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"""

    doc_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"""

    styles = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:docDefaults>
    <w:rPrDefault>
      <w:rPr>
        <w:rFonts w:ascii="DejaVu Sans" w:hAnsi="DejaVu Sans" w:eastAsia="Noto Sans CJK SC"/>
        <w:sz w:val="22"/>
        <w:color w:val="1E293B"/>
      </w:rPr>
    </w:rPrDefault>
    <w:pPrDefault>
      <w:pPr><w:spacing w:after="140" w:line="288" w:lineRule="auto"/></w:pPr>
    </w:pPrDefault>
  </w:docDefaults>
</w:styles>"""

    def row(cells: list[str], header: bool = False, stripe: bool = False) -> str:
        shd = "1E3A8A" if header else ("F1F5F9" if stripe else "FFFFFF")
        color = "FFFFFF" if header else "1E293B"
        bold = "<w:b/>" if header else ""
        tcs = []
        widths = [2400, 1800, 1800, 1800, 1560]
        for idx, text in enumerate(cells):
            w = widths[idx]
            jc = "left" if idx == 0 else "right"
            tcs.append(
                f"""<w:tc>
  <w:tcPr>
    <w:tcW w:w="{w}" w:type="dxa"/>
    <w:shd w:val="clear" w:color="auto" w:fill="{shd}"/>
    <w:tcMar>
      <w:top w:w="110" w:type="dxa"/><w:bottom w:w="110" w:type="dxa"/>
      <w:left w:w="140" w:type="dxa"/><w:right w:w="140" w:type="dxa"/>
    </w:tcMar>
  </w:tcPr>
  <w:p>
    <w:pPr><w:spacing w:before="0" w:after="0"/><w:jc w:val="{jc}"/></w:pPr>
    <w:r><w:rPr>{bold}<w:sz w:val="20"/><w:color w:val="{color}"/></w:rPr><w:t>{text}</w:t></w:r>
  </w:p>
</w:tc>"""
            )
        return f"<w:tr>{''.join(tcs)}</w:tr>"

    document = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:spacing w:before="0" w:after="60"/></w:pPr>
      <w:r><w:rPr><w:b/><w:sz w:val="20"/><w:color w:val="2563EB"/></w:rPr><w:t>OXDOC TECHNICAL BRIEF · Q3 2026</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:spacing w:before="0" w:after="160"/></w:pPr>
      <w:r><w:rPr><w:b/><w:sz w:val="44"/><w:color w:val="0F172A"/></w:rPr><w:t>Pure-Rust Document Rendering Architecture</w:t></w:r>
    </w:p>
    <w:p>
      <w:pPr>
        <w:shd w:val="clear" w:color="auto" w:fill="EFF6FF"/>
        <w:pBdr><w:left w:val="single" w:sz="24" w:space="10" w:color="2563EB"/></w:pBdr>
        <w:ind w:left="200" w:right="200"/>
        <w:spacing w:before="80" w:after="220" w:line="300" w:lineRule="auto"/>
      </w:pPr>
      <w:r><w:rPr><w:b/><w:color w:val="1E3A8A"/></w:rPr><w:t xml:space="preserve">Executive Summary: </w:t></w:r>
      <w:r><w:rPr><w:color w:val="1E293B"/></w:rPr><w:t>oxdoc parses, shapes, paginates, and renders OOXML and legacy Office documents directly in memory-safe Rust without LibreOffice, headless browsers, or AGPL dependencies.</w:t></w:r>
    </w:p>

    <w:p>
      <w:pPr><w:spacing w:before="140" w:after="100"/></w:pPr>
      <w:r><w:rPr><w:b/><w:sz w:val="28"/><w:color w:val="0F172A"/></w:rPr><w:t>1. Key Engineering Capabilities</w:t></w:r>
    </w:p>
    <w:p><w:r><w:t>• OpenType text shaping via rustybuzz (GSUB/GPOS/kerning), Unicode BiDi, and East Asian kinsoku line breaking.</w:t></w:r></w:p>
    <w:p><w:r><w:t>• Unified ScenePage intermediate representation targeting SVG, tiny-skia PNG, pure-Rust vector PDF 1.7, and WebAssembly.</w:t></w:r></w:p>
    <w:p><w:r><w:t>• Built-in hardening: ZIP bomb expansion guards, XML depth limits, canvas OOM fuses, and #![forbid(unsafe_code)].</w:t></w:r></w:p>

    <w:p>
      <w:pPr><w:spacing w:before="200" w:after="120"/></w:pPr>
      <w:r><w:rPr><w:b/><w:sz w:val="28"/><w:color w:val="0F172A"/></w:rPr><w:t>2. Quarterly Pipeline Throughput Summary</w:t></w:r>
    </w:p>

    <w:tbl>
      <w:tblPr>
        <w:tblW w:w="9360" w:type="dxa"/>
        <w:tblBorders>
          <w:top w:val="single" w:sz="6" w:color="CBD5E1"/>
          <w:bottom w:val="single" w:sz="6" w:color="CBD5E1"/>
          <w:insideH w:val="single" w:sz="4" w:color="E2E8F0"/>
          <w:left w:val="none"/><w:right w:val="none"/><w:insideV w:val="none"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tblGrid>
        <w:gridCol w:w="2400"/><w:gridCol w:w="1800"/><w:gridCol w:w="1800"/><w:gridCol w:w="1800"/><w:gridCol w:w="1560"/>
      </w:tblGrid>
      {row(["Engine Module", "Parse + Layout", "Peak RSS", "Output Backends", "License"], header=True)}
      {row(["oxdoc-docx", "&lt; 10 ms", "18 MB", "SVG / PNG / PDF", "MIT / Apache-2.0"])}
      {row(["oxdoc-pptx", "&lt; 15 ms", "24 MB", "SVG / PNG / PDF", "MIT / Apache-2.0"], stripe=True)}
      {row(["oxdoc-xlsx (1M rows)", "&lt; 25 ms", "&lt; 240 MB", "Viewport / PDF", "MIT / Apache-2.0"])}
      {row(["oxdoc-wasm (Browser)", "&lt; 20 ms", "Sandbox", "SVG / PNG / PDF", "MIT / Apache-2.0"], stripe=True)}
    </w:tbl>

    <w:p>
      <w:pPr><w:spacing w:before="240" w:after="80"/></w:pPr>
      <w:r><w:rPr><w:b/><w:sz w:val="28"/><w:color w:val="0F172A"/></w:rPr><w:t>3. Zero-Backend Browser Integration</w:t></w:r>
    </w:p>
    <w:p>
      <w:r><w:t>Because the entire layout and rendering stack compiles cleanly to wasm32-unknown-unknown, sensitive contracts and financial models can be previewed and exported to vector PDF entirely inside the user's browser without ever uploading files to a remote server.</w:t></w:r>
    </w:p>

    <w:sectPr>
      <w:pgSz w:w="11906" w:h="16838"/>
      <w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134"/>
    </w:sectPr>
  </w:body>
</w:document>"""

    write_zip(
        SAMPLES / "quarterly-report.docx",
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "word/_rels/document.xml.rels": doc_rels,
            "word/styles.xml": styles,
            "word/document.xml": document,
        },
    )


def build_pptx() -> None:
    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"""

    pres_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/>
</Relationships>"""

    presentation = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
    <p:sldId id="257" r:id="rId2"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"""

    theme = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="oxdoc">
  <a:themeElements>
    <a:clrScheme name="oxdoc">
      <a:dk1><a:srgbClr val="0F172A"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1E293B"/></a:dk2>
      <a:lt2><a:srgbClr val="F1F5F9"/></a:lt2>
      <a:accent1><a:srgbClr val="2563EB"/></a:accent1>
      <a:accent2><a:srgbClr val="10B981"/></a:accent2>
      <a:accent3><a:srgbClr val="F59E0B"/></a:accent3>
      <a:accent4><a:srgbClr val="8B5CF6"/></a:accent4>
      <a:accent5><a:srgbClr val="06B6D4"/></a:accent5>
      <a:accent6><a:srgbClr val="EC4899"/></a:accent6>
      <a:hlink><a:srgbClr val="2563EB"/></a:hlink>
      <a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="oxdoc">
      <a:majorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface="Noto Sans CJK SC"/><a:cs typeface="DejaVu Sans"/></a:majorFont>
      <a:minorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface="Noto Sans CJK SC"/><a:cs typeface="DejaVu Sans"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="oxdoc"><a:fillStyleLst/><a:lnStyleLst/><a:effectStyleLst/><a:bgFillStyleLst/></a:fmtScheme>
  </a:themeElements>
</a:theme>"""

    def card(sid: int, x: int, y: int, cx: int, cy: int, fill: str, stroke: str, badge: str, title: str, body: str) -> str:
        return f"""<p:sp>
  <p:nvSpPr><p:cNvPr id="{sid}" name="Card {sid}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
  <p:spPr>
    <a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>
    <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 8000"/></a:avLst></a:prstGeom>
    <a:solidFill><a:srgbClr val="{fill}"/></a:solidFill>
    <a:ln w="19050"><a:solidFill><a:srgbClr val="{stroke}"/></a:solidFill></a:ln>
  </p:spPr>
  <p:txBody>
    <a:bodyPr lIns="228600" tIns="200000" rIns="228600" bIns="180000" anchor="t"/>
    <a:lstStyle/>
    <a:p>
      <a:pPr><a:spcAft><a:spcPts val="600"/></a:spcAft></a:pPr>
      <a:r><a:rPr lang="en-US" sz="1200" b="1"><a:solidFill><a:srgbClr val="{stroke}"/></a:solidFill></a:rPr><a:t>{badge}</a:t></a:r>
    </a:p>
    <a:p>
      <a:pPr><a:spcAft><a:spcPts val="800"/></a:spcAft></a:pPr>
      <a:r><a:rPr lang="en-US" sz="2000" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>{title}</a:t></a:r>
    </a:p>
    <a:p>
      <a:r><a:rPr lang="en-US" sz="1400"><a:solidFill><a:srgbClr val="475569"/></a:solidFill></a:rPr><a:t>{body}</a:t></a:r>
    </a:p>
  </p:txBody>
</p:sp>"""

    slide1 = f"""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="F8FAFC"/></a:solidFill></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <!-- Top Dark Hero Header -->
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Banner"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="0" y="0"/><a:ext cx="12192000" cy="2350000"/></a:xfrm>
          <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
          <a:gradFill>
            <a:gsLst>
              <a:gs pos="0"><a:srgbClr val="0B1120"/></a:gs>
              <a:gs pos="100000"><a:srgbClr val="1E3A8A"/></a:gs>
            </a:gsLst>
            <a:lin ang="2700000" scaled="1"/>
          </a:gradFill>
        </p:spPr>
        <p:txBody>
          <a:bodyPr lIns="685800" tIns="480000" rIns="685800" bIns="300000" anchor="ctr"/>
          <a:lstStyle/>
          <a:p>
            <a:pPr><a:spcAft><a:spcPts val="800"/></a:spcAft></a:pPr>
            <a:r><a:rPr lang="en-US" sz="1300" b="1"><a:solidFill><a:srgbClr val="60A5FA"/></a:solidFill></a:rPr><a:t>OXDOC · PURE-RUST OFFICE ENGINE</a:t></a:r>
          </a:p>
          <a:p>
            <a:pPr><a:spcAft><a:spcPts val="600"/></a:spcAft></a:pPr>
            <a:r><a:rPr lang="en-US" sz="3600" b="1"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>Unified Document Rendering Pipeline</a:t></a:r>
          </a:p>
          <a:p>
            <a:r><a:rPr lang="en-US" sz="1600"><a:solidFill><a:srgbClr val="CBD5E1"/></a:solidFill></a:rPr><a:t>One memory-safe Rust core powering DOCX, PPTX, XLSX, SVG, PNG, vector PDF, and WebAssembly.</a:t></a:r>
          </a:p>
        </p:txBody>
      </p:sp>

      {card(3, 685800, 2850000, 3350000, 3200000, "FFFFFF", "2563EB", "STAGE 01 · PARSE", "OOXML &amp; CFBF", "Streaming bounded ZIP/XML parser with security fuses, legacy OLE2 support, and Standard/Agile decryption.")}
      {card(4, 4421000, 2850000, 3350000, 3200000, "FFFFFF", "10B981", "STAGE 02 · LAYOUT", "Shaping &amp; Grid", "OpenType shaping via rustybuzz, UAX #14 + CJK kinsoku, 187 preset shapes, and 1M-row columnar spreadsheet layout.")}
      {card(5, 8156200, 2850000, 3350000, 3200000, "FFFFFF", "8B5CF6", "STAGE 03 · RENDER", "Vector &amp; Raster", "Shared ScenePage IR outputting crisp SVG, tiny-skia PNG, pure-Rust PDF 1.7, and zero-backend WASM.")}
    </p:spTree>
  </p:cSld>
</p:sld>"""

    slide2 = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr/>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="685800" y="457200"/><a:ext cx="10820400" cy="800000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
        <p:txBody>
          <a:bodyPr/>
          <a:lstStyle/>
          <a:p><a:r><a:rPr lang="en-US" sz="3000" b="1"><a:solidFill><a:srgbClr val="0F172A"/></a:solidFill></a:rPr><a:t>Why Pure-Rust Rendering Matters</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
      <p:sp>
        <p:nvSpPr><p:cNvPr id="3" name="Callout"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr>
          <a:xfrm><a:off x="685800" y="1500000"/><a:ext cx="10820400" cy="4400000"/></a:xfrm>
          <a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 5000"/></a:avLst></a:prstGeom>
          <a:solidFill><a:srgbClr val="F1F5F9"/></a:solidFill>
          <a:ln w="12700"><a:solidFill><a:srgbClr val="CBD5E1"/></a:solidFill></a:ln>
        </p:spPr>
        <p:txBody>
          <a:bodyPr lIns="360000" tIns="360000" rIns="360000" bIns="300000"/>
          <a:lstStyle/>
          <a:p><a:pPr><a:spcAft><a:spcPts val="1400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2000" b="1"><a:solidFill><a:srgbClr val="1E3A8A"/></a:solidFill></a:rPr><a:t>1. Zero External Processes — single Rust binary or browser WASM module.</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="1400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2000" b="1"><a:solidFill><a:srgbClr val="047857"/></a:solidFill></a:rPr><a:t>2. Zero AGPL / GPL — MIT OR Apache-2.0 dual-licensed for commercial products.</a:t></a:r></a:p>
          <a:p><a:pPr><a:spcAft><a:spcPts val="1400"/></a:spcAft></a:pPr><a:r><a:rPr lang="en-US" sz="2000" b="1"><a:solidFill><a:srgbClr val="6D28D9"/></a:solidFill></a:rPr><a:t>3. Millisecond Cold Start — ideal for serverless functions, edge workers, and desktop apps.</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:sld>"""

    write_zip(
        SAMPLES / "architecture-deck.pptx",
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "ppt/_rels/presentation.xml.rels": pres_rels,
            "ppt/presentation.xml": presentation,
            "ppt/theme/theme1.xml": theme,
            "ppt/slides/slide1.xml": slide1,
            "ppt/slides/slide2.xml": slide2,
        },
    )


def build_xlsx() -> None:
    content_types = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"""

    rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"""

    wb_rels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"""

    workbook = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Q3 Summary" sheetId="1" r:id="rId1"/>
    <sheet name="Regional Detail" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"""

    styles = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="2">
    <numFmt numFmtId="164" formatCode="$#,##0"/>
    <numFmt numFmtId="165" formatCode="0.0%"/>
  </numFmts>
  <fonts count="4">
    <font><sz val="11"/><color rgb="FF1E293B"/><name val="DejaVu Sans"/></font>
    <font><b/><sz val="14"/><color rgb="FFFFFFFF"/><name val="DejaVu Sans"/></font>
    <font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="DejaVu Sans"/></font>
    <font><b/><sz val="11"/><color rgb="FF0F172A"/><name val="DejaVu Sans"/></font>
  </fonts>
  <fills count="5">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF0F172A"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FF1E3A8A"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEFF6FF"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FFCBD5E1"/></left>
      <right style="thin"><color rgb="FFCBD5E1"/></right>
      <top style="thin"><color rgb="FFCBD5E1"/></top>
      <bottom style="thin"><color rgb="FFCBD5E1"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="7">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment vertical="center"/></xf>
    <xf numFmtId="0" fontId="2" fillId="3" borderId="1" applyFont="1" applyFill="1" applyBorder="1" applyAlignment="1"><alignment horizontal="center" vertical="center"/></xf>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="164" fontId="3" fillId="4" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="3" fillId="4" borderId="1" applyFont="1" applyFill="1" applyBorder="1"/>
  </cellXfs>
</styleSheet>"""

    sheet1 = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols>
    <col min="1" max="1" width="24" customWidth="1"/>
    <col min="2" max="5" width="15" customWidth="1"/>
    <col min="6" max="6" width="14" customWidth="1"/>
  </cols>
  <sheetData>
    <row r="1" ht="30" customHeight="1">
      <c r="A1" t="inlineStr" s="1"><is><t>oxdoc Financial Model — 2026 Q1-Q3 Revenue &amp; Live Formulas</t></is></c>
      <c r="B1" s="1"/><c r="C1" s="1"/><c r="D1" s="1"/><c r="E1" s="1"/><c r="F1" s="1"/>
    </row>
    <row r="2" ht="24" customHeight="1">
      <c r="A2" t="inlineStr" s="2"><is><t>Business Line</t></is></c>
      <c r="B2" t="inlineStr" s="2"><is><t>Q1 Actual</t></is></c>
      <c r="C2" t="inlineStr" s="2"><is><t>Q2 Actual</t></is></c>
      <c r="D2" t="inlineStr" s="2"><is><t>Q3 Actual</t></is></c>
      <c r="E2" t="inlineStr" s="2"><is><t>YTD Total</t></is></c>
      <c r="F2" t="inlineStr" s="2"><is><t>Q3 Share</t></is></c>
    </row>
    <row r="3" ht="21" customHeight="1">
      <c r="A3" t="inlineStr" s="0"><is><t>Enterprise Cloud SaaS</t></is></c>
      <c r="B3" s="3"><v>420000</v></c>
      <c r="C3" s="3"><v>485000</v></c>
      <c r="D3" s="3"><v>560000</v></c>
      <c r="E3" s="3"><f>SUM(B3:D3)</f></c>
      <c r="F3" s="4"><f>D3/$D$7</f></c>
    </row>
    <row r="4" ht="21" customHeight="1">
      <c r="A4" t="inlineStr" s="0"><is><t>Private Deployment</t></is></c>
      <c r="B4" s="3"><v>310000</v></c>
      <c r="C4" s="3"><v>345000</v></c>
      <c r="D4" s="3"><v>390000</v></c>
      <c r="E4" s="3"><f>SUM(B4:D4)</f></c>
      <c r="F4" s="4"><f>D4/$D$7</f></c>
    </row>
    <row r="5" ht="21" customHeight="1">
      <c r="A5" t="inlineStr" s="0"><is><t>Browser WASM SDK</t></is></c>
      <c r="B5" s="3"><v>165000</v></c>
      <c r="C5" s="3"><v>210000</v></c>
      <c r="D5" s="3"><v>275000</v></c>
      <c r="E5" s="3"><f>SUM(B5:D5)</f></c>
      <c r="F5" s="4"><f>D5/$D$7</f></c>
    </row>
    <row r="6" ht="21" customHeight="1">
      <c r="A6" t="inlineStr" s="0"><is><t>OEM &amp; Support</t></is></c>
      <c r="B6" s="3"><v>120000</v></c>
      <c r="C6" s="3"><v>138000</v></c>
      <c r="D6" s="3"><v>155000</v></c>
      <c r="E6" s="3"><f>SUM(B6:D6)</f></c>
      <c r="F6" s="4"><f>D6/$D$7</f></c>
    </row>
    <row r="7" ht="24" customHeight="1">
      <c r="A7" t="inlineStr" s="6"><is><t>Total Revenue</t></is></c>
      <c r="B7" s="5"><f>SUM(B3:B6)</f></c>
      <c r="C7" s="5"><f>SUM(C3:C6)</f></c>
      <c r="D7" s="5"><f>SUM(D3:D6)</f></c>
      <c r="E7" s="5"><f>SUM(E3:E6)</f></c>
      <c r="F7" s="4"><f>SUM(F3:F6)</f></c>
    </row>
  </sheetData>
  <mergeCells count="1"><mergeCell ref="A1:F1"/></mergeCells>
  <pageSetup orientation="landscape" paperSize="9"/>
</worksheet>"""

    sheet2 = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols><col min="1" max="4" width="18" customWidth="1"/></cols>
  <sheetData>
    <row r="1" ht="24" customHeight="1">
      <c r="A1" t="inlineStr" s="2"><is><t>Region</t></is></c>
      <c r="B1" t="inlineStr" s="2"><is><t>Active Customers</t></is></c>
      <c r="C1" t="inlineStr" s="2"><is><t>ARR</t></is></c>
      <c r="D1" t="inlineStr" s="2"><is><t>NRR</t></is></c>
    </row>
    <row r="2"><c r="A2" t="inlineStr" s="0"><is><t>APAC</t></is></c><c r="B2" s="0"><v>142</v></c><c r="C2" s="3"><v>1860000</v></c><c r="D2" s="4"><v>1.24</v></c></row>
    <row r="3"><c r="A3" t="inlineStr" s="0"><is><t>North America</t></is></c><c r="B3" s="0"><v>96</v></c><c r="C3" s="3"><v>1420000</v></c><c r="D3" s="4"><v>1.19</v></c></row>
    <row r="4"><c r="A4" t="inlineStr" s="0"><is><t>Europe</t></is></c><c r="B4" s="0"><v>68</v></c><c r="C4" s="3"><v>940000</v></c><c r="D4" s="4"><v>1.15</v></c></row>
  </sheetData>
</worksheet>"""

    write_zip(
        SAMPLES / "financial-model.xlsx",
        {
            "[Content_Types].xml": content_types,
            "_rels/.rels": rels,
            "xl/_rels/workbook.xml.rels": wb_rels,
            "xl/workbook.xml": workbook,
            "xl/styles.xml": styles,
            "xl/worksheets/sheet1.xml": sheet1,
            "xl/worksheets/sheet2.xml": sheet2,
        },
    )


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
    (SAMPLES / "revenue-summary.csv").write_text(content, encoding="utf-8")


if __name__ == "__main__":
    build_docx()
    build_pptx()
    build_xlsx()
    build_csv()
    for p in sorted(SAMPLES.iterdir()):
        print(f"Generated {p.name} ({p.stat().st_size} bytes)")

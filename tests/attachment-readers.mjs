import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const helperUrl = new URL(
  "../src-tauri/resources/office-reader/reader.mjs",
  import.meta.url,
);
const helper = fileURLToPath(helperUrl);
const require = createRequire(helperUrl);
const JSZip = require("jszip");

async function withOfficeFile(extension, entries, run) {
  const dir = await mkdtemp(join(tmpdir(), "hino-office-"));
  try {
    const file = join(dir, `中文 附件.${extension}`);
    const archive = new JSZip();
    for (const [name, value] of Object.entries(entries))
      archive.file(name, value);
    await writeFile(
      file,
      await archive.generateAsync({
        type: "nodebuffer",
        compression: "DEFLATE",
      }),
    );
    await run(file);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

function read(kind, file, args) {
  return spawnSync(
    process.execPath,
    [
      "--permission",
      `--allow-fs-read=${dirname(helper)}`,
      `--allow-fs-read=${file}`,
      helper,
      kind,
      file,
    ],
    {
      input: JSON.stringify(args),
      encoding: "utf8",
      timeout: 15000,
    },
  );
}

const relationships =
  "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const packageRelationships =
  "http://schemas.openxmlformats.org/package/2006/relationships";
const contentTypes =
  "http://schemas.openxmlformats.org/package/2006/content-types";
const mainContentType = "application/vnd.openxmlformats-officedocument";
const png =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO/aD1kAAAAASUVORK5CYII=";

const word = {
  "[Content_Types].xml": `<Types xmlns="${contentTypes}">
    <Default Extension="png" ContentType="image/png"/>
    <Override PartName="/word/document.xml" ContentType="${mainContentType}.wordprocessingml.document.main+xml"/>
    </Types>`,
  "_rels/.rels": `<Relationships xmlns="${packageRelationships}"><Relationship Id="rId1" Type="${relationships}/officeDocument" Target="word/document.xml"/></Relationships>`,
  "word/_rels/document.xml.rels": `<Relationships xmlns="${packageRelationships}">
    <Relationship Id="rId2" Type="${relationships}/image" Target="media/picture.png"/>
    <Relationship Id="rId3" Type="${relationships}/image" Target="file:///missing-private.png" TargetMode="External"/>
    </Relationships>`,
  "word/document.xml": `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    xmlns:r="${relationships}"
    xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
    xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>验收章节</w:t></w:r></w:p>
    <w:p><w:r><w:t>&lt;script&gt;正文&lt;/script&gt;</w:t></w:r></w:p>
    <w:tbl><w:tr><w:tc><w:p><w:r><w:t>表格内容</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
    <w:p><w:r><w:drawing><wp:inline><wp:docPr id="1" name="Picture" descr="嵌入图片"/>
    <a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rId2"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>
    <w:p><w:r><w:drawing><wp:inline><wp:docPr id="2" name="External"/>
    <a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rId3"/></pic:blipFill></pic:pic></a:graphicData></a:graphic>
    </wp:inline></w:drawing></w:r></w:p>
    </w:body></w:document>`,
  "word/media/picture.png": Buffer.from(png, "base64"),
};

test("Word projects the selected section as structured text and tables", async () => {
  await withOfficeFile("docx", word, (file) => {
    const result = read("docx", file, { section: 1 });
    assert.equal(result.status, 0, result.stderr);
    const value = JSON.parse(result.stdout);
    assert.deepEqual(value.sections, [{ id: 1, title: "验收章节", level: 1 }]);
    assert.equal(value.blocks[1].text, "<script>正文</script>");
    assert.deepEqual(value.blocks[2].rows, [["表格内容"]]);
    assert.deepEqual(value.images, [{ id: 1, alt: "嵌入图片" }]);
  });
});

test("Word returns only the explicitly selected internal image", async () => {
  await withOfficeFile("docx", word, (file) => {
    const result = read("docx", file, { image: 1 });
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), {
      kind: "image",
      mime: "image/png",
      base64: png,
    });
    assert.notEqual(read("docx", file, { image: 2 }).status, 0);
  });
});

test("Word table continuations address rows and columns beyond the first window", async () => {
  const table =
    "<w:tbl>" +
    Array.from(
      { length: 31 },
      (_, row) =>
        "<w:tr>" +
        Array.from(
          { length: 17 },
          (_, column) =>
            `<w:tc><w:p><w:r><w:t>${row + 1}/${column + 1}</w:t></w:r></w:p></w:tc>`,
        ).join("") +
        "</w:tr>",
    ).join("") +
    "</w:tbl>";
  const large = {
    ...word,
    "word/document.xml": word["word/document.xml"].replace(
      /<w:tbl>.*?<\/w:tbl>/s,
      table,
    ),
  };
  await withOfficeFile("docx", large, (file) => {
    const first = read("docx", file, {});
    assert.equal(first.status, 0, first.stderr);
    const initial = JSON.parse(first.stdout).blocks[2];
    assert.equal(initial.rowCount, 31);
    assert.equal(initial.columnCount, 17);
    assert.equal(initial.nextRow, 31);
    assert.equal(initial.nextColumn, 17);
    assert.equal(initial.rows[29][15], "30/16");

    const continued = read("docx", file, {
      table: 3,
      row: initial.nextRow,
      column: initial.nextColumn,
    });
    assert.equal(continued.status, 0, continued.stderr);
    const value = JSON.parse(continued.stdout);
    assert.equal(value.blocks.length, 1);
    const window = value.blocks[0];
    assert.equal(window.index, 3);
    assert.equal(window.row, 31);
    assert.equal(window.column, 17);
    assert.deepEqual(window.rows, [["31/17"]]);
    assert.equal(window.nextRow, null);
    assert.equal(window.nextColumn, null);
    assert.notEqual(read("docx", file, { table: 3, row: 32 }).status, 0);
  });
});

const sheetns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const excel = {
  "[Content_Types].xml": `<Types xmlns="${contentTypes}">
    <Override PartName="/xl/workbook.xml" ContentType="${mainContentType}.spreadsheetml.sheet.main+xml"/>
    <Override PartName="/xl/worksheets/sheet1.xml" ContentType="${mainContentType}.spreadsheetml.worksheet+xml"/>
    <Override PartName="/xl/worksheets/sheet2.xml" ContentType="${mainContentType}.spreadsheetml.worksheet+xml"/>
    </Types>`,
  "_rels/.rels": `<Relationships xmlns="${packageRelationships}"><Relationship Id="rId1" Type="${relationships}/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
  "xl/_rels/workbook.xml.rels": `<Relationships xmlns="${packageRelationships}">
    <Relationship Id="rId1" Type="${relationships}/worksheet" Target="worksheets/sheet1.xml"/>
    <Relationship Id="rId2" Type="${relationships}/worksheet" Target="worksheets/sheet2.xml"/>
    </Relationships>`,
  "xl/workbook.xml": `<workbook xmlns="${sheetns}" xmlns:r="${relationships}">
    <sheets><sheet name="其他" sheetId="1" r:id="rId1"/><sheet name="统计" sheetId="2" r:id="rId2"/></sheets>
    </workbook>`,
  "xl/worksheets/sheet1.xml": `<worksheet xmlns="${sheetns}"><sheetData/></worksheet>`,
  "xl/worksheets/sheet2.xml": `<worksheet xmlns="${sheetns}"><dimension ref="A1:E2"/><sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>中文表头</t></is></c>
    <c r="C1"><f t="shared" si="0" ref="C1:C2">A1*0</f><v>0</v></c>
    <c r="D1" t="b"><f>FALSE()</f><v>0</v></c><c r="E1"><f>2+3</f></c></row>
    <row r="2"><c r="C2"><f t="shared" si="0"/><v>0</v></c></row>
    </sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells></worksheet>`,
};

test("Excel preserves coordinates, merged cells, shared formulas, and existing cached values", async () => {
  await withOfficeFile("xlsx", excel, (file) => {
    const result = read("xlsx", file, { sheet: "统计", range: "A1:E2" });
    assert.equal(result.status, 0, result.stderr);
    const value = JSON.parse(result.stdout);
    assert.deepEqual(value.sheets, ["其他", "统计"]);
    const [first, second] = value.rows;
    assert.equal(first[0].value, "中文表头");
    assert.equal(first[1].mergedFrom, "A1");
    assert.deepEqual(first[2], {
      address: "C1",
      value: 0,
      formula: "A1*0",
      cached: true,
    });
    assert.deepEqual(first[3], {
      address: "D1",
      value: false,
      formula: "FALSE()",
      cached: true,
    });
    assert.deepEqual(first[4], {
      address: "E1",
      value: null,
      formula: "2+3",
      cached: false,
    });
    assert.deepEqual(second[2], {
      address: "C2",
      value: 0,
      formula: "A2*0",
      cached: true,
    });
  });
});

test("Excel rejects oversized explicit cell ranges", async () => {
  await withOfficeFile("xlsx", excel, (file) => {
    const result = read("xlsx", file, { range: "A1:XFD1048576" });
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /范围/);
  });
});

test("Excel preview starts at the first used row in a sparse sheet", async () => {
  const sparse = {
    ...excel,
    "xl/worksheets/sheet2.xml": `<worksheet xmlns="${sheetns}">
      <dimension ref="D100:D100"/><sheetData><row r="100">
      <c r="D100"><v>17</v></c></row></sheetData>
      </worksheet>`,
  };
  await withOfficeFile("xlsx", sparse, (file) => {
    const result = read("xlsx", file, { sheet: "统计" });
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout).rows, [
      [{ address: "D100", value: 17 }],
    ]);
  });
});

test("Office rejects an oversized decompressed ZIP entry before conversion", async () => {
  await withOfficeFile(
    "docx",
    { ...word, "word/media/unreferenced.txt": Buffer.alloc(33 * 1024 * 1024) },
    (file) => {
      const result = read("docx", file, {});
      assert.notEqual(result.status, 0);
      assert.match(result.stderr, /解包/);
    },
  );
});

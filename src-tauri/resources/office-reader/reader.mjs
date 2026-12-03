import { open } from "node:fs/promises";
import { posix } from "node:path";
import mammoth from "mammoth";
import { parseFragment } from "parse5";
import { SaxesParser } from "saxes";
import { read as readWorkbook, utils } from "xlsx";
import yauzl from "yauzl";

const MiB = 1024 * 1024;
const maxArchiveBytes = 32 * MiB;
const maxEntryBytes = 32 * MiB;
const maxExpandedBytes = 96 * MiB;
const maxArchiveEntries = 8000;
const maxImageBytes = 4 * MiB;
const maxOutputBytes = 384 * 1024;
const supportedImages = new Set(["image/png", "image/jpeg", "image/webp"]);
const failure = (message) =>
  Object.assign(new Error(message), { publicMessage: message });

async function readFile(file) {
  const handle = await open(file, "r");
  try {
    const info = await handle.stat();
    if (!info.isFile() || info.size > maxArchiveBytes)
      throw failure("Office 附件超过读取大小限制。");
    const buffer = Buffer.alloc(info.size);
    let offset = 0;
    while (offset < buffer.length) {
      const { bytesRead } = await handle.read(
        buffer,
        offset,
        buffer.length - offset,
        offset,
      );
      if (bytesRead === 0) throw failure("Office 附件内容不完整。");
      offset += bytesRead;
    }
    return buffer;
  } finally {
    await handle.close();
  }
}

async function verifyZip(buffer, use) {
  const zip = await yauzl.fromBufferPromise(buffer, {
    lazyEntries: true,
    autoClose: false,
    strictFileNames: true,
  });
  try {
    if (zip.entryCount > maxArchiveEntries)
      throw failure("Office 文件包含太多解包项目。");
    const entries = new Map();
    let expanded = 0;
    for await (const entry of zip.eachEntry()) {
      const key = entry.fileName.toLowerCase();
      if (entries.has(key) || entry.isEncrypted())
        throw failure("Office 文件包含重复或加密的解包项目。");
      if (entry.uncompressedSize > maxEntryBytes)
        throw failure("Office 文件单项解包大小超过限制。");
      entries.set(key, entry);
      if (key.endsWith("/") && !entry.uncompressedSize) continue;
      const stream = await zip.openReadStreamPromise(entry);
      for await (const chunk of stream) {
        expanded += chunk.length;
        if (expanded > maxExpandedBytes)
          throw failure("Office 文件解包总大小超过限制。");
      }
    }
    return await use({
      has: (name) => entries.has(name.toLowerCase()),
      xml: async (name) => {
        const entry = entries.get(name.toLowerCase());
        if (!entry) return null;
        const chunks = [];
        for await (const chunk of await zip.openReadStreamPromise(entry))
          chunks.push(chunk);
        return Buffer.concat(chunks).toString("utf8");
      },
    });
  } finally {
    zip.close();
  }
}

function positive(value, max, name) {
  if (!Number.isSafeInteger(value) || value < 1 || value > max) {
    throw failure(`${name}超出可读取范围。`);
  }
  return value;
}

function imageSignature(bytes, mime) {
  switch (mime) {
    case "image/png":
      return bytes
        .subarray(0, 8)
        .equals(Buffer.from("89504e470d0a1a0a", "hex"));
    case "image/jpeg":
      return bytes.subarray(0, 3).equals(Buffer.from("ffd8ff", "hex"));
    case "image/webp":
      return (
        bytes.length >= 12 &&
        bytes.toString("ascii", 0, 4) === "RIFF" &&
        bytes.toString("ascii", 8, 12) === "WEBP"
      );
    default:
      return false;
  }
}

function textAndImages(node, renderedImages, limit) {
  const parts = [];
  const images = [];
  const stack = [node];
  let remaining = limit;
  while (stack.length) {
    const item = stack.pop();
    if (item.nodeName === "#text" && remaining > 0) {
      const text = item.value.slice(0, remaining);
      parts.push(text);
      remaining -= text.length;
    } else if (item.tagName === "br" && remaining > 0) {
      parts.push("\n");
      remaining--;
    } else if (item.tagName === "img") {
      const src = item.attrs.find(({ name }) => name === "src")?.value;
      const id = renderedImages.get(src);
      if (id && images.length < 32) {
        const alt = item.attrs.find(({ name }) => name === "alt")?.value ?? "";
        images.push({ id, alt: alt.slice(0, 200) });
      }
    } else if (item.childNodes) {
      for (let i = item.childNodes.length - 1; i >= 0; --i)
        stack.push(item.childNodes[i]);
    }
  }
  return { text: parts.join("").trim(), images };
}

function wordTable(node, renderedImages, row, column) {
  const isCell = ({ tagName }) => tagName === "td" || tagName === "th";
  const allRows = node.childNodes.flatMap((group) =>
    (group.childNodes ?? []).filter(({ tagName }) => tagName === "tr"),
  );
  const rowCount = allRows.length;
  const columnCount = allRows.reduce(
    (max, tableRow) => Math.max(max, tableRow.childNodes.filter(isCell).length),
    0,
  );
  if (row > Math.max(1, rowCount) || column > Math.max(1, columnCount)) {
    throw failure("Word 表格的行或列超出范围。");
  }
  const rowLimit = 30;
  const columnLimit = 16;
  const columnEnd = column - 1 + columnLimit;
  const byteLimit = 96 * 1024;
  const rows = [];
  const images = [];
  let bytes = 0;
  for (const tableRow of allRows.slice(row - 1, row - 1 + rowLimit)) {
    const cells = tableRow.childNodes
      .filter(isCell)
      .slice(column - 1, columnEnd)
      .map((cell) => textAndImages(cell, renderedImages, 400));
    const text = cells.map((cell) => cell.text);
    bytes += Buffer.byteLength(JSON.stringify(text));
    if (bytes > byteLimit) break;
    rows.push(text);
    for (const cell of cells) {
      images.push(...cell.images.slice(0, Math.max(0, 32 - images.length)));
    }
  }
  const nextRow = row + rows.length <= rowCount ? row + rows.length : null;
  const nextColumn = columnEnd < columnCount ? columnEnd + 1 : null;
  return {
    rows,
    images,
    row,
    column,
    rowCount,
    columnCount,
    nextRow,
    nextColumn,
    truncated: nextRow !== null || nextColumn !== null,
  };
}

async function document(buffer, args) {
  const table =
    args.table == null ? null : positive(args.table, 2500, "表格编号");
  if (
    table != null &&
    [args.image, args.section, args.start, args.limit].some(
      (value) => value != null,
    )
  ) {
    throw failure("Word 表格读取只能指定表格及起始行、列。");
  }
  if (table == null && (args.row != null || args.column != null)) {
    throw failure("请先指定 Word 表格编号。");
  }
  const row =
    args.row == null
      ? 1
      : positive(args.row, Number.MAX_SAFE_INTEGER, "表格起始行");
  const column =
    args.column == null
      ? 1
      : positive(args.column, Number.MAX_SAFE_INTEGER, "表格起始列");
  const selectedImage =
    args.image == null ? null : positive(args.image, 128, "图片编号");
  const renderedImages = new Map();
  const styleMap = Array.from(
    { length: 6 },
    (_, index) => `p.Heading${index + 1} => h${index + 1}:fresh`,
  );
  styleMap.unshift("p.Title => h1:fresh");
  let selected;
  const converted = await mammoth.convertToHtml(
    { buffer },
    {
      externalFileAccess: false,
      includeEmbeddedStyleMap: false,
      styleMap,
      convertImage: mammoth.images.imgElement(async (image) => {
        const mime = image.contentType?.toLowerCase();
        if (!supportedImages.has(mime) || renderedImages.size >= 128) return {};
        const bytes = await image.readAsBuffer();
        if (!imageSignature(bytes, mime) || bytes.length > maxImageBytes)
          return {};
        const id = renderedImages.size + 1;
        const src = `hino-embedded-${id}`;
        renderedImages.set(src, id);
        if (id === selectedImage)
          selected = { kind: "image", mime, base64: bytes.toString("base64") };
        return { src };
      }),
    },
  );
  if (selectedImage !== null) {
    if (!selected) throw failure("找不到可读取的内嵌图片。");
    return selected;
  }

  const blocks = [];
  const tables = new Map();
  const sections = [];
  let truncated = false;
  for (const node of parseFragment(converted.value).childNodes) {
    if (blocks.length >= 2500) {
      truncated = true;
      break;
    }
    const index = blocks.length + 1;
    if (node.tagName === "table") {
      tables.set(index, node);
      blocks.push({ kind: "table", index });
      continue;
    }
    const { text, images } = textAndImages(node, renderedImages, 2400);
    if (!text && !images.length) continue;
    if (/^h[1-6]$/.test(node.tagName ?? "") && sections.length < 120) {
      const level = Number(node.tagName[1]);
      const id = sections.length + 1;
      sections.push({ id, title: text.slice(0, 200), level, block: index });
      blocks.push({ kind: "heading", index, level, text, images });
    } else {
      blocks.push({ kind: "paragraph", index, text, images });
    }
  }

  let window = blocks;
  if (table != null) {
    if (!tables.has(table)) throw failure("找不到指定的 Word 表格。");
    window = [blocks[table - 1]];
  } else if (args.section != null) {
    const id = positive(args.section, 120, "章节编号");
    const section = sections[id - 1];
    if (!section) throw failure("找不到指定章节。");
    const next = sections.slice(id).find(({ level }) => level <= section.level);
    window = blocks.slice(section.block - 1, next ? next.block - 1 : undefined);
  }
  const start = args.start == null ? 1 : positive(args.start, 2500, "起始段落");
  const limit = args.limit == null ? 30 : positive(args.limit, 100, "段落数量");
  const visible = [];
  let bytes = 0;
  for (const block of window.slice(start - 1, start - 1 + limit)) {
    const result =
      block.kind === "table"
        ? {
            ...block,
            ...wordTable(tables.get(block.index), renderedImages, row, column),
          }
        : block;
    bytes += Buffer.byteLength(JSON.stringify(result));
    if (bytes > maxOutputBytes / 2) {
      truncated = true;
      break;
    }
    visible.push(result);
    truncated ||= result.truncated === true;
  }
  return {
    kind: "document",
    sections: sections.map(({ id, title, level }) => ({ id, title, level })),
    blocks: visible,
    images: [
      ...new Map(
        visible.flatMap(({ images }) =>
          images.map((image) => [image.id, image]),
        ),
      ).values(),
    ],
    start,
    nextStart:
      start + visible.length <= window.length ? start + visible.length : null,
    truncated,
  };
}

function parseRange(range) {
  if (
    typeof range !== "string" ||
    !/^\$?[a-z]{1,3}\$?[1-9]\d{0,6}(?::\$?[a-z]{1,3}\$?[1-9]\d{0,6})?$/i.test(
      range,
    )
  ) {
    throw failure("请输入有效的 Excel 单元格范围，例如 A1:D10。");
  }
  const bounds = utils.decode_range(range.toUpperCase().replaceAll("$", ""));
  const height = bounds.e.r - bounds.s.r + 1;
  const width = bounds.e.c - bounds.s.c + 1;
  if (
    bounds.e.r >= 1048576 ||
    bounds.e.c >= 16384 ||
    height < 1 ||
    width < 1 ||
    height > 100 ||
    width > 40 ||
    height * width > 600
  ) {
    throw failure("Excel 单元格范围超过限制，每次最多读取 600 个单元格。");
  }
  return bounds;
}

function parseXml(xml, events) {
  const parser = new SaxesParser({ xmlns: true });
  parser.on("doctype", () => {
    throw failure("Office XML 不支持外部实体或文档类型声明。");
  });
  for (const [event, handler] of Object.entries(events))
    parser.on(event, handler);
  parser.write(xml).close();
}

const attribute = (tag, name) => tag.attributes[name]?.value;

async function worksheetXml(archive, workbook, sheetIndex) {
  const workbookPart = (
    workbook.Directory.workbooks[0] ?? "xl/workbook.xml"
  ).replace(/^\//, "");
  if (!workbookPart.endsWith(".xml")) throw failure("仅支持 XLSX 工作簿。");
  const folder = posix.dirname(workbookPart);
  const rels = await archive.xml(
    posix.join(folder, "_rels", `${posix.basename(workbookPart)}.rels`),
  );
  const id = workbook.Workbook.Sheets[sheetIndex].id;
  let target;
  if (rels && id) {
    parseXml(rels, {
      opentag(tag) {
        if (
          tag.local === "Relationship" &&
          attribute(tag, "Id") === id &&
          attribute(tag, "Type")?.endsWith("/worksheet") &&
          attribute(tag, "TargetMode") !== "External"
        ) {
          target = attribute(tag, "Target");
        }
      },
    });
    if (
      !target ||
      /^[a-z][a-z\d+.-]*:/i.test(target) ||
      target.startsWith("//")
    ) {
      throw failure("找不到所选工作表的内部数据。");
    }
  }
  const part = target
    ? target.startsWith("/")
      ? target.slice(1)
      : posix.normalize(posix.join(folder, target))
    : `xl/worksheets/sheet${sheetIndex + 1}.xml`;
  const data = await archive.xml(part);
  if (data === null) throw failure("找不到所选工作表的数据。");
  return data;
}

function formulaCaches(xml, addresses) {
  const formulas = new Map();
  let address;
  let value;
  let formula;
  let inValue = false;
  parseXml(xml, {
    opentag(tag) {
      if (tag.local === "c") {
        address = attribute(tag, "r");
        value = undefined;
        formula = false;
      } else if (addresses.has(address)) {
        if (tag.local === "f") formula = true;
        if (tag.local === "v") {
          inValue = true;
          value = "";
        }
      }
    },
    text(text) {
      if (inValue && value.length < 8) value += text.slice(0, 8);
    },
    closetag(tag) {
      if (tag.local === "v") inValue = false;
      if (tag.local === "c" && address) {
        if (formula)
          formulas.set(address, value !== undefined && value.trim() !== "");
        address = undefined;
      }
    },
  });
  return formulas;
}

async function spreadsheet(buffer, archive, args) {
  const explicit = args.range == null ? null : parseRange(args.range);
  const { SheetNames: sheets } = readWorkbook(buffer, {
    type: "buffer",
    bookSheets: true,
  });
  if (!sheets?.length || sheets.length > 250)
    throw failure("Excel 工作表数量超出可读取范围。");
  const sheet = args.sheet ?? sheets[0];
  const index = sheets.indexOf(sheet);
  if (index === -1) throw failure("找不到指定工作表。");
  const workbook = readWorkbook(buffer, {
    type: "buffer",
    sheets: index,
    sheetRows: explicit ? explicit.e.r + 1 : 0,
    cellFormula: true,
    cellHTML: false,
    sheetStubs: true,
    xlfn: true,
  });
  const data = Object.hasOwn(workbook.Sheets, sheet)
    ? workbook.Sheets[sheet]
    : null;
  if (!data) throw failure("无法读取指定工作表。");
  const used = data["!ref"] ? utils.decode_range(data["!ref"]) : null;
  const bounds =
    explicit ??
    (used && {
      s: used.s,
      e: {
        r: Math.min(used.e.r, used.s.r + 39),
        c: Math.min(used.e.c, used.s.c + 14),
      },
    });
  if (!bounds) return { kind: "sheet", sheets, sheet, rows: [] };

  const rows = [];
  const addresses = new Set();
  for (let r = bounds.s.r; r <= bounds.e.r; r++) {
    const row = [];
    for (let c = bounds.s.c; c <= bounds.e.c; c++) {
      const address = utils.encode_cell({ r, c });
      row.push(address);
      addresses.add(address);
    }
    rows.push(row);
  }
  const merges = new Map();
  for (const { s, e } of data["!merges"] ?? []) {
    const source = utils.encode_cell(s);
    for (
      let r = Math.max(s.r, bounds.s.r);
      r <= Math.min(e.r, bounds.e.r);
      r++
    ) {
      for (
        let c = Math.max(s.c, bounds.s.c);
        c <= Math.min(e.c, bounds.e.c);
        c++
      ) {
        const address = utils.encode_cell({ r, c });
        if (address !== source) merges.set(address, source);
      }
    }
  }
  const cached = await worksheetXml(archive, workbook, index).then((xml) =>
    formulaCaches(xml, addresses),
  );
  const truncated =
    !explicit &&
    !!used &&
    utils.encode_range(used) !== utils.encode_range(bounds);
  return {
    kind: "sheet",
    sheets,
    sheet,
    range: utils.encode_range(bounds),
    truncated,
    rows: rows.map((row) =>
      row.map((address) => {
        const cell = data[address];
        const mergedFrom = merges.get(address);
        if (mergedFrom) return { address, value: null, mergedFrom };
        const value = cell?.t === "e" ? cell.w : cell?.v;
        const safeValue =
          typeof value === "string" ? value.slice(0, 300) : (value ?? null);
        if (!cell?.f) return { address, value: safeValue };
        const hasCache = cached.get(address) === true;
        return {
          address,
          value: hasCache ? safeValue : null,
          formula: cell.f.slice(0, 300),
          cached: hasCache,
        };
      }),
    ),
  };
}

async function main() {
  const [kind, path] = process.argv.slice(2);
  if (!["docx", "xlsx"].includes(kind) || !path)
    throw failure("不支持这种 Office 附件。");
  const chunks = [];
  let requestBytes = 0;
  for await (const chunk of process.stdin) {
    requestBytes += chunk.length;
    if (requestBytes > 8192) throw failure("附件读取参数过长。");
    chunks.push(chunk);
  }
  const args = JSON.parse(Buffer.concat(chunks).toString("utf8") || "{}");
  if (!args || typeof args !== "object" || Array.isArray(args))
    throw failure("附件读取参数无效。");
  const buffer = await readFile(path);
  const result = await verifyZip(buffer, async (archive) => {
    if (!archive.has("[Content_Types].xml"))
      throw failure("附件不是可读取的 Office 文档。");
    return kind === "docx"
      ? document(buffer, args)
      : spreadsheet(buffer, archive, args);
  });
  const text = JSON.stringify(result);
  const limit =
    result.kind === "image" ? (maxImageBytes * 4) / 3 + 128 : maxOutputBytes;
  if (Buffer.byteLength(text) > limit)
    throw failure("附件读取结果过长，请缩小读取范围。");
  process.stdout.write(text);
}

main().catch((error) => {
  process.stderr.write(
    error.publicMessage ?? "Office 附件已损坏或格式不受支持。",
  );
  process.exitCode = 1;
});

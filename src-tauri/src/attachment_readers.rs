use crate::attachments::{DOCX, PDF, XLSX};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::OnceLock,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::Semaphore,
};

const TEXT_LIMIT: u64 = 96 * 1024;
const IMAGE_LIMIT: u64 = 8 * 1024 * 1024;
const OFFICE_OUTPUT_LIMIT: u64 = 6 * 1024 * 1024;
const ERROR_OUTPUT_LIMIT: u64 = 16 * 1024;
const HELPER_TIMEOUT: Duration = Duration::from_secs(18);

static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();
static READERS: Semaphore = Semaphore::const_new(2);

pub fn set_resource_dir(path: PathBuf) {
    let _ = RESOURCE_DIR.set(path);
}

fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_owned()
    }
}

fn find_resource(relative: &str, test_file: &str) -> Option<PathBuf> {
    let installed = RESOURCE_DIR
        .get()
        .into_iter()
        .flat_map(|dir| [dir.join("resources").join(relative), dir.join(relative)]);
    #[cfg(debug_assertions)]
    let candidates = installed.chain(std::iter::once(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join(relative),
    ));
    #[cfg(not(debug_assertions))]
    let candidates = installed;
    candidates
        .map(|path| plain_path(&path))
        .find(|dir| dir.join(test_file).is_file())
}

pub fn pdf_bin_dir() -> Option<PathBuf> {
    find_resource("pdf-runtime/Library/bin", "pdftoppm.exe")
        .filter(|dir| dir.join("pdfinfo.exe").is_file())
}

pub(crate) fn office_kind(media_type: &str) -> Option<&'static str> {
    match media_type {
        DOCX => Some("docx"),
        XLSX => Some("xlsx"),
        _ => None,
    }
}

async fn bounded_output(reader: impl AsyncRead + Unpin, limit: u64) -> Result<Vec<u8>, String> {
    let mut result = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut result)
        .await
        .map_err(|_| "无法读取附件处理结果。".to_string())?;
    if result.len() as u64 > limit {
        return Err("附件读取结果超过大小限制。".into());
    }
    Ok(result)
}

struct HelperOutput {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

async fn run_helper(
    mut command: Command,
    input: Option<Vec<u8>>,
    output_limit: u64,
) -> Result<HelperOutput, String> {
    let _permit = READERS
        .acquire()
        .await
        .map_err(|_| "附件读取组件已退出。".to_string())?;
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let mut child = command
        .spawn()
        .map_err(|_| "无法启动附件读取组件，请检查 hino 安装。".to_string())?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();
    let write = async move {
        if let (Some(mut pipe), Some(data)) = (stdin, input) {
            pipe.write_all(&data)
                .await
                .map_err(|_| "无法向附件读取组件传入参数。".to_string())?;
        }
        Ok::<_, String>(())
    };
    let wait = async {
        child
            .wait()
            .await
            .map_err(|_| "附件读取组件异常退出。".to_string())
    };
    let (_, stdout, stderr, status) = tokio::time::timeout(HELPER_TIMEOUT, async {
        tokio::try_join!(
            write,
            bounded_output(stdout, output_limit),
            bounded_output(stderr, ERROR_OUTPUT_LIMIT),
            wait
        )
    })
    .await
    .map_err(|_| "读取附件超时，请缩小读取范围后重试。".to_string())??;
    Ok(HelperOutput {
        success: status.success(),
        stdout,
        stderr,
    })
}

fn helper_command(program: &Path, dir: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().current_dir(dir).env("LC_ALL", "C");
    for name in ["SYSTEMROOT", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

pub async fn read_office(path: &Path, media_type: &str, args: &Value) -> Result<Value, String> {
    let kind = office_kind(media_type).ok_or("该附件不是受支持的 Office 文档。")?;
    let resources = find_resource("office-reader", "reader.mjs")
        .ok_or("缺少内置 Office 读取组件，请重新安装 hino。")?;
    let node = crate::claude_sdk::bundled_node()?;
    let file = plain_path(path);
    let input = serde_json::to_vec(args).map_err(|_| "Office 读取参数无效。")?;
    if input.len() > 8192 {
        return Err("Office 读取参数过长。".into());
    }
    let mut helper = helper_command(&node, &resources);
    let allow_read = |allowed: &Path| {
        let mut argument = OsString::from("--allow-fs-read=");
        argument.push(allowed);
        argument
    };
    helper
        .arg("--max-old-space-size=384")
        .arg("--permission")
        .arg(allow_read(&resources))
        .arg(allow_read(&file))
        .arg(resources.join("reader.mjs"))
        .arg(kind)
        .arg(file);
    let output = run_helper(helper, Some(input), OFFICE_OUTPUT_LIMIT).await?;
    if !output.success {
        let message = String::from_utf8_lossy(&output.stderr);
        if !message.is_empty() && message.lines().count() == 1 && message.chars().count() <= 180 {
            return Err(message.into_owned());
        }
        return Err("Office 附件无法读取，请确认文件完整后重试。".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "Office 读取组件返回了无效结果。".into())
}

fn pdf_command(name: &str) -> Result<Command, String> {
    let bin = pdf_bin_dir().ok_or("缺少内置 PDF 分页组件，请重新安装 hino。")?;
    let mut command = helper_command(&bin.join(name), &bin);
    command.env("PATH", &bin);
    Ok(command)
}

pub(crate) async fn pdf_page_count(path: &Path) -> Result<u32, String> {
    let mut command = pdf_command("pdfinfo.exe")?;
    command.arg(plain_path(path));
    let output = run_helper(command, None, 64 * 1024).await?;
    if output.success {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(count) = text
            .lines()
            .find_map(|line| line.strip_prefix("Pages:"))
            .and_then(|pages| pages.trim().parse::<u32>().ok())
            .filter(|count| *count > 0)
        {
            return Ok(count);
        }
    }
    Err("无法读取 PDF 页数。文件可能已损坏或已加密。".into())
}

pub async fn render_pdf_page(path: &Path, page: u32) -> Result<Vec<u8>, String> {
    if page == 0 {
        return Err("PDF 页码从第 1 页开始。".into());
    }
    let mut command = pdf_command("pdftoppm.exe")?;
    let page_arg = page.to_string();
    command
        .args([
            "-f",
            &page_arg,
            "-l",
            &page_arg,
            "-singlefile",
            "-scale-to",
            "1400",
            "-png",
        ])
        .arg(plain_path(path));
    let output = run_helper(command, None, IMAGE_LIMIT).await?;
    if !output.success || !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("无法渲染指定的 PDF 页面。".into());
    }
    Ok(output.stdout)
}

async fn open_file(path: &Path) -> Result<tokio::fs::File, String> {
    tokio::fs::File::open(path)
        .await
        .map_err(|_| "无法打开附件的本地副本。".into())
}

async fn preview_text(path: &Path) -> Result<String, String> {
    let mut bytes = Vec::new();
    open_file(path)
        .await?
        .take(TEXT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "无法读取文本附件。")?;
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT as usize);
    let mut text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little_endian = bytes[0] == 0xff;
        let units = bytes[2..].chunks_exact(2).map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        });
        char::decode_utf16(units)
            .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    } else {
        let mut bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        if truncated {
            if let Err(error) = std::str::from_utf8(bytes) {
                if error.error_len().is_none() {
                    bytes = &bytes[..error.valid_up_to()];
                }
            }
        }
        String::from_utf8_lossy(bytes).into_owned()
    };
    if truncated {
        text.push_str("\n\n…（预览已截断）");
    }
    Ok(text)
}

fn document_preview(result: &Value) -> String {
    let mut lines = Vec::new();
    for block in result["blocks"].as_array().into_iter().flatten() {
        if block["kind"] == "table" {
            for row in block["rows"].as_array().into_iter().flatten() {
                let cells = row
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str);
                lines.push(cells.collect::<Vec<_>>().join("\t"));
            }
        } else if let Some(text) = block["text"].as_str().filter(|text| !text.is_empty()) {
            lines.push(text.to_owned());
        }
        for image in block["images"].as_array().into_iter().flatten() {
            let alt = image["alt"]
                .as_str()
                .filter(|text| !text.is_empty())
                .unwrap_or("内嵌图片");
            lines.push(format!("[{alt}]"));
        }
    }
    if result["nextStart"].is_number() || result["truncated"] == true {
        lines.push("…（预览已截断）".into());
    }
    lines.join("\n\n")
}

fn cell_display(cell: &Value) -> String {
    match &cell["value"] {
        Value::String(text) => text.clone(),
        Value::Null if cell["cached"] == false => {
            let formula = cell["formula"].as_str().unwrap_or_default();
            format!("={formula}（未保存计算结果）")
        }
        Value::Null => String::new(),
        value => value.to_string(),
    }
}

pub async fn preview(
    path: &Path,
    media_type: &str,
    page: Option<u32>,
    sheet: Option<&str>,
) -> Result<Value, String> {
    match media_type {
        "image/png" | "image/jpeg" | "image/webp" => {
            let bytes = bounded_output(open_file(path).await?, IMAGE_LIMIT).await?;
            Ok(json!({"kind": "image", "mime": media_type, "base64": STANDARD.encode(bytes)}))
        }
        PDF => {
            let page_count = pdf_page_count(path).await?;
            let page = page.unwrap_or(1);
            if !(1..=page_count).contains(&page) {
                return Err(format!("PDF 页码超出范围，请输入 1 至 {page_count}。"));
            }
            let bytes = render_pdf_page(path, page).await?;
            Ok(
                json!({"kind": "image", "mime": "image/png", "pageCount": page_count, "base64": STANDARD.encode(bytes)}),
            )
        }
        "text/plain" | "text/markdown" | "text/csv" => {
            Ok(json!({"kind": "text", "text": preview_text(path).await?}))
        }
        DOCX => {
            let result = read_office(path, DOCX, &json!({"limit": 90})).await?;
            Ok(json!({"kind": "text", "text": document_preview(&result)}))
        }
        XLSX => {
            let result = read_office(path, XLSX, &json!({"sheet": sheet})).await?;
            let rows = result["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| {
                    row.as_array()
                        .into_iter()
                        .flatten()
                        .map(cell_display)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            Ok(
                json!({"kind":"sheet", "sheets":result["sheets"], "sheet":result["sheet"], "rows":rows}),
            )
        }
        _ => Err("该附件类型暂不支持预览。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fmt::Write as _, fs, io::Write as _};

    #[tokio::test]
    async fn utf16_text_preview_preserves_chinese_content() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("中文.txt");
        let bytes: Vec<_> = "\u{feff}聊天附件"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        fs::write(&file, bytes).unwrap();
        assert_eq!(
            preview(&file, "text/plain", None, None).await.unwrap(),
            json!({"kind": "text", "text":"聊天附件"})
        );
    }

    #[tokio::test]
    #[ignore = "requires the prepared Office reader and bundled Node resources"]
    async fn office_helper_reads_with_the_bundled_node_and_restricted_environment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Office 中文.docx");
        let mut archive = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (name, document) in [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "word/document.xml",
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>正文验收</w:t></w:r></w:p></w:body></w:document>"#,
            ),
        ] {
            archive
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            archive.write_all(document.as_bytes()).unwrap();
        }
        archive.finish().unwrap();
        let value = preview(&path, DOCX, None, None).await.unwrap();
        assert_eq!(value, json!({"kind": "text", "text": "正文验收"}));
    }

    #[tokio::test]
    #[ignore = "requires the prepared portable Windows PDF resources"]
    async fn portable_pdf_tools_count_and_render_by_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("分页 测试.pdf");
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = vec![0];
        for (i, body) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>",
        ]
        .into_iter()
        .enumerate()
        {
            offsets.push(pdf.len());
            write!(pdf, "{} 0 obj\n{body}\nendobj\n", i + 1).unwrap();
        }
        let xref = pdf.len();
        pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
        for offset in offsets.into_iter().skip(1) {
            writeln!(pdf, "{offset:010} 00000 n ").unwrap();
        }
        write!(
            pdf,
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
        )
        .unwrap();
        fs::write(&path, pdf).unwrap();

        let value = preview(&path, "application/pdf", Some(2), None)
            .await
            .unwrap();
        assert_eq!(value["pageCount"], 2);
        let png = STANDARD.decode(value["base64"].as_str().unwrap()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(
            u32::from_be_bytes(png[16..20].try_into().unwrap())
                > u32::from_be_bytes(png[20..24].try_into().unwrap())
        );
        assert!(preview(&path, "application/pdf", Some(3), None)
            .await
            .is_err());
    }
}

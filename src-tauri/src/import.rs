//! PDF 导入流水线：校验 → 哈希 → 解析 → 查重 → 保留原件 → 渲染 JPG → 入库。

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pdfium_render::prelude::Pdfium;
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use crate::db::{self, NewInvoice};
use crate::error::AppError;
use crate::models::{
    ImportReport, ImportResult, CATEGORY_OTHER, DOC_INVOICE, STATUS_PENDING,
};
use crate::parser::{self, ParsedInvoice};
use crate::pdf::{bind_pdfium, extract_document, render_pages_to_jpeg};

#[derive(Clone)]
pub struct ImportContext {
    pub db: Arc<Mutex<Connection>>,
    pub pdfium: Arc<Mutex<Option<Pdfium>>>,
    pub pdfium_path: Option<PathBuf>,
    pub invoices_dir: PathBuf,
    pub previews_dir: PathBuf,
}

impl ImportContext {
    fn ensure_engine(&self) -> Result<(), AppError> {
        let mut guard = self
            .pdfium
            .lock()
            .map_err(|_| AppError::Internal("PDF 引擎锁异常".to_string()))?;
        if guard.is_none() {
            let path = self.pdfium_path.as_ref().ok_or_else(|| {
                AppError::User(
                    "未找到 PDFium 引擎（pdfium.dll），无法解析或渲染 PDF".to_string(),
                )
            })?;
            *guard = Some(bind_pdfium(path)?);
        }
        Ok(())
    }

    fn with_engine<T>(&self, f: impl FnOnce(&Pdfium) -> Result<T, AppError>) -> Result<T, AppError> {
        self.ensure_engine()?;
        let guard = self
            .pdfium
            .lock()
            .map_err(|_| AppError::Internal("PDF 引擎锁异常".to_string()))?;
        let engine = guard
            .as_ref()
            .ok_or_else(|| AppError::Internal("PDF 引擎未初始化".to_string()))?;
        f(engine)
    }
}

enum OneOutcome {
    Imported(i64),
    Duplicate(i64, String),
}

pub fn import_files(context: &ImportContext, paths: Vec<String>) -> ImportReport {
    let mut report = ImportReport::default();

    for raw_path in paths {
        let path = PathBuf::from(&raw_path);
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| raw_path.clone());

        match import_one(context, &path) {
            Ok(OneOutcome::Imported(id)) => {
                report.imported += 1;
                report.results.push(ImportResult {
                    file_name,
                    path: raw_path,
                    outcome: "imported".to_string(),
                    invoice_id: Some(id),
                    message: "已导入".to_string(),
                });
            }
            Ok(OneOutcome::Duplicate(id, message)) => {
                report.duplicates += 1;
                report.results.push(ImportResult {
                    file_name,
                    path: raw_path,
                    outcome: "duplicate".to_string(),
                    invoice_id: Some(id),
                    message,
                });
            }
            Err(error) => {
                report.failed += 1;
                report.results.push(ImportResult {
                    file_name,
                    path: raw_path,
                    outcome: "error".to_string(),
                    invoice_id: None,
                    message: error.to_string(),
                });
            }
        }
    }

    report
}

fn import_one(context: &ImportContext, path: &Path) -> Result<OneOutcome, AppError> {
    validate_pdf(path)?;
    let file_size = std::fs::metadata(path)?.len() as i64;
    let file_hash = hash_file(path)?;

    context.ensure_engine()?;

    let extracted = context.with_engine(|engine| extract_document(engine, path));

    let (parsed, raw_text, mut page_count) = match extracted {
        Ok(extracted) => {
            let parsed = parser::parse(&extracted.text);
            let raw_text = extracted.text.text.clone();
            (parsed, raw_text, extracted.page_count)
        }
        Err(error) => {
            let parsed = ParsedInvoice {
                category: CATEGORY_OTHER.to_string(),
                document_type: DOC_INVOICE.to_string(),
                status: STATUS_PENDING.to_string(),
                confidence: 0.0,
                notes: vec![format!("PDF 文本解析失败：{error}；请手动补录字段")],
                ..Default::default()
            };
            (parsed, String::new(), 0)
        }
    };

    let dedup_key = db::dedup_key_for(
        parsed.invoice_code.as_deref(),
        parsed.invoice_number.as_deref(),
        &file_hash,
    );

    {
        let conn = context
            .db
            .lock()
            .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
        if let Some((existing_id, message)) =
            db::find_duplicate(&conn, &dedup_key, &file_hash, None)?
        {
            return Ok(OneOutcome::Duplicate(existing_id, message));
        }
    }

    let safe_name = sanitize_file_name(
        &path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "invoice.pdf".to_string()),
    );
    let stored_path = context
        .invoices_dir
        .join(format!("{}_{}", &file_hash[..16.min(file_hash.len())], safe_name));
    std::fs::create_dir_all(&context.invoices_dir)?;
    if stored_path.exists() {
        std::fs::remove_file(&stored_path)?;
    }
    std::fs::copy(path, &stored_path)?;

    let preview_dir = context
        .previews_dir
        .join(&file_hash[..16.min(file_hash.len())]);
    let render_result = context.with_engine(|engine| {
        render_pages_to_jpeg(engine, &stored_path, &preview_dir)
    });

    let (previews, render_note) = match render_result {
        Ok(outcome) => {
            page_count = page_count.max(outcome.page_count);
            let mut note = None;
            if !outcome.errors.is_empty() {
                note = Some(format!(
                    "有 {} 页未能生成预览：{}",
                    outcome.errors.len(),
                    outcome.errors.join("；")
                ));
            }
            (
                outcome
                    .previews
                    .iter()
                    .map(|path| path.to_string_lossy().to_string())
                    .collect::<Vec<_>>(),
                note,
            )
        }
        Err(error) => {
            if preview_dir.exists() {
                let _ = std::fs::remove_dir_all(&preview_dir);
            }
            (Vec::new(), Some(format!("JPG 预览生成失败：{error}")))
        }
    };

    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let file_path_string = stored_path.to_string_lossy().to_string();
    let source_path_string = path.to_string_lossy().to_string();

    let insert = {
        let conn = context
            .db
            .lock()
            .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
        let new = NewInvoice {
            file_name: &file_name,
            file_path: &file_path_string,
            file_hash: &file_hash,
            file_size,
            source_path: &source_path_string,
            dedup_key: &dedup_key,
            parsed: &parsed,
            raw_text: &raw_text,
        };
        match db::insert_invoice(&conn, &new) {
            Ok(id) => {
                match db::finalize_import(
                    &conn,
                    id,
                    &file_path_string,
                    page_count,
                    &previews,
                    render_note.as_deref(),
                ) {
                    Ok(()) => Ok(id),
                    Err(error) => {
                        let _ = db::delete_invoice(&conn, id);
                        Err(error)
                    }
                }
            }
            Err(error) => Err(error),
        }
    };

    let id = match insert {
        Ok(id) => id,
        Err(error) => {
            let _ = std::fs::remove_file(&stored_path);
            if preview_dir.exists() {
                let _ = std::fs::remove_dir_all(&preview_dir);
            }
            // 唯一约束冲突通常意味着并发导入同一张发票。
            if matches!(&error, AppError::Database(rusqlite::Error::SqliteFailure(_, _))) {
                let conn = context
                    .db
                    .lock()
                    .map_err(|_| AppError::Internal("数据库锁异常".to_string()))?;
                if let Some((existing_id, message)) =
                    db::find_duplicate(&conn, &dedup_key, &file_hash, None)?
                {
                    return Ok(OneOutcome::Duplicate(existing_id, message));
                }
            }
            return Err(error);
        }
    };

    Ok(OneOutcome::Imported(id))
}

fn validate_pdf(path: &Path) -> Result<(), AppError> {
    if !path.is_file() {
        return Err(AppError::User(format!("文件不存在：{}", path.display())));
    }
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if extension != "pdf" {
        return Err(AppError::User("只支持 PDF 文件".to_string()));
    }
    let metadata = std::fs::metadata(path)?;
    if metadata.len() == 0 {
        return Err(AppError::User("PDF 文件为空".to_string()));
    }
    if metadata.len() > 200 * 1024 * 1024 {
        return Err(AppError::User("PDF 文件超过 200MB".to_string()));
    }

    let mut file = File::open(path)?;
    let mut magic = [0u8; 5];
    if file.read_exact(&mut magic).is_err() || &magic[..] != b"%PDF-" {
        return Err(AppError::User("文件内容不是有效的 PDF".to_string()));
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<String, AppError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_keeps_original_renders_jpg_and_dedups() {
        let temp = tempfile::tempdir().expect("temp dir");
        let db_path = temp.path().join("test.db");
        let conn = db::open(&db_path).expect("db");
        let context = ImportContext {
            db: Arc::new(Mutex::new(conn)),
            pdfium: Arc::new(Mutex::new(None)),
            pdfium_path: Some(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("pdfium")
                    .join("bin")
                    .join("pdfium.dll"),
            ),
            invoices_dir: temp.path().join("invoices"),
            previews_dir: temp.path().join("previews"),
        };
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("sample.pdf");
        let path = fixture.to_string_lossy().to_string();

        let report = import_files(&context, vec![path.clone(), path]);
        assert_eq!(report.imported, 1, "{:?}", report.results);
        assert_eq!(report.duplicates, 1, "{:?}", report.results);
        assert_eq!(report.failed, 0, "{:?}", report.results);

        let conn = context.db.lock().unwrap();
        let invoices = db::list_invoices(
            &conn,
            &crate::models::InvoiceFilter::default(),
        )
        .expect("list");
        assert_eq!(invoices.len(), 1);
        let invoice = &invoices[0];
        assert!(Path::new(&invoice.file_path).is_file());
        assert_eq!(invoice.page_count, 1);
        assert_eq!(invoice.previews.len(), 1);
        let preview = std::fs::read(&invoice.previews[0]).expect("preview");
        assert_eq!(&preview[..2], &[0xFF, 0xD8], "JPG 文件头");
        assert_eq!(invoice.status, STATUS_PENDING);
    }
}

fn sanitize_file_name(name: &str) -> String {
    let mut cleaned = String::new();
    for ch in name.chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() > 80 {
        let mut truncated: String = chars[..72].iter().collect();
        truncated.push_str(".pdf");
        truncated
    } else if cleaned.is_empty() {
        "invoice.pdf".to_string()
    } else {
        cleaned
    }
}


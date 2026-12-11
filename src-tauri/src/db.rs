//! SQLite 存储层。

use std::path::Path;

use chrono::Local;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};

use crate::error::AppError;
use crate::models::{Invoice, InvoiceFilter, InvoicePatch, Stats};
use crate::parser::ParsedInvoice;

const SELECT_COLUMNS: &str = "id, file_name, file_path, file_hash, file_size, source_path, \
     page_count, invoice_code, invoice_number, invoice_date, seller, amount, tax, total, \
     item_name, document_type, category, status, confidence, parse_note, previews, \
     created_at, updated_at, trips, nights, stay_unit";

pub struct NewInvoice<'a> {
    pub file_name: &'a str,
    pub file_path: &'a str,
    pub file_hash: &'a str,
    pub file_size: i64,
    pub source_path: &'a str,
    pub dedup_key: &'a str,
    pub parsed: &'a ParsedInvoice,
    pub raw_text: &'a str,
}

pub fn open(path: &Path) -> Result<Connection, AppError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    init_schema(&conn)?;
    Ok(conn)
}

fn init_schema(conn: &Connection) -> Result<(), AppError> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS invoices (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            file_name       TEXT NOT NULL,
            file_path       TEXT NOT NULL DEFAULT '',
            file_hash       TEXT NOT NULL,
            file_size       INTEGER NOT NULL DEFAULT 0,
            source_path     TEXT,
            page_count      INTEGER NOT NULL DEFAULT 0,
            invoice_code    TEXT,
            invoice_number  TEXT,
            invoice_date    TEXT,
            seller          TEXT,
            amount          REAL,
            tax             REAL,
            total           REAL,
            item_name       TEXT,
            nights          REAL,
            stay_unit       TEXT,
            document_type   TEXT NOT NULL DEFAULT 'invoice',
            category        TEXT NOT NULL,
            status          TEXT NOT NULL,
            confidence      REAL NOT NULL DEFAULT 0,
            parse_note      TEXT,
            raw_text        TEXT,
            previews        TEXT NOT NULL DEFAULT '[]',
            trips           TEXT NOT NULL DEFAULT '[]',
            dedup_key       TEXT NOT NULL,
            created_at      TEXT NOT NULL,
            updated_at      TEXT NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_invoices_dedup ON invoices(dedup_key);
        CREATE INDEX IF NOT EXISTS idx_invoices_hash ON invoices(file_hash);
        CREATE INDEX IF NOT EXISTS idx_invoices_category ON invoices(category);
        CREATE INDEX IF NOT EXISTS idx_invoices_status ON invoices(status);
        "#,
    )?;

    let has_document_type: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('invoices') WHERE name = 'document_type'",
        [],
        |row| row.get(0),
    )?;
    if !has_document_type {
        conn.execute(
            "ALTER TABLE invoices ADD COLUMN document_type TEXT NOT NULL DEFAULT 'invoice'",
            [],
        )?;
    }

    let has_trips: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('invoices') WHERE name = 'trips'",
        [],
        |row| row.get(0),
    )?;
    if !has_trips {
        conn.execute(
            "ALTER TABLE invoices ADD COLUMN trips TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }

    for column in ["nights REAL", "stay_unit TEXT"] {
        let name = column.split(' ').next().unwrap_or_default();
        let exists: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info('invoices') WHERE name = ?1",
            [name],
            |row| row.get(0),
        )?;
        if !exists {
            conn.execute(&format!("ALTER TABLE invoices ADD COLUMN {column}"), [])?;
        }
    }
    conn.pragma_update(None, "user_version", 4)?;
    Ok(())
}

fn row_to_invoice(row: &Row<'_>) -> rusqlite::Result<Invoice> {
    let previews_json: String = row.get(20)?;
    let previews: Vec<String> = serde_json::from_str(&previews_json).unwrap_or_default();
    let parse_note: Option<String> = row.get(19)?;
    let trips_json: String = row.get(23)?;
    let trips = serde_json::from_str(&trips_json).unwrap_or_default();
    let nights: Option<f64> = row.get(24)?;
    let stay_unit: Option<String> = row.get(25)?;
    Ok(Invoice {
        id: row.get(0)?,
        file_name: row.get(1)?,
        file_path: row.get(2)?,
        file_hash: row.get(3)?,
        file_size: row.get(4)?,
        source_path: row.get(5)?,
        page_count: row.get(6)?,
        invoice_code: row.get(7)?,
        invoice_number: row.get(8)?,
        invoice_date: row.get(9)?,
        seller: row.get(10)?,
        amount: row.get(11)?,
        tax: row.get(12)?,
        total: row.get(13)?,
        item_name: row.get(14)?,
        document_type: row.get(15)?,
        category: row.get(16)?,
        status: row.get(17)?,
        confidence: row.get(18)?,
        parse_note,
        previews,
        trips,
        nights,
        stay_unit,
        created_at: row.get(21)?,
        updated_at: row.get(22)?,
    })
}

pub fn insert_invoice(conn: &Connection, new: &NewInvoice<'_>) -> Result<i64, AppError> {
    let now = now_string();
    conn.execute(
        "INSERT INTO invoices (
            file_name, file_path, file_hash, file_size, source_path, page_count,
            invoice_code, invoice_number, invoice_date, seller, amount, tax, total,
            item_name, nights, stay_unit, document_type, category, status, confidence, parse_note,
            raw_text, previews, trips, dedup_key, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                  ?16, ?17, ?18, ?19, ?20, ?21, '[]', ?22, ?23, ?24, ?24)",
        params![
            new.file_name,
            new.file_path,
            new.file_hash,
            new.file_size,
            new.source_path,
            new.parsed.invoice_code,
            new.parsed.invoice_number,
            new.parsed.invoice_date,
            new.parsed.seller,
            new.parsed.amount,
            new.parsed.tax,
            new.parsed.total,
            new.parsed.item_name,
            new.parsed.nights,
            new.parsed.stay_unit,
            new.parsed.document_type,
            new.parsed.category,
            new.parsed.status,
            new.parsed.confidence,
            if new.parsed.notes.is_empty() {
                None
            } else {
                Some(new.parsed.notes.join("；"))
            },
            new.raw_text,
            serde_json::to_string(&new.parsed.trips)?,
            new.dedup_key,
            now,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update_stay(
    conn: &Connection,
    id: i64,
    nights: Option<f64>,
    stay_unit: Option<&str>,
    item_name: Option<&str>,
) -> Result<(), AppError> {
    conn.execute(
        "UPDATE invoices SET nights = ?2, stay_unit = ?3,
                item_name = COALESCE(?4, item_name), updated_at = ?5
         WHERE id = ?1",
        params![id, nights, stay_unit, item_name, now_string()],
    )?;
    Ok(())
}

pub fn update_trips(conn: &Connection, id: i64, trips: &[crate::models::Trip]) -> Result<(), AppError> {
    conn.execute(
        "UPDATE invoices SET trips = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, serde_json::to_string(trips)?, now_string()],
    )?;
    Ok(())
}

pub fn finalize_import(
    conn: &Connection,
    id: i64,
    file_path: &str,
    page_count: usize,
    previews: &[String],
    extra_note: Option<&str>,
) -> Result<(), AppError> {
    let previews_json = serde_json::to_string(previews)?;
    if let Some(note) = extra_note {
        let existing: Option<String> = conn
            .query_row("SELECT parse_note FROM invoices WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?
            .flatten();
        let combined = match existing {
            Some(existing) if !existing.is_empty() => format!("{existing}；{note}"),
            _ => note.to_string(),
        };
        conn.execute(
            "UPDATE invoices SET file_path = ?2, page_count = ?3, previews = ?4,
                    parse_note = ?5, updated_at = ?6 WHERE id = ?1",
            params![
                id,
                file_path,
                page_count as i64,
                previews_json,
                combined,
                now_string()
            ],
        )?;
    } else {
        conn.execute(
            "UPDATE invoices SET file_path = ?2, page_count = ?3, previews = ?4,
                    updated_at = ?5 WHERE id = ?1",
            params![id, file_path, page_count as i64, previews_json, now_string()],
        )?;
    }
    Ok(())
}

pub fn get_invoice(conn: &Connection, id: i64) -> Result<Option<Invoice>, AppError> {
    let sql = format!("SELECT {SELECT_COLUMNS} FROM invoices WHERE id = ?1");
    Ok(conn
        .query_row(&sql, params![id], row_to_invoice)
        .optional()?)
}

pub fn list_invoices(conn: &Connection, filter: &InvoiceFilter) -> Result<Vec<Invoice>, AppError> {
    let mut sql = format!("SELECT {SELECT_COLUMNS} FROM invoices WHERE 1=1");
    let mut values: Vec<Value> = Vec::new();

    if let Some(category) = filter.category.as_deref().filter(|value| !value.is_empty()) {
        sql.push_str(" AND category = ?");
        values.push(Value::Text(category.to_string()));
    }
    if let Some(status) = filter.status.as_deref().filter(|value| !value.is_empty()) {
        sql.push_str(" AND status = ?");
        values.push(Value::Text(status.to_string()));
    }
    if let Some(document_type) = filter
        .document_type
        .as_deref()
        .filter(|value| !value.is_empty())
    {
        sql.push_str(" AND document_type = ?");
        values.push(Value::Text(document_type.to_string()));
    }
    if let Some(search) = filter.search.as_deref().map(str::trim).filter(|value| !value.is_empty()) {
        sql.push_str(
            " AND (seller LIKE ? OR file_name LIKE ? OR invoice_number LIKE ? \
             OR item_name LIKE ? OR invoice_date LIKE ?)",
        );
        let pattern = format!("%{search}%");
        for _ in 0..5 {
            values.push(Value::Text(pattern.clone()));
        }
    }
    sql.push_str(" ORDER BY COALESCE(invoice_date, '') DESC, id DESC");

    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values.iter()), row_to_invoice)?;
    let mut invoices = Vec::new();
    for row in rows {
        invoices.push(row?);
    }
    Ok(invoices)
}

pub fn stats(conn: &Connection) -> Result<Stats, AppError> {
    let mut stats = Stats::default();
    stats.total = conn.query_row("SELECT COUNT(*) FROM invoices", [], |row| row.get(0))?;
    stats.pending = conn.query_row(
        "SELECT COUNT(*) FROM invoices WHERE status = 'pending'",
        [],
        |row| row.get(0),
    )?;
    stats.confirmed = conn.query_row(
        "SELECT COUNT(*) FROM invoices WHERE status = 'confirmed'",
        [],
        |row| row.get(0),
    )?;
    stats.itineraries = conn.query_row(
        "SELECT COUNT(*) FROM invoices WHERE document_type = 'itinerary'",
        [],
        |row| row.get(0),
    )?;
    // 行程单只是出行记录，不重复计入报销总额。
    stats.total_amount = conn.query_row(
        "SELECT COALESCE(SUM(total), 0) FROM invoices WHERE document_type != 'itinerary'",
        [],
        |row| row.get(0),
    )?;
    stats.itinerary_amount = conn.query_row(
        "SELECT COALESCE(SUM(total), 0) FROM invoices WHERE document_type = 'itinerary'",
        [],
        |row| row.get(0),
    )?;

    let mut statement = conn.prepare("SELECT category, COUNT(*) FROM invoices GROUP BY category")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (category, count) = row?;
        stats.by_category.insert(category, count);
    }
    Ok(stats)
}

pub fn find_duplicate(
    conn: &Connection,
    dedup_key: &str,
    file_hash: &str,
    exclude_id: Option<i64>,
) -> Result<Option<(i64, String)>, AppError> {
    let excluded = exclude_id.unwrap_or(-1);
    let by_hash: Option<(i64, String)> = conn
        .query_row(
            "SELECT id, file_name FROM invoices WHERE file_hash = ?1 AND id != ?2 LIMIT 1",
            params![file_hash, excluded],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((id, file_name)) = by_hash {
        return Ok(Some((
            id,
            format!("相同文件已导入过（{file_name}）"),
        )));
    }

    let by_key: Option<(i64, Option<String>)> = conn
        .query_row(
            "SELECT id, invoice_number FROM invoices WHERE dedup_key = ?1 AND id != ?2 LIMIT 1",
            params![dedup_key, excluded],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((id, number)) = by_key {
        return Ok(Some((
            id,
            format!("相同发票已存在（发票号码 {}）", number.unwrap_or_default()),
        )));
    }
    Ok(None)
}

pub fn update_invoice(conn: &Connection, id: i64, patch: &InvoicePatch) -> Result<Invoice, AppError> {
    let existing = get_invoice(conn, id)?
        .ok_or_else(|| AppError::User("发票不存在或已删除".to_string()))?;

    let invoice_code = match patch.invoice_code.clone() {
        Some(value) => clean_text(Some(value)),
        None => existing.invoice_code.clone(),
    };
    let invoice_number = match patch.invoice_number.clone() {
        Some(value) => clean_text(Some(value)),
        None => existing.invoice_number.clone(),
    };
    let invoice_date = match patch.invoice_date.clone() {
        Some(value) => {
            let value = value.trim().to_string();
            if value.is_empty() {
                None
            } else {
                Some(validate_date(&value)?)
            }
        }
        None => existing.invoice_date.clone(),
    };
    let seller = if patch.seller.is_some() {
        clean_text(patch.seller.clone())
    } else {
        existing.seller.clone()
    };
    let item_name = if patch.item_name.is_some() {
        clean_text(patch.item_name.clone())
    } else {
        existing.item_name.clone()
    };
    let amount = normalize_amount(patch.amount, existing.amount)?;
    let tax = normalize_amount(patch.tax, existing.tax)?;
    let total = normalize_amount(patch.total, existing.total)?;

    let category = match patch.category.clone() {
        Some(category) => {
            let category = category.trim().to_string();
            if !crate::models::is_valid_category(&category) {
                return Err(AppError::User(format!("未知分类：{category}")));
            }
            category
        }
        None => existing.category.clone(),
    };

    let dedup_key = dedup_key_for(
        invoice_code.as_deref(),
        invoice_number.as_deref(),
        &existing.file_hash,
    );
    if let Some((_, message)) = find_duplicate(conn, &dedup_key, &existing.file_hash, Some(id))? {
        return Err(AppError::User(format!("无法保存：{message}")));
    }

    let parse_note = note_after_manual_edit(existing.parse_note.as_deref());

    conn.execute(
        "UPDATE invoices SET invoice_code = ?2, invoice_number = ?3, invoice_date = ?4,
                seller = ?5, amount = ?6, tax = ?7, total = ?8, item_name = ?9,
                category = ?10, dedup_key = ?11, updated_at = ?12, parse_note = ?13
                WHERE id = ?1",
        params![
            id,
            invoice_code,
            invoice_number,
            invoice_date,
            seller,
            amount,
            tax,
            total,
            item_name,
            category,
            dedup_key,
            now_string(),
            parse_note,
        ],
    )?;

    get_invoice(conn, id)?
        .ok_or_else(|| AppError::Internal("保存后无法读取发票".to_string()))
}

pub fn set_status(conn: &Connection, id: i64, status: &str) -> Result<Invoice, AppError> {
    if status != crate::models::STATUS_CONFIRMED && status != crate::models::STATUS_PENDING {
        return Err(AppError::User("未知状态".to_string()));
    }
    let updated = conn.execute(
        "UPDATE invoices SET status = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, status, now_string()],
    )?;
    if updated == 0 {
        return Err(AppError::User("发票不存在或已删除".to_string()));
    }
    get_invoice(conn, id)?
        .ok_or_else(|| AppError::Internal("更新后无法读取发票".to_string()))
}

pub fn delete_invoice(conn: &Connection, id: i64) -> Result<Option<Invoice>, AppError> {
    let existing = get_invoice(conn, id)?;
    conn.execute("DELETE FROM invoices WHERE id = ?1", params![id])?;
    Ok(existing)
}

pub fn dedup_key_for(code: Option<&str>, number: Option<&str>, file_hash: &str) -> String {
    match number.map(str::trim).filter(|value| !value.is_empty()) {
        Some(number) if number.len() == 20 => number.to_string(),
        Some(number) => match code.map(str::trim).filter(|value| !value.is_empty()) {
            Some(code) => format!("{code}-{number}"),
            None => format!("hash:{file_hash}"),
        },
        None => format!("hash:{file_hash}"),
    }
}

fn note_after_manual_edit(note: Option<&str>) -> Option<String> {
    let mut kept: Vec<&str> = note
        .unwrap_or_default()
        .split('；')
        .map(str::trim)
        .filter(|part| {
            part.starts_with("JPG 预览")
                || part.starts_with("部分页面")
                || part.starts_with("有 ")
                || *part == "已人工校对"
        })
        .collect();
    if !kept.contains(&"已人工校对") {
        kept.push("已人工校对");
    }
    Some(kept.join("；"))
}

fn clean_text(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn normalize_amount(value: Option<f64>, existing: Option<f64>) -> Result<Option<f64>, AppError> {
    let Some(value) = value else {
        return Ok(existing);
    };
    if !value.is_finite() || value.abs() > 1_000_000_000.0 {
        return Err(AppError::User("金额格式不正确".to_string()));
    }
    Ok(Some((value * 100.0).round() / 100.0))
}

fn validate_date(value: &str) -> Result<String, AppError> {
    let normalized = value.replace('/', "-").replace('.', "-");
    let mut parts = normalized.split('-');
    let year: i32 = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| AppError::User("开票日期格式应为 YYYY-MM-DD".to_string()))?;
    let month: u32 = parts
        .next()
        .and_then(|part| part.parse().ok())
        .filter(|month| (1..=12).contains(month))
        .ok_or_else(|| AppError::User("开票日期格式应为 YYYY-MM-DD".to_string()))?;
    let day: u32 = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(|| AppError::User("开票日期格式应为 YYYY-MM-DD".to_string()))?;
    if parts.next().is_some() || !(2000..=2099).contains(&year) {
        return Err(AppError::User("开票日期格式应为 YYYY-MM-DD".to_string()));
    }
    chrono::NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| AppError::User("开票日期不是有效日期".to_string()))?;
    Ok(format!("{year:04}-{month:02}-{day:02}"))
}

fn now_string() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory_db() -> Connection {
        let conn = Connection::open_in_memory().expect("memory db");
        init_schema(&conn).expect("schema");
        conn
    }

    fn sample_parsed() -> ParsedInvoice {
        ParsedInvoice {
            invoice_number: Some("25347000000143912194".to_string()),
            invoice_date: Some("2025-08-14".to_string()),
            seller: Some("测试公司".to_string()),
            total: Some(54.50),
            category: "打车".to_string(),
            document_type: crate::models::DOC_INVOICE.to_string(),
            nights: None,
            stay_unit: None,
            trips: Vec::new(),
            status: "confirmed".to_string(),
            confidence: 0.95,
            ..Default::default()
        }
    }

    #[test]
    fn insert_and_dedup() {
        let conn = memory_db();
        let parsed = sample_parsed();
        let new = NewInvoice {
            file_name: "a.pdf",
            file_path: "a.pdf",
            file_hash: "hash-a",
            file_size: 100,
            source_path: "C:/a.pdf",
            dedup_key: "25347000000143912194",
            parsed: &parsed,
            raw_text: "raw",
        };
        let id = insert_invoice(&conn, &new).expect("insert");
        let found = find_duplicate(&conn, "25347000000143912194", "other-hash", None)
            .expect("dedup query");
        assert!(found.is_some());
        assert_eq!(found.unwrap().0, id);
        assert_eq!(get_invoice(&conn, id).unwrap().unwrap().total, Some(54.50));
    }

    #[test]
    fn dedup_key_rules() {
        assert_eq!(dedup_key_for(None, Some("12345678901234567890"), "h"), "12345678901234567890");
        assert_eq!(dedup_key_for(Some("011002100311"), Some("12345678"), "h"), "011002100311-12345678");
        assert_eq!(dedup_key_for(None, Some("12345678"), "h"), "hash:h");
        assert_eq!(dedup_key_for(None, None, "h"), "hash:h");
    }

    #[test]
    fn update_fields_and_status() {
        let conn = memory_db();
        let parsed = sample_parsed();
        let new = NewInvoice {
            file_name: "a.pdf",
            file_path: "a.pdf",
            file_hash: "hash-a",
            file_size: 100,
            source_path: "C:/a.pdf",
            dedup_key: "25347000000143912194",
            parsed: &parsed,
            raw_text: "raw",
        };
        let id = insert_invoice(&conn, &new).unwrap();
        let patch = InvoicePatch {
            seller: Some("新公司".to_string()),
            total: Some(100.0),
            category: Some("酒店".to_string()),
            ..Default::default()
        };
        let updated = update_invoice(&conn, id, &patch).unwrap();
        assert_eq!(updated.seller.as_deref(), Some("新公司"));
        assert_eq!(updated.total, Some(100.0));
        assert_eq!(updated.category, "酒店");
        assert_eq!(updated.parse_note.as_deref(), Some("已人工校对"));

        let trips = vec![crate::models::Trip {
            seq: Some(1),
            date: Some("2025-08-14".to_string()),
            amount: Some(54.5),
            ..Default::default()
        }];
        update_trips(&conn, id, &trips).unwrap();
        assert_eq!(get_invoice(&conn, id).unwrap().unwrap().trips.len(), 1);

        let confirmed = set_status(&conn, id, "confirmed").unwrap();
        assert_eq!(confirmed.status, "confirmed");
    }

    #[test]
    fn rejects_invalid_date() {
        let conn = memory_db();
        let parsed = sample_parsed();
        let new = NewInvoice {
            file_name: "a.pdf",
            file_path: "a.pdf",
            file_hash: "hash-a",
            file_size: 100,
            source_path: "C:/a.pdf",
            dedup_key: "25347000000143912194",
            parsed: &parsed,
            raw_text: "raw",
        };
        let id = insert_invoice(&conn, &new).unwrap();
        let patch = InvoicePatch {
            invoice_date: Some("2025-02-30".to_string()),
            ..Default::default()
        };
        assert!(update_invoice(&conn, id, &patch).is_err());
    }

    #[test]
    fn rejects_duplicate_when_editing() {
        let conn = memory_db();
        let parsed = sample_parsed();
        for (index, hash) in ["hash-a", "hash-b"].iter().enumerate() {
            let mut item = parsed.clone();
            item.invoice_number = Some(format!("2534700000014391219{index}"));
            let number = item.invoice_number.clone().unwrap();
            let dedup = dedup_key_for(None, Some(&number), hash);
            let new = NewInvoice {
                file_name: "a.pdf",
                file_path: "a.pdf",
                file_hash: hash,
                file_size: 100,
                source_path: "C:/a.pdf",
                dedup_key: &dedup,
                parsed: &item,
                raw_text: "raw",
            };
            insert_invoice(&conn, &new).unwrap();
        }
        let patch = InvoicePatch {
            invoice_number: Some("25347000000143912190".to_string()),
            ..Default::default()
        };
        assert!(update_invoice(&conn, 2, &patch).is_err());
    }
}

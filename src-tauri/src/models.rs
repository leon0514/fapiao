//! 数据模型与序列化结构。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const CATEGORY_HOTEL: &str = "酒店";
pub const CATEGORY_TAXI: &str = "打车";
pub const CATEGORY_TRAIN: &str = "高铁火车";
pub const CATEGORY_FLIGHT: &str = "飞机";
pub const CATEGORY_OTHER: &str = "其他";

pub const ALL_CATEGORIES: [&str; 5] = [
    CATEGORY_HOTEL,
    CATEGORY_TAXI,
    CATEGORY_TRAIN,
    CATEGORY_FLIGHT,
    CATEGORY_OTHER,
];

pub const STATUS_CONFIRMED: &str = "confirmed";
pub const STATUS_PENDING: &str = "pending";

pub const DOC_INVOICE: &str = "invoice";
pub const DOC_ITINERARY: &str = "itinerary";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trip {
    pub seq: Option<i64>,
    pub date: Option<String>,
    pub time: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub vehicle: Option<String>,
    pub seat: Option<String>,
    pub distance: Option<f64>,
    pub amount: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoice {
    pub id: i64,
    pub file_name: String,
    pub file_path: String,
    #[serde(skip)]
    pub file_hash: String,
    pub file_size: i64,
    pub source_path: Option<String>,
    pub page_count: i64,
    pub invoice_code: Option<String>,
    pub invoice_number: Option<String>,
    pub invoice_date: Option<String>,
    pub seller: Option<String>,
    pub amount: Option<f64>,
    pub tax: Option<f64>,
    pub total: Option<f64>,
    pub item_name: Option<String>,
    pub nights: Option<f64>,
    pub stay_unit: Option<String>,
    pub document_type: String,
    pub category: String,
    pub status: String,
    pub confidence: f64,
    pub parse_note: Option<String>,
    pub previews: Vec<String>,
    pub trips: Vec<Trip>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub total: i64,
    pub pending: i64,
    pub confirmed: i64,
    pub itineraries: i64,
    pub total_amount: f64,
    pub itinerary_amount: f64,
    pub by_category: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct InvoicePatch {
    pub invoice_code: Option<String>,
    pub invoice_number: Option<String>,
    pub invoice_date: Option<String>,
    pub seller: Option<String>,
    pub amount: Option<f64>,
    pub tax: Option<f64>,
    pub total: Option<f64>,
    pub item_name: Option<String>,
    pub category: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub file_name: String,
    pub path: String,
    /// imported | duplicate | error
    pub outcome: String,
    pub invoice_id: Option<i64>,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub results: Vec<ImportResult>,
    pub imported: usize,
    pub duplicates: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Default)]
pub struct InvoiceFilter {
    pub category: Option<String>,
    pub status: Option<String>,
    pub document_type: Option<String>,
    pub search: Option<String>,
}

pub fn is_valid_category(value: &str) -> bool {
    ALL_CATEGORIES.contains(&value)
}

//! 发票字段解析：优先按标签匹配，再用坐标做邻近关联，适配常见的电子发票版式。

use std::sync::LazyLock;

use regex::Regex;

use crate::classify::classify;
use crate::models::{
    CATEGORY_FLIGHT, CATEGORY_HOTEL, CATEGORY_OTHER, CATEGORY_TAXI, CATEGORY_TRAIN, DOC_INVOICE,
    DOC_ITINERARY, STATUS_CONFIRMED, STATUS_PENDING,
};
use crate::models::Trip;
use crate::text::{DocumentText, TextLine};

#[derive(Debug, Clone, Default)]
pub struct ParsedInvoice {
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
    pub trips: Vec<Trip>,
    pub document_type: String,
    pub category: String,
    pub confidence: f64,
    pub status: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
struct MoneyValue {
    value: f64,
    x: f32,
    y: f32,
    line: usize,
}

#[derive(Debug, Clone)]
struct Anchor {
    x: f32,
    y: f32,
    width: f32,
    priority: u8,
}

#[derive(Debug, Clone)]
struct NameCandidate {
    name: String,
    x: f32,
    y: f32,
    explicit_seller: bool,
    from_company_word: bool,
}

static NUMBER_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"发\s*票\s*号\s*码\s*[:：]?\s*([0-9]{8,25})").expect("invoice number regex")
});
static CODE_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"发\s*票\s*代\s*码\s*[:：]?\s*([0-9]{10,12})").expect("invoice code regex")
});
static DATE_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"开\s*票\s*日\s*期\s*[:：]?\s*(20\d{2})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日",
    )
    .expect("invoice date regex")
});
static DATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(20\d{2})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日").expect("date regex"));
static DATE_ALT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(20\d{2})\s*[-/.]\s*(\d{1,2})\s*[-/.]\s*(\d{1,2})").expect("alt date regex")
});
static TRAVEL_DATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:行\s*程\s*时\s*间|出\s*行\s*时\s*间|乘\s*机\s*日\s*期|出\s*发\s*日\s*期|行\s*程\s*日\s*期|出\s*行\s*日\s*期|乘\s*车\s*日\s*期)\s*[:：]?\s*(20\d{2})\s*[-/.年]\s*(\d{1,2})\s*[-/.月]\s*(\d{1,2})",
    )
    .expect("travel date regex")
});
static MONEY_STRICT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^-?\d{1,9}\.\d{2}$").expect("money regex"));
static MONEY_SCAN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[-−－]?[¥￥]?\d{1,9}(?:,\d{3})*\.\d{2}").expect("money scan regex")
});
static DIGITS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{8,25}$").expect("digits regex"));
static ITEM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\*([^*\s\d¥￥%]{1,24})\*([^*\s\d¥￥%]{1,40})").expect("item regex")
});
static UPPER_AMOUNT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[零壹贰叁肆伍陆柒捌玖拾佰仟万亿元圆角分整]{2,}").expect("upper amount regex")
});

const NAME_CUT_MARKERS: &[&str] = &[
    "名称",
    "统一社会信用代码",
    "纳税人识别号",
    "税号",
    "地址",
    "电话",
    "开户行",
    "账号",
    "购买方",
    "销售方",
    "项目名称",
    "规格型号",
    "单位",
    "数量",
    "单价",
    "金额",
    "税率",
    "征收率",
    "税额",
    "价税合计",
    "备注",
    "开票人",
    "收款人",
    "复核",
    "出行人",
];

const COMPANY_MARKERS: &[&str] = &[
    "公司", "酒店", "宾馆", "旅馆", "饭店", "中心", "商店", "超市", "商场", "集团", "厂",
    "事务所", "合作社", "出行", "航空", "铁路", "加油", "餐饮", "服务部", "经营部", "门市部",
    "药店", "医院", "学校", "银行",
];

pub fn parse(text: &DocumentText) -> ParsedInvoice {
    let mut notes = Vec::new();

    if text.is_empty() {
        notes.push("PDF 没有可提取的文本层（可能是扫描件），请手动补录".to_string());
    }
    if text.unicode_error_count > 0 && text.char_count < 80 {
        notes.push(format!(
            "有 {} 个字符无法映射为 Unicode，文本层质量较差",
            text.unicode_error_count
        ));
    }

    let invoice_code = parse_invoice_code(text);
    let invoice_number = parse_invoice_number(text);
    let document_type = detect_document_type(text, invoice_number.as_deref());
    let is_itinerary = document_type == DOC_ITINERARY;
    let invoice_date = parse_invoice_date(text, &document_type);

    let (category, category_hits) = classify(&format!("{}\n{}", text.text, text.compact));
    if !category_hits.is_empty() {
        notes.push(format!("分类关键词：{}", category_hits.join("、")));
    }
    let seller = parse_seller(text, &category, &document_type);
    let money = collect_money_values(text);
    let (total, amount, tax) =
        resolve_amounts(text, &money, &category, &document_type, &mut notes);
    let mut item_name = parse_items(text, &category, &document_type);
    let (nights, stay_unit) = parse_stay(text, &category);
    if let (Some(nights), Some(unit)) = (nights, stay_unit.as_deref()) {
        if unit == "天" || unit == "晚" || unit == "夜" {
            notes.push(format!("住宿 {nights} {unit}"));
        }
    }
    if category == CATEGORY_HOTEL {
        item_name = clean_hotel_item(item_name, stay_unit.as_deref());
    }
    let trips = crate::trips::extract(text, &document_type, &category);
    if trips.len() > 1 {
        notes.push(format!("已解析 {} 笔行程明细", trips.len()));
    }

    if is_itinerary {
        if invoice_number.is_none() {
            notes.push("行程单通常不含发票号码，可手动补充".to_string());
        }
    } else if invoice_code.is_none() && invoice_number.is_none() {
        notes.push("未识别到发票代码/号码".to_string());
    }
    if invoice_date.is_none() {
        notes.push(if is_itinerary {
            "未识别到行程日期".to_string()
        } else {
            "未识别到开票日期".to_string()
        });
    }
    if total.is_none() {
        notes.push(if is_itinerary {
            "未识别到合计金额".to_string()
        } else {
            "未识别到价税合计".to_string()
        });
    }
    if amount.is_none() {
        notes.push("未识别到金额".to_string());
    }
    if tax.is_none() {
        notes.push("未识别到税额".to_string());
    }
    if seller.is_none()
        && !is_itinerary
        && !matches!(category.as_str(), CATEGORY_TRAIN | CATEGORY_FLIGHT)
    {
        notes.push("未识别到销售方".to_string());
    }
    if category == CATEGORY_OTHER {
        notes.push("未能按关键词自动分类".to_string());
    }
    if !is_itinerary {
        if let (Some(amount), Some(tax), Some(total)) = (amount, tax, total) {
            if (amount + tax - total).abs() > 0.021 {
                notes.push("金额与税额之和不等于价税合计".to_string());
            }
        }
    }

    let confidence = score_confidence(
        text,
        &document_type,
        invoice_number.as_deref(),
        invoice_date.as_deref(),
        seller.as_deref(),
        total,
        amount,
        tax,
        &category,
        item_name.as_deref(),
    );

    let critical_missing = if is_itinerary {
        invoice_date.is_none() || total.is_none()
    } else {
        invoice_number.is_none() || total.is_none()
    };
    let needs_manual = text.is_empty()
        || confidence < 0.75
        || critical_missing
        || category == CATEGORY_OTHER;

    ParsedInvoice {
        invoice_code,
        invoice_number,
        invoice_date,
        seller,
        amount,
        tax,
        total,
        item_name,
        nights,
        stay_unit,
        trips,
        document_type,
        category,
        confidence,
        status: if needs_manual {
            STATUS_PENDING.to_string()
        } else {
            STATUS_CONFIRMED.to_string()
        },
        notes,
    }
}

fn detect_document_type(text: &DocumentText, invoice_number: Option<&str>) -> String {
    if invoice_number.is_none()
        && (text.compact.contains("行程单") || text.compact.contains("行程报销单"))
    {
        DOC_ITINERARY.to_string()
    } else {
        DOC_INVOICE.to_string()
    }
}

fn parse_invoice_code(text: &DocumentText) -> Option<String> {
    if let Some(found) = find_captures(&CODE_LABEL_RE, &text.text) {
        let code = found.0;
        if code.len() == 10 || code.len() == 12 {
            return Some(code);
        }
    }
    let anchors = label_anchors(text, &["发票代码"]);
    let candidates = digit_words(text, 10, 12);
    nearest_candidate(&anchors, &candidates, |candidate| candidate.0.clone())
}

fn parse_invoice_number(text: &DocumentText) -> Option<String> {
    if let Some(found) = find_captures(&NUMBER_LABEL_RE, &text.text) {
        let number = found.0;
        if number.len() == 20 || number.len() == 8 {
            return Some(number);
        }
    }
    if let Some(found) = find_captures(&NUMBER_LABEL_RE, &text.compact) {
        let number = found.0;
        if number.len() == 20 || number.len() == 8 {
            return Some(number);
        }
    }
    let anchors = label_anchors(text, &["发票号码"]);
    let candidates = digit_words(text, 8, 20)
        .into_iter()
        .filter(|(value, _, _)| value.len() == 8 || value.len() == 20)
        .collect::<Vec<_>>();
    nearest_candidate(&anchors, &candidates, |candidate| candidate.0.clone())
}

fn parse_invoice_date(text: &DocumentText, document_type: &str) -> Option<String> {
    let is_itinerary = document_type == DOC_ITINERARY;

    if is_itinerary {
        if let Some(found) = find_captures(&TRAVEL_DATE_RE, &text.text) {
            return normalize_date(&found.0, &found.1, &found.2);
        }
        if let Some(found) = find_captures(&TRAVEL_DATE_RE, &text.compact) {
            return normalize_date(&found.0, &found.1, &found.2);
        }
    }

    if let Some(found) = find_captures(&DATE_LABEL_RE, &text.text) {
        return normalize_date(&found.0, &found.1, &found.2);
    }
    if let Some(found) = find_captures(&DATE_LABEL_RE, &text.compact) {
        return normalize_date(&found.0, &found.1, &found.2);
    }

    let mut anchors = label_anchors(text, &["开票日期"]);
    if is_itinerary {
        anchors.extend(label_anchors(
            text,
            &["行程时间", "出行时间", "乘机日期", "出发日期", "行程日期", "出行日期"],
        ));
    }

    let mut date_candidates: Vec<(String, f32, f32)> = Vec::new();
    for line in &text.lines {
        if let Some(date) = date_from_line(line) {
            date_candidates.push((date, line.left, line.center_y()));
        }
    }
    if !date_candidates.is_empty() {
        if anchors.is_empty() {
            return date_candidates.first().map(|candidate| candidate.0.clone());
        }
        return nearest_candidate(&anchors, &date_candidates, |candidate| {
            candidate.0.clone()
        });
    }
    None
}

fn date_from_line(line: &TextLine) -> Option<String> {
    if let Some(captures) = DATE_RE.captures(&line.compact) {
        return normalize_date(&captures[1], &captures[2], &captures[3]);
    }
    if let Some(captures) = DATE_ALT_RE.captures(&line.compact) {
        return normalize_date(&captures[1], &captures[2], &captures[3]);
    }
    None
}

fn normalize_date(year: &str, month: &str, day: &str) -> Option<String> {
    let year: i32 = year.parse().ok()?;
    let month: i32 = month.parse().ok()?;
    let day: i32 = day.parse().ok()?;
    if !(2000..=2099).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn collect_money_values(text: &DocumentText) -> Vec<MoneyValue> {
    let mut values = Vec::new();

    for (line_index, line) in text.lines.iter().enumerate() {
        let mut found_in_line = false;
        for word in &line.words {
            if let Some(value) = parse_money(&word.text) {
                values.push(MoneyValue {
                    value,
                    x: word.center_x(),
                    y: word.center_y(),
                    line: line_index,
                });
                found_in_line = true;
            }
        }
        if found_in_line {
            continue;
        }
        // 少量 PDF 会把金额与文字合并在一个词里，用行内扫描兜底。
        let compact = &line.compact;
        let total_chars = compact.chars().count().max(1) as f32;
        for matched in MONEY_SCAN_RE.find_iter(compact) {
            if let Some(value) = parse_money(matched.as_str()) {
                let offset = compact[..matched.start()].chars().count() as f32;
                values.push(MoneyValue {
                    value,
                    x: line.left + line.width() * (offset / total_chars),
                    y: line.center_y(),
                    line: line_index,
                });
            }
        }
    }

    values
}

fn parse_money(raw: &str) -> Option<f64> {
    let trimmed = raw
        .trim()
        .trim_matches(|ch| ch == '¥' || ch == '￥')
        .replace(',', "")
        .replace('−', "-")
        .replace('－', "-");
    if !MONEY_STRICT_RE.is_match(&trimmed) {
        return None;
    }
    let value: f64 = trimmed.parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some(round_money(value))
}

fn round_money(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn resolve_amounts(
    text: &DocumentText,
    money: &[MoneyValue],
    category: &str,
    document_type: &str,
    notes: &mut Vec<String>,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let is_itinerary = document_type == DOC_ITINERARY;
    let anchors = total_anchors(text, is_itinerary);
    let mut total = nearest_money_to_anchors(money, &anchors).map(|candidate| candidate.value);

    let item_sum = sum_item_rows(text, money);
    let line_pair = pair_from_total_line(text, money);

    if let Some(item_sum) = item_sum {
        let item_total = round_money(item_sum.0 + item_sum.1);
        match total {
            None => total = Some(item_total),
            Some(current) => {
                if (current - item_total).abs() > 0.021 {
                    if pair_for_total(text, money, current).is_none()
                        && money_contains(money, item_total)
                    {
                        total = Some(item_total);
                    }
                }
            }
        }
    }

    if total.is_none() {
        if let Some((amount, tax)) = line_pair {
            total = Some(round_money(amount + tax));
        }
    }

    if total.is_none() {
        if let Some(upper) = find_upper_amount(text) {
            total = Some(upper);
            notes.push(if is_itinerary {
                "合计金额取自大写金额".to_string()
            } else {
                "价税合计取自大写金额".to_string()
            });
        }
    }

    let total = total.filter(|value| value.is_finite());

    let (mut amount, mut tax) = if let Some(total) = total {
        if let Some((pair_amount, pair_tax)) = pair_for_total(text, money, total) {
            (Some(pair_amount), Some(pair_tax))
        } else if let Some((item_amount, item_tax)) = item_sum {
            let sum = round_money(item_amount + item_tax);
            if (sum - total).abs() > 0.021 {
                notes.push("明细金额合计与价税合计不一致，请人工核对".to_string());
            }
            (Some(item_amount), Some(item_tax))
        } else if let Some((line_amount, line_tax)) = line_pair {
            let sum = round_money(line_amount + line_tax);
            if (sum - total).abs() > 0.021 {
                notes.push("合计行金额与价税合计不一致，请人工核对".to_string());
            }
            (Some(line_amount), Some(line_tax))
        } else if is_itinerary {
            notes.push("行程单不单列税额，税额按 0 计".to_string());
            (Some(total), Some(0.0))
        } else if category == CATEGORY_TRAIN {
            notes.push("铁路客票未单列税额，税额按 0 计".to_string());
            (Some(total), Some(0.0))
        } else {
            (Some(total), None)
        }
    } else if let Some((item_amount, item_tax)) = item_sum {
        (Some(item_amount), Some(item_tax))
    } else if let Some((line_amount, line_tax)) = line_pair {
        (Some(line_amount), Some(line_tax))
    } else {
        (None, None)
    };

    if tax.is_none() {
        if let (Some(total), Some(amount_value)) = (total, amount) {
            let derived = round_money(total - amount_value);
            if derived.abs() > 0.001 && derived.abs() <= total.abs().max(1.0) * 10.0 {
                tax = Some(derived);
            }
        }
    }
    if amount.is_none() {
        if let (Some(total), Some(tax_value)) = (total, tax) {
            amount = Some(round_money(total - tax_value));
        }
    }

    let amount = amount.map(round_money);
    let tax = tax.map(round_money);

    (total.map(round_money), amount, tax)
}

fn money_contains(money: &[MoneyValue], value: f64) -> bool {
    money.iter().any(|candidate| (candidate.value - value).abs() <= 0.011)
}

fn total_anchors(text: &DocumentText, is_itinerary: bool) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    for line in &text.lines {
        let compact = &line.compact;
        let priority = if compact.contains("价税合计") || compact.contains("小写") {
            Some(0u8)
        } else if compact.contains("合计金额")
            || compact.contains("总金额")
            || compact.contains("应付金额")
            || compact.contains("支付金额")
        {
            Some(1u8)
        } else if compact.contains("票价") {
            Some(2u8)
        } else if is_itinerary
            && (compact.contains("合计") || compact.contains("总计") || compact.contains("费用合计"))
        {
            Some(3u8)
        } else {
            None
        };

        let Some(priority) = priority else { continue };
        let labels = if compact.contains("价税合计") {
            ["价税合计", "小写"]
        } else if compact.contains("票价") {
            ["票价", ""]
        } else if compact.contains("总计") {
            ["总计", ""]
        } else if compact.contains("合计金额") {
            ["合计金额", ""]
        } else {
            ["合计", ""]
        };

        let mut added = false;
        for word in &line.words {
            if labels
                .iter()
                .filter(|label| !label.is_empty())
                .any(|label| word.text.contains(label))
            {
                anchors.push(Anchor {
                    x: word.center_x(),
                    y: word.center_y(),
                    width: word.width(),
                    priority,
                });
                added = true;
            }
        }
        if !added {
            anchors.push(Anchor {
                x: line.left,
                y: line.center_y(),
                width: line.width(),
                priority,
            });
        }
    }
    anchors
}

fn nearest_money_to_anchors<'a>(money: &'a [MoneyValue], anchors: &[Anchor]) -> Option<&'a MoneyValue> {
    if anchors.is_empty() {
        return None;
    }
    let mut best: Option<(&MoneyValue, f32)> = None;
    for value in money {
        let mut value_score = f32::MAX;
        for anchor in anchors {
            let distance = anchor_distance(anchor, value.x, value.y, 12.0);
            let score = anchor.priority as f32 * 1000.0 + distance;
            value_score = value_score.min(score);
        }
        if best.map(|(_, current)| value_score < current).unwrap_or(true) {
            best = Some((value, value_score));
        }
    }
    best.map(|(value, _)| value)
}

fn anchor_distance(anchor: &Anchor, x: f32, y: f32, tolerance: f32) -> f32 {
    let same_row = (y - anchor.y).abs() <= tolerance;
    if same_row && x >= anchor.x - anchor.width * 0.5 {
        (x - anchor.x).max(0.0) * 0.12 + (y - anchor.y).abs() * 0.5
    } else if y < anchor.y {
        (anchor.y - y) + (x - anchor.x).abs() * 0.65
    } else {
        400.0 + (y - anchor.y) + (x - anchor.x).abs() * 0.65
    }
}

/// 解析明细行：每行“金额 + 人民币符号 + 税额”结构，取行内最后两个金额。
fn sum_item_rows(text: &DocumentText, money: &[MoneyValue]) -> Option<(f64, f64)> {
    let mut amount_sum = 0.0;
    let mut tax_sum = 0.0;
    let mut count = 0;

    for (line_index, line) in text.lines.iter().enumerate() {
        let compact = line.compact.replace('＊', "*");
        if !compact.contains('*') || compact.contains("合计") {
            continue;
        }
        let mut values: Vec<&MoneyValue> = money
            .iter()
            .filter(|value| value.line == line_index)
            .collect();
        if values.len() < 2 {
            continue;
        }
        values.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        let tax = values[values.len() - 1];
        let amount = values[values.len() - 2];
        amount_sum += amount.value;
        tax_sum += tax.value;
        count += 1;
    }

    if count == 0 {
        None
    } else {
        Some((round_money(amount_sum), round_money(tax_sum)))
    }
}

fn pair_from_total_line(text: &DocumentText, money: &[MoneyValue]) -> Option<(f64, f64)> {
    for (line_index, line) in text.lines.iter().enumerate() {
        if !line.compact.contains("合计") || line.compact.contains("价税合计") {
            continue;
        }
        let mut values: Vec<&MoneyValue> = money
            .iter()
            .filter(|value| value.line == line_index)
            .collect();
        if values.len() < 2 {
            continue;
        }
        values.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        return Some((round_money(values[0].value), round_money(values[1].value)));
    }
    None
}

/// 在已知价税合计时，找出一对“金额 + 税额”。
fn pair_for_total(text: &DocumentText, money: &[MoneyValue], total: f64) -> Option<(f64, f64)> {
    let mut best: Option<(&MoneyValue, &MoneyValue, f32)> = None;

    for (i, first) in money.iter().enumerate() {
        for second in money.iter().skip(i + 1) {
            let sum = round_money(first.value + second.value);
            if (sum - total).abs() > 0.011 {
                continue;
            }
            let same_line = first.line == second.line;
            let line_has_total_label = same_line
                && text
                    .lines
                    .get(first.line)
                    .map(|line| line.compact.contains("合计"))
                    .unwrap_or(false);
            if !same_line || !line_has_total_label {
                continue;
            }
            let mut score = (first.x - second.x).abs() * 0.05;
            if first.value == total || second.value == total {
                score += 30.0;
            }
            let (amount, tax) = if first.x <= second.x {
                (first, second)
            } else {
                (second, first)
            };
            if tax.value.abs() > amount.value.abs() {
                score += 4.0;
            }
            if best
                .map(|(_, _, current)| score < current)
                .unwrap_or(true)
            {
                best = Some((amount, tax, score));
            }
        }
    }

    best.map(|(amount, tax, _)| (amount.value, tax.value))
}

fn find_upper_amount(text: &DocumentText) -> Option<f64> {
    for line in &text.lines {
        for matched in UPPER_AMOUNT_RE.find_iter(&line.compact) {
            let value = matched.as_str();
            if value.contains('元') || value.contains('圆') {
                if let Some(parsed) = parse_upper_amount(value) {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

fn parse_upper_amount(raw: &str) -> Option<f64> {
    let mut total = 0.0f64;
    let mut section = 0.0f64;
    let mut current = 0.0f64;
    let mut seen_yuan = false;
    let mut jiao = 0.0f64;
    let mut fen = 0.0f64;

    for ch in raw.chars() {
        match ch {
            '零' => {}
            '壹' => current = 1.0,
            '贰' => current = 2.0,
            '叁' => current = 3.0,
            '肆' => current = 4.0,
            '伍' => current = 5.0,
            '陆' => current = 6.0,
            '柒' => current = 7.0,
            '捌' => current = 8.0,
            '玖' => current = 9.0,
            '拾' => {
                if current == 0.0 {
                    current = 1.0;
                }
                section += current * 10.0;
                current = 0.0;
            }
            '佰' => {
                if current == 0.0 {
                    current = 1.0;
                }
                section += current * 100.0;
                current = 0.0;
            }
            '仟' => {
                if current == 0.0 {
                    current = 1.0;
                }
                section += current * 1000.0;
                current = 0.0;
            }
            '万' => {
                section += current;
                current = 0.0;
                total += section * 10_000.0;
                section = 0.0;
            }
            '亿' => {
                section += current;
                current = 0.0;
                total = (total + section) * 100_000_000.0;
                section = 0.0;
            }
            '元' | '圆' => {
                section += current;
                current = 0.0;
                total += section;
                section = 0.0;
                seen_yuan = true;
            }
            '角' => {
                jiao = current * 0.1;
                current = 0.0;
            }
            '分' => {
                fen = current * 0.01;
                current = 0.0;
            }
            '整' | '正' => {}
            _ => return None,
        }
    }

    if !seen_yuan {
        return None;
    }

    let value = round_money(total + jiao + fen);
    if value > 0.0 {
        Some(value)
    } else {
        None
    }
}

fn parse_items(text: &DocumentText, category: &str, document_type: &str) -> Option<String> {
    let mut items: Vec<String> = Vec::new();
    for line in &text.lines {
        let compact = line.compact.replace('＊', "*");
        for captures in ITEM_RE.captures_iter(&compact) {
            let category_name = captures[1].trim();
            let name = captures[2]
                .trim()
                .trim_matches(|ch: char| {
                    matches!(ch, '-' | '−' | '－' | '_' | '·' | '，' | ',' | '。')
                })
                .trim();
            if category_name.is_empty() || name.is_empty() {
                continue;
            }
            let item = format!("*{category_name}*{name}");
            if !items.contains(&item) {
                items.push(item);
            }
            if items.len() >= 4 {
                break;
            }
        }
        if items.len() >= 4 {
            break;
        }
    }

    if items.is_empty() {
        if document_type == DOC_ITINERARY {
            if let Some(title) = itinerary_title(text) {
                return Some(title);
            }
        }
        let fallback = match category {
            CATEGORY_HOTEL => "住宿服务",
            CATEGORY_TAXI if document_type == DOC_ITINERARY => "打车行程单",
            CATEGORY_TAXI => "客运服务",
            CATEGORY_TRAIN if document_type == DOC_ITINERARY => "铁路行程单",
            CATEGORY_TRAIN => "铁路电子客票",
            CATEGORY_FLIGHT => "航空运输电子客票",
            _ => return None,
        };
        return Some(fallback.to_string());
    }

    let mut value = items.join("、");
    if value.chars().count() > 160 {
        value = value.chars().take(160).collect();
    }
    Some(value)
}

fn itinerary_title(text: &DocumentText) -> Option<String> {
    let mut best: Option<&str> = None;
    for line in &text.lines {
        let compact = line.compact.replace('＊', "*");
        if !compact.contains("行程单") || compact.chars().count() > 80 {
            continue;
        }
        let candidate = line.text.trim();
        if candidate.chars().count() < 4 {
            continue;
        }
        if best
            .map(|current| candidate.chars().count() < current.chars().count())
            .unwrap_or(true)
        {
            best = Some(candidate);
        }
    }
    best.map(|title| title.chars().take(80).collect())
}

/// 解析住宿天数：优先取项目行“单位 + 数量”，其次用入住/离店日期计算。
fn parse_stay(text: &DocumentText, category: &str) -> (Option<f64>, Option<String>) {
    if category != CATEGORY_HOTEL {
        return (None, None);
    }

    let units = ["天", "晚", "夜", "间夜", "日"];

    for line in &text.lines {
        let compact = line.compact.replace('＊', "*");
        if !compact.contains('*') {
            continue;
        }
        if !(compact.contains("住宿") || compact.contains("客房") || compact.contains("房费")) {
            continue;
        }

        let tokens: Vec<&str> = line.text.split_whitespace().collect();
        for (index, token) in tokens.iter().enumerate() {
            if let Some(unit) = units.iter().find(|unit| token.trim() == **unit) {
                if let Some(value) = tokens.get(index + 1).and_then(|next| parse_quantity(next)) {
                    return (Some(value), Some((*unit).to_string()));
                }
            }
        }

        // 单位与项目名粘连，例如“*住宿服务*住宿费天30”。
        for unit in units {
            let marker = format!("{unit}");
            if let Some(position) = compact.find(&marker) {
                let rest = &compact[position + marker.len()..];
                let digits: String = rest
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                    .collect();
                if let Some(value) = parse_quantity(&digits) {
                    if value > 0.0 && value < 3650.0 {
                        return (Some(value), Some(unit.to_string()));
                    }
                }
            }
        }
    }

    match stay_nights_from_dates(text) {
        Some(nights) => (Some(nights as f64), Some("晚".to_string())),
        None => (None, None),
    }
}

fn parse_quantity(raw: &str) -> Option<f64> {
    let value: f64 = raw.trim().replace(',', "").parse().ok()?;
    if value.is_finite() && value > 0.0 && value < 3650.0 {
        Some(value)
    } else {
        None
    }
}

fn stay_nights_from_dates(text: &DocumentText) -> Option<i64> {
    let check_in = date_after_label(text, &["入住日期", "入住", "到店日期"])?;
    let check_out = date_after_label(text, &["离店日期", "离店", "退房日期"])?;
    let nights = (check_out - check_in).num_days();
    if (1..=365).contains(&nights) {
        Some(nights)
    } else {
        None
    }
}

fn date_after_label(text: &DocumentText, labels: &[&str]) -> Option<chrono::NaiveDate> {
    for (index, line) in text.lines.iter().enumerate() {
        let compact = &line.compact;
        for label in labels {
            let Some(position) = compact.find(label) else {
                continue;
            };
            let after = &compact[position + label.len()..];
            if let Some(date) = first_date(after) {
                return Some(date);
            }
            // 标签与日期分行的版式。
            for next in text.lines.iter().skip(index + 1).take(2) {
                if let Some(date) = first_date(&next.compact) {
                    return Some(date);
                }
            }
        }
    }
    None
}

fn first_date(haystack: &str) -> Option<chrono::NaiveDate> {
    let captures = DATE_RE
        .captures(haystack)
        .or_else(|| DATE_ALT_RE.captures(haystack))?;
    let year: i32 = captures[1].parse().ok()?;
    let month: u32 = captures[2].parse().ok()?;
    let day: u32 = captures[3].parse().ok()?;
    chrono::NaiveDate::from_ymd_opt(year, month, day)
}

/// 项目名末尾粘连的单位（如“住宿服务天”）去掉，天数单独展示。
fn clean_hotel_item(item: Option<String>, unit: Option<&str>) -> Option<String> {
    let item = item?;
    let Some(unit) = unit else { return Some(item) };
    if item.ends_with(unit) && item.chars().count() > unit.chars().count() + 2 {
        Some(item[..item.len() - unit.len()].to_string())
    } else {
        Some(item)
    }
}

fn parse_seller(text: &DocumentText, category: &str, document_type: &str) -> Option<String> {
    let (candidates, buyer_names) = name_candidates(text);
    if candidates.is_empty() {
        return None;
    }

    let anchors = seller_anchors(text);
    let explicit = candidates
        .iter()
        .find(|candidate| candidate.explicit_seller)
        .cloned();

    if let Some(explicit) = explicit {
        return Some(explicit.name);
    }

    let pool: Vec<&NameCandidate> = candidates
        .iter()
        .filter(|candidate| !buyer_names.iter().any(|buyer| buyer == &candidate.name))
        .collect();

    if pool.is_empty() {
        return None;
    }

    if !anchors.is_empty() {
        let mut best: Option<(&NameCandidate, f32)> = None;
        for candidate in &pool {
            let mut score = f32::MAX;
            for anchor in &anchors {
                let distance = anchor_distance(anchor, candidate.x, candidate.y, 90.0);
                score = score.min(distance);
            }
            if best.map(|(_, current)| score < current).unwrap_or(true) {
                best = Some((candidate, score));
            }
        }
        if let Some((candidate, score)) = best {
            if score < 600.0 {
                return Some(candidate.name.clone());
            }
        }
    }

    if document_type == DOC_ITINERARY {
        if let Some(provider) = itinerary_provider(text, category) {
            return Some(provider);
        }
    }

    if matches!(category, CATEGORY_TRAIN | CATEGORY_FLIGHT) {
        // 铁路/航空票据通常只有购买方名称，没有销售方名称，避免误填。
        return None;
    }

    if pool.len() >= 2 {
        return pool
            .iter()
            .max_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
            .map(|candidate| candidate.name.clone());
    }

    let only = pool[0];
    let page_width = text.pages.first().map(|page| page.width).unwrap_or(595.0);
    if only.x > page_width * 0.42 {
        Some(only.name.clone())
    } else {
        None
    }
}

fn name_candidates(text: &DocumentText) -> (Vec<NameCandidate>, Vec<String>) {
    let mut candidates: Vec<NameCandidate> = Vec::new();
    let mut buyer_names: Vec<String> = Vec::new();

    for line in &text.lines {
        let compact = line.compact.replace('＊', "*");
        let total_chars = compact.chars().count().max(1) as f32;

        let mut offset = 0usize;
        while let Some(position) = compact[offset..].find("名称") {
            let name_index = offset + position;
            let after_name = name_index + "名称".len();
            let before_name = &compact[..name_index];
            if before_name.ends_with("项目")
                || before_name.ends_with("货物")
                || before_name.ends_with("商品")
                || before_name.ends_with("服务")
            {
                offset = after_name;
                continue;
            }
            let rest = &compact[after_name..];
            let rest_trimmed = rest.trim_start_matches([':', '：', '|', ' ']);
            let consumed = rest.len() - rest_trimmed.len();
            let value_start = after_name + consumed;

            if !rest_trimmed.is_empty() {
                let value = cut_name(rest_trimmed);
                if is_valid_name(&value) {
                    let char_offset = compact[..value_start].chars().count() as f32;
                    let x = line.left + line.width() * (char_offset / total_chars);
                    let explicit_seller = before_name.ends_with("销售方");
                    if before_name.contains("购买方") {
                        buyer_names.push(value.clone());
                    }
                    candidates.push(NameCandidate {
                        name: value,
                        x,
                        y: line.center_y(),
                        explicit_seller,
                        from_company_word: false,
                    });
                }
            }
            offset = name_index + "名称".len();
        }

        // “销售方：XXX” 形式
        if let Some(position) = compact.find("销售方") {
            let start = position + "销售方".len();
            let rest = compact[start..].trim_start_matches([':', '：', '|', ' ']);
            let value = cut_name(rest);
            if is_valid_name(&value) {
                let char_offset = compact[..start].chars().count() as f32;
                candidates.push(NameCandidate {
                    name: value,
                    x: line.left + line.width() * (char_offset / total_chars),
                    y: line.center_y(),
                    explicit_seller: true,
                    from_company_word: false,
                });
            }
        }

        for word in &line.words {
            let cleaned = clean_name_token(&word.text);
            if is_company_like(&cleaned) {
                candidates.push(NameCandidate {
                    name: cleaned,
                    x: word.center_x(),
                    y: word.center_y(),
                    explicit_seller: false,
                    from_company_word: true,
                });
            }
        }
    }

    // 标签与值分列（如“名称：”在上方，公司名在下方）时，用最近的含公司特征词兜底。
    let company_words: Vec<NameCandidate> = candidates
        .iter()
        .filter(|candidate| candidate.from_company_word)
        .cloned()
        .collect();
    let label_points: Vec<(f32, f32)> = text
        .lines
        .iter()
        .filter(|line| line.compact.replace('＊', "*").contains("名称"))
        .map(|line| (line.left, line.center_y()))
        .collect();

    for (x, y) in label_points {
        let mut best: Option<(&NameCandidate, f32)> = None;
        for company in &company_words {
            if !(company.y < y + 20.0) {
                continue;
            }
            let distance = (y - company.y).abs() + (company.x - x).abs() * 0.4;
            if best.map(|(_, current)| distance < current).unwrap_or(true) {
                best = Some((company, distance));
            }
        }
        if let Some((company, _)) = best {
            candidates.push(NameCandidate {
                name: company.name.clone(),
                x: company.x,
                y: company.y,
                explicit_seller: false,
                from_company_word: false,
            });
        }
    }

    // 去重，保留“显式销售方”优先的候选。
    let mut unique: Vec<NameCandidate> = Vec::new();
    for candidate in candidates {
        if let Some(existing) = unique.iter_mut().find(|item| item.name == candidate.name) {
            existing.explicit_seller |= candidate.explicit_seller;
            if candidate.from_company_word {
                existing.x = candidate.x;
                existing.y = candidate.y;
            }
        } else {
            unique.push(candidate);
        }
    }

    (unique, buyer_names)
}

fn clean_name_token(raw: &str) -> String {
    let value = match raw.rfind(['：', ':']) {
        Some(index) => &raw[index + raw[index..].chars().next().map(char::len_utf8).unwrap_or(1)..],
        None => raw,
    };
    cut_name(value)
}

fn cut_name(raw: &str) -> String {
    let mut end = raw.len();
    for marker in NAME_CUT_MARKERS {
        if let Some(position) = raw.find(marker) {
            if position > 0 && position < end {
                end = position;
            }
        }
    }

    let mut value = raw[..end].to_string();
    // 公司名后直接粘连税号时截断连续 6 位以上数字。
    let chars: Vec<char> = value.chars().collect();
    let mut digits = 0;
    let mut cut_at = None;
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_digit() {
            digits += 1;
            if digits >= 6 {
                cut_at = Some(index + 1 - digits);
                break;
            }
        } else {
            digits = 0;
        }
    }
    if let Some(index) = cut_at {
        value = chars[..index].iter().collect();
    }

    value
        .trim_matches(|ch: char| {
            matches!(ch, ':' | '：' | '|' | ' ' | '\t' | '，' | ',' | '。' | ';' | '；')
        })
        .to_string()
}

fn is_valid_name(value: &str) -> bool {
    let count = value.chars().count();
    if !(2..=60).contains(&count) {
        return false;
    }
    if value
        .chars()
        .any(|ch| matches!(ch, '%' | '¥' | '￥' | '*' | ':' | '：'))
    {
        return false;
    }
    let labels = [
        "购买方信息",
        "销售方信息",
        "购买方名称",
        "销售方名称",
        "项目名称",
        "名称",
        "信息",
        "单价",
        "数量",
        "金额",
        "税额",
        "税率",
        "单位",
        "规格型号",
    ];
    if labels.contains(&value) {
        return false;
    }
    value.chars().any(|ch| ch.is_alphabetic())
}

fn is_company_like(value: &str) -> bool {
    let count = value.chars().count();
    if !(4..=60).contains(&count) {
        return false;
    }
    if !value.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)) {
        return false;
    }
    COMPANY_MARKERS.iter().any(|marker| value.contains(marker))
}

fn itinerary_provider(text: &DocumentText, _category: &str) -> Option<String> {
    // 标题形如“腾讯出行服务—打车——行程单”，破折号前就是服务提供方。
    for line in &text.lines {
        let compact = line.compact.replace('＊', "*");
        if !compact.contains("行程单") {
            continue;
        }
        if let Some(position) = ["——", "—", "－", "-"]
            .iter()
            .filter_map(|separator| compact.find(separator))
            .min()
        {
            let prefix =
                compact[..position].trim_matches(|ch: char| matches!(ch, ':' | '：' | '|' | ' '));
            if is_valid_name(prefix) && !prefix.contains("航空运输电子客票") {
                return Some(prefix.to_string());
            }
        }
    }

    let markers = ["出行", "航空", "铁路", "客运", "旅行", "运输"];
    for line in &text.lines {
        for word in &line.words {
            let cleaned = clean_name_token(&word.text);
            if cleaned.contains("行程单") || !is_valid_name(&cleaned) {
                continue;
            }
            if markers.iter().any(|marker| cleaned.contains(marker)) {
                return Some(cleaned);
            }
        }
    }
    None
}

fn seller_anchors(text: &DocumentText) -> Vec<Anchor> {
    let mut anchors = Vec::new();

    for line in &text.lines {
        if line.compact.contains("销售方") {
            anchors.push(Anchor {
                x: line.left,
                y: line.center_y(),
                width: line.width(),
                priority: 0,
            });
        }
    }

    // 竖排的“销售方信息”标签
    for (index, line) in text.lines.iter().enumerate() {
        if line.compact != "销" {
            continue;
        }
        let x = line.left;
        let y_top = line.center_y();
        let mut found_sell = None;
        let mut found_side = None;
        for next in text.lines.iter().skip(index + 1) {
            let dy = y_top - next.center_y();
            if dy <= 0.0 || dy > 45.0 {
                continue;
            }
            if (next.left - x).abs() > 12.0 {
                continue;
            }
            if next.compact == "售" && found_sell.is_none() {
                found_sell = Some(next.center_y());
            } else if (next.compact == "方" || next.compact.starts_with('方'))
                && found_sell.is_some()
                && found_side.is_none()
            {
                found_side = Some(next.center_y());
                break;
            }
        }
        if found_sell.is_some() && found_side.is_some() {
            anchors.push(Anchor {
                x,
                y: (y_top + found_side.unwrap_or(y_top)) / 2.0,
                width: line.width().max(10.0),
                priority: 0,
            });
        }
    }

    anchors
}

fn label_anchors(text: &DocumentText, needles: &[&str]) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    for line in &text.lines {
        let before = anchors.len();
        for word in &line.words {
            if needles.iter().any(|needle| word.text.contains(needle)) {
                anchors.push(Anchor {
                    x: word.center_x(),
                    y: word.center_y(),
                    width: word.width(),
                    priority: 0,
                });
            }
        }
        if anchors.len() == before && needles.iter().any(|needle| line.compact.contains(needle)) {
            anchors.push(Anchor {
                x: line.left,
                y: line.center_y(),
                width: line.width(),
                priority: 0,
            });
        }
    }
    anchors
}

fn digit_words(
    text: &DocumentText,
    min_len: usize,
    max_len: usize,
) -> Vec<(String, f32, f32)> {
    let mut out = Vec::new();
    for line in &text.lines {
        for word in &line.words {
            let digits = word.text.trim();
            if DIGITS_RE.is_match(digits)
                && (min_len..=max_len).contains(&digits.len())
            {
                out.push((digits.to_string(), word.center_x(), word.center_y()));
            }
        }
    }
    out
}

fn nearest_candidate<T, F>(
    anchors: &[Anchor],
    candidates: &[(T, f32, f32)],
    to_string: F,
) -> Option<T>
where
    T: Clone,
    F: Fn(&(T, f32, f32)) -> T,
{
    if candidates.is_empty() {
        return None;
    }
    if anchors.is_empty() {
        return None;
    }
    let mut best: Option<(&(T, f32, f32), f32)> = None;
    for candidate in candidates {
        let mut score = f32::MAX;
        for anchor in anchors {
            score = score.min(anchor_distance(anchor, candidate.1, candidate.2, 12.0));
        }
        if best.map(|(_, current)| score < current).unwrap_or(true) {
            best = Some((candidate, score));
        }
    }
    best.map(|(candidate, _)| to_string(candidate))
}

fn find_captures(regex: &Regex, haystack: &str) -> Option<(String, String, String)> {
    let captures = regex.captures(haystack)?;
    if captures.len() >= 4 {
        Some((
            captures[1].to_string(),
            captures[2].to_string(),
            captures[3].to_string(),
        ))
    } else {
        captures
            .get(1)
            .map(|group| (group.as_str().to_string(), String::new(), String::new()))
    }
}

fn score_confidence(
    text: &DocumentText,
    document_type: &str,
    invoice_number: Option<&str>,
    invoice_date: Option<&str>,
    seller: Option<&str>,
    total: Option<f64>,
    amount: Option<f64>,
    tax: Option<f64>,
    category: &str,
    item_name: Option<&str>,
) -> f64 {
    let mut score = 1.0f64;
    let is_itinerary = document_type == DOC_ITINERARY;

    if text.is_empty() {
        return 0.0;
    }
    if is_itinerary {
        if total.is_none() {
            score -= 0.45;
        }
        if invoice_date.is_none() {
            score -= 0.25;
        }
        if seller.is_none() {
            score -= 0.05;
        }
    } else {
        if invoice_number.is_none() {
            score -= 0.5;
        } else if !matches!(invoice_number.map(str::len), Some(8) | Some(20)) {
            score -= 0.1;
        }
        if total.is_none() {
            score -= 0.35;
        }
        if invoice_date.is_none() {
            score -= 0.1;
        }
        if seller.is_none() && !matches!(category, CATEGORY_TRAIN | CATEGORY_FLIGHT) {
            score -= 0.1;
        }
    }
    if amount.is_none() {
        score -= 0.08;
    }
    if tax.is_none() && category != CATEGORY_TRAIN && !is_itinerary {
        score -= 0.07;
    }
    if item_name.is_none() {
        score -= 0.05;
    }
    if category == CATEGORY_OTHER {
        score -= 0.15;
    }
    if text.char_count < 30 {
        score -= 0.2;
    }
    if !is_itinerary {
        if let (Some(amount), Some(tax), Some(total)) = (amount, tax, total) {
            if (amount + tax - total).abs() > 0.021 {
                score -= 0.12;
            }
        }
    }

    (score.clamp(0.0, 1.0) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_lines(lines: &[&str]) -> ParsedInvoice {
        parse(&DocumentText::from_lines(lines))
    }

    #[test]
    fn parses_taxi_invoice() {
        let parsed = parse_lines(&[
            "电子发票（普通发票）",
            "旅客运输服务",
            "发票号码: 25347000000143912194",
            "开票日期: 2025年08月14日",
            "购买方信息",
            "名称：合肥耀安科技有限公司",
            "统一社会信用代码/纳税人识别号：91340100MA2N6YLA2Y",
            "销售方信息",
            "名称：合肥滴滴科技有限公司",
            "统一社会信用代码/纳税人识别号：91340123MADBF0YC78",
            "项目名称 单 价 数 量 金 额 税率/征收率 税 额",
            "*运输服务*客运服务费 75.63 1 75.63 3% 2.27",
            "*运输服务*客运服务费 -22.72 3% -0.68",
            "合 计 52.91 ¥ 1.59 ¥",
            "价税合计（大写） 伍拾肆圆伍角整",
            "（小写） 54.50 ¥",
        ]);
        assert_eq!(parsed.invoice_number.as_deref(), Some("25347000000143912194"));
        assert_eq!(parsed.invoice_date.as_deref(), Some("2025-08-14"));
        assert_eq!(parsed.total, Some(54.50));
        assert_eq!(parsed.amount, Some(52.91));
        assert_eq!(parsed.tax, Some(1.59));
        assert_eq!(parsed.category, CATEGORY_TAXI);
        assert_eq!(parsed.document_type, DOC_INVOICE);
        assert_eq!(parsed.seller.as_deref(), Some("合肥滴滴科技有限公司"));
        assert!(parsed.item_name.unwrap().contains("客运服务费"));
        assert_eq!(parsed.status, STATUS_CONFIRMED);
    }

    #[test]
    fn parses_taxi_itinerary() {
        let parsed = parse_lines(&[
            "腾讯出行服务—打车——行程单",
            "服务商 车型 上车时间 城市 起点 终点 金额(元)",
            "1 曹操出行 经济型 07-04 06:09 上海市 起点 终点 34.51",
            "申请日期：2025-07-04 12:41:07",
            "行程时间：2025-07-04 06:09 至 2025-07-04 06:31",
            "共1个行程，合计34.51元",
        ]);
        assert_eq!(parsed.document_type, DOC_ITINERARY);
        assert_eq!(parsed.invoice_date.as_deref(), Some("2025-07-04"));
        assert_eq!(parsed.total, Some(34.51));
        assert_eq!(parsed.category, CATEGORY_TAXI);
        assert_eq!(parsed.seller.as_deref(), Some("腾讯出行服务"));
        assert!(parsed.item_name.unwrap().contains("行程单"));
        assert_eq!(parsed.status, STATUS_CONFIRMED);
    }

    #[test]
    fn parses_flight_itinerary() {
        let parsed = parse_lines(&[
            "航空运输电子客票行程单",
            "乘机日期：2025年08月20日",
            "航班号 MU5137",
            "合计 1234.00",
        ]);
        assert_eq!(parsed.document_type, DOC_ITINERARY);
        assert_eq!(parsed.invoice_date.as_deref(), Some("2025-08-20"));
        assert_eq!(parsed.total, Some(1234.0));
        assert_eq!(parsed.category, CATEGORY_FLIGHT);
        assert_eq!(parsed.amount, Some(1234.0));
        assert_eq!(parsed.tax, Some(0.0));
        assert_eq!(parsed.status, STATUS_CONFIRMED);
    }

    #[test]
    fn parses_railway_ticket() {
        let parsed = parse_lines(&[
            "电子发票（铁路电子客票）",
            "发票号码:25349119423002427634",
            "开票日期:2025年09月03日",
            "2025年08月29日",
            "G3196",
            "二等座",
            "票价:￥412.00",
            "购买方名称:合肥耀安科技有限公司",
            "统一社会信用代码:91340100MA2N6YLA2Y",
        ]);
        assert_eq!(parsed.invoice_number.as_deref(), Some("25349119423002427634"));
        assert_eq!(parsed.invoice_date.as_deref(), Some("2025-09-03"));
        assert_eq!(parsed.total, Some(412.0));
        assert_eq!(parsed.category, CATEGORY_TRAIN);
        assert_eq!(parsed.status, STATUS_CONFIRMED);
    }

    #[test]
    fn scans_no_text_invoice_as_pending() {
        let parsed = parse(&DocumentText::default());
        assert_eq!(parsed.status, STATUS_PENDING);
        assert_eq!(parsed.confidence, 0.0);
        assert!(parsed.notes.iter().any(|note| note.contains("扫描件")));
    }

    #[test]
    fn parses_upper_case_amount() {
        assert_eq!(parse_upper_amount("叁拾肆圆伍角壹分"), Some(34.51));
        assert_eq!(parse_upper_amount("伍拾肆圆伍角整"), Some(54.5));
        assert_eq!(parse_upper_amount("壹万贰仟叁佰肆拾伍元陆角柒分"), Some(12345.67));
        assert_eq!(parse_upper_amount("壹佰元整"), Some(100.0));
    }

    #[test]
    fn parses_hotel_nights_from_unit_and_quantity() {
        let parsed = parse_lines(&[
            "电子发票（普通发票） 发票号码：26352000002592952051",
            "开票日期：2026年11月07日",
            "名称：万星（漳平）置业有限公司龙岩市漳平樱红酒店分公司",
            "项目名称 规格型号 单 位 数 量 单 价 金 额 税率/征收率 税 额",
            "*生产生活服务*住宿服务 天 30 158.415841584158 4752.48 1% 47.52",
            "合 计 ¥4752.48 ¥47.52",
            "价税合计（大写） 肆仟捌佰圆整 （小写）¥4800.00",
        ]);
        assert_eq!(parsed.category, CATEGORY_HOTEL);
        assert_eq!(parsed.nights, Some(30.0));
        assert_eq!(parsed.stay_unit.as_deref(), Some("天"));
        assert_eq!(
            parsed.item_name.as_deref(),
            Some("*生产生活服务*住宿服务")
        );
    }

    #[test]
    fn parses_hotel_nights_from_check_in_dates() {
        let parsed = parse_lines(&[
            "发票号码: 011002100311",
            "开票日期: 2025年06月10日",
            "名称：北京某某酒店有限公司",
            "*住宿服务*住宿费",
            "入住日期：2025-06-01 离店日期：2025-06-04",
            "价税合计（小写） ￥318.00",
        ]);
        assert_eq!(parsed.nights, Some(3.0));
        assert_eq!(parsed.stay_unit.as_deref(), Some("晚"));
    }

    #[test]
    fn no_nights_for_non_hotel() {
        let parsed = parse_lines(&[
            "发票号码: 25347000000143912194",
            "开票日期: 2025年08月14日",
            "*运输服务*客运服务费 1 54.50",
            "价税合计（小写）¥54.50",
        ]);
        assert_eq!(parsed.nights, None);
        assert_eq!(parsed.stay_unit, None);
    }

    #[test]
    fn pending_when_number_missing() {
        let parsed = parse_lines(&[
            "电子发票（普通发票）",
            "开票日期: 2025年08月14日",
            "*住宿服务*住宿费",
            "价税合计（小写） 300.00",
        ]);
        assert_eq!(parsed.status, STATUS_PENDING);
        assert!(parsed.notes.iter().any(|note| note.contains("发票代码")));
    }

    #[test]
    #[ignore]
    fn real_pdf_probe() {
        use crate::pdf::{bind_pdfium, extract_document};
        let dll = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("pdfium")
            .join("bin")
            .join("pdfium.dll");
        let pdfium = bind_pdfium(&dll).expect("pdfium");
        let paths = std::env::var("FAPIAO_TEST_PDFS").expect("FAPIAO_TEST_PDFS");
        for path in paths.split(';') {
            println!("\n========== {path} ==========");
            match extract_document(&pdfium, std::path::Path::new(path)) {
                Ok(extracted) => {
                    for line in &extracted.text.lines {
                        println!(
                            "y={:7.1} x={:7.1} w={:6.1} | {}",
                            line.center_y(),
                            line.left,
                            line.width(),
                            line.text
                        );
                        if line.compact.contains("序号") || line.compact.starts_with('1') {
                            for word in &line.words {
                                println!(
                                    "    word x={:7.1}..{:7.1} y={:6.1} | {}",
                                    word.left,
                                    word.right,
                                    word.center_y(),
                                    word.text
                                );
                            }
                        }
                    }
                    let parsed = parse(&extracted.text);
                    println!("{parsed:#?}");
                }
                Err(error) => println!("ERR {error}"),
            }
        }
    }

    #[test]
    fn code_and_short_number() {
        let parsed = parse_lines(&[
            "发票代码: 011002100311",
            "发票号码: 12345678",
            "开票日期: 2020年01月02日",
            "销售方名称：北京某某酒店有限公司",
            "价税合计（小写） ￥106.00",
        ]);
        assert_eq!(parsed.invoice_code.as_deref(), Some("011002100311"));
        assert_eq!(parsed.invoice_number.as_deref(), Some("12345678"));
        assert_eq!(parsed.category, CATEGORY_HOTEL);
        assert_eq!(parsed.seller.as_deref(), Some("北京某某酒店有限公司"));
    }
}

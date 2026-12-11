//! 从行程单表格与铁路客票中提取每一趟行程的明细。

use std::sync::LazyLock;

use chrono::NaiveDate;
use regex::Regex;

use crate::models::{Trip, CATEGORY_FLIGHT, CATEGORY_TRAIN, DOC_ITINERARY};
use crate::text::{DocumentText, TextLine};

static TABLE_TIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{1,2})-(\d{1,2})\s*(\d{1,2}):(\d{2})").expect("table time regex")
});
static RANGE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"行程(?:起止)?日期[:：]?\s*(20\d{2})-(\d{1,2})-(\d{1,2})").expect("range regex")
});
static APPLY_DATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"申请日期[:：]?\s*(20\d{2})-(\d{1,2})-(\d{1,2})").expect("apply date regex")
});
static TRAIN_STATION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([\u{4e00}-\u{9fa5}]{2,12}站)([A-Z]{1,2}\d{1,4})([\u{4e00}-\u{9fa5}]{2,12}站)$")
        .expect("train station regex")
});
static TRAVEL_DATETIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(20\d{2})\s*年\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日\s*(\d{1,2}):(\d{2})")
        .expect("travel datetime regex")
});
static SEAT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{1,2})车(\d{1,3}[A-Z]?)号").expect("seat regex")
});
static SEAT_CLASS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(商务座|优选一等座|一等座|二等座|硬卧|软卧|硬座|无座|高级软卧)").expect("seat class")
});
static TICKET_PRICE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"票价[:：]?\s*[¥￥]?\s*(\d{1,7}(?:\.\d{1,2})?)").expect("ticket price")
});
static FLIGHT_NO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"航班号[:：]?\s*([A-Z]{2}\d{3,4}|\d{3,4})").expect("flight no"));
static DEPART_DATE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"乘机日期[:：]?\s*(20\d{2})[-/.年]\s*(\d{1,2})[-/.月]\s*(\d{1,2})")
        .expect("depart date")
});

const MERGE_COLUMNS: &[&str] = &["城市", "起点", "终点", "出发地", "到达地"];

#[derive(Debug, Clone)]
struct Column {
    name: String,
    left: f32,
    right: f32,
}

pub fn extract(text: &DocumentText, document_type: &str, category: &str) -> Vec<Trip> {
    if document_type == DOC_ITINERARY {
        match category {
            CATEGORY_TRAIN => return railway(text),
            CATEGORY_FLIGHT => return flight(text),
            _ => {}
        }
        let trips = table_trips(text);
        if !trips.is_empty() {
            return trips;
        }
    }

    match category {
        CATEGORY_TRAIN => railway(text),
        CATEGORY_FLIGHT => flight(text),
        _ => Vec::new(),
    }
}

/// 解析行程单中的表格（滴滴、腾讯等打车行程单）。
fn table_trips(text: &DocumentText) -> Vec<Trip> {
    let (year, start_month) = itinerary_year(text).unwrap_or((2026, 1));
    let mut trips = Vec::new();

    for page in &text.pages {
        let Some(header_index) = page
            .lines
            .iter()
            .position(|line| line.compact.contains("序号") && line.compact.contains("终点"))
        else {
            continue;
        };
        let header = &page.lines[header_index];
        let columns = build_columns(header, page.width);
        if columns.len() < 4 {
            continue;
        }
        let header_y = header.center_y();

        let mut current: Option<Vec<String>> = None;
        for line in page.lines.iter().skip(header_index + 1) {
            if line.center_y() >= header_y - 1.0 {
                continue;
            }
            let compact = line.compact.replace('＊', "*");
            if compact.contains("合计") || compact.starts_with("页码") {
                if let Some(cells) = current.take() {
                    if let Some(trip) = finish_row(&cells, &columns, year, start_month) {
                        trips.push(trip);
                    }
                }
                continue;
            }

            let mut cells = vec![String::new(); columns.len()];
            for word in &line.words {
                if let Some(index) = column_of(&columns, word.center_x()) {
                    if !cells[index].is_empty() {
                        cells[index].push(' ');
                    }
                    cells[index].push_str(&word.text);
                }
            }

            let sequence = cells[0].trim().to_string();
            let is_new_row = !sequence.is_empty()
                && sequence
                    .trim_end_matches(['.', '、'])
                    .chars()
                    .all(|ch| ch.is_ascii_digit());

            if is_new_row {
                if let Some(previous) = current.take() {
                    if let Some(trip) = finish_row(&previous, &columns, year, start_month) {
                        trips.push(trip);
                    }
                }
                current = Some(cells);
            } else if let Some(row) = current.as_mut() {
                merge_continuation(row, &cells, &columns);
            }
        }

        if let Some(cells) = current.take() {
            if let Some(trip) = finish_row(&cells, &columns, year, start_month) {
                trips.push(trip);
            }
        }
    }

    trips
}

fn build_columns(header: &TextLine, page_width: f32) -> Vec<Column> {
    let mut words: Vec<(String, f32, f32)> = header
        .words
        .iter()
        .filter(|word| !word.text.trim().is_empty())
        .map(|word| (normalize_header(&word.text), word.left, word.right))
        .collect();
    words.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));

    let mut columns = Vec::with_capacity(words.len());
    for (index, (name, left, right)) in words.iter().enumerate() {
        let boundary_left = if index == 0 {
            0.0
        } else {
            (words[index - 1].2 + *left) / 2.0
        };
        let boundary_right = if index + 1 == words.len() {
            page_width.max(*right + 10.0)
        } else {
            (*right + words[index + 1].1) / 2.0
        };
        columns.push(Column {
            name: name.clone(),
            left: boundary_left,
            right: boundary_right,
        });
    }
    columns
}

fn normalize_header(text: &str) -> String {
    let mut name = String::new();
    for ch in text.chars() {
        if matches!(ch, '[' | '【' | '(' | '（') {
            break;
        }
        if !ch.is_whitespace() {
            name.push(ch);
        }
    }
    name
}

fn column_of(columns: &[Column], x: f32) -> Option<usize> {
    columns
        .iter()
        .position(|column| x >= column.left && x < column.right)
        .or_else(|| {
            columns
                .iter()
                .enumerate()
                .find(|(_, column)| x < column.left)
                .map(|(index, _)| index)
                .or(Some(columns.len() - 1))
        })
}

fn merge_continuation(row: &mut [String], cells: &[String], columns: &[Column]) {
    for (index, cell) in cells.iter().enumerate() {
        let value = cell.trim();
        if value.is_empty() {
            continue;
        }
        let name = columns
            .get(index)
            .map(|column| column.name.as_str())
            .unwrap_or_default();
        if !MERGE_COLUMNS.contains(&name) {
            continue;
        }
        if !row[index].is_empty() {
            row[index].push(' ');
        }
        row[index].push_str(value);
    }
}

fn finish_row(
    cells: &[String],
    columns: &[Column],
    year: i32,
    start_month: u32,
) -> Option<Trip> {
    let value_of = |needle: &str| -> String {
        columns
            .iter()
            .enumerate()
            .find(|(_, column)| column.name.contains(needle))
            .map(|(index, _)| cells[index].trim().to_string())
            .unwrap_or_default()
    };

    let sequence: Option<i64> = cells
        .first()
        .map(|cell| cell.trim().trim_end_matches(['.', '、']).to_string())
        .filter(|cell| !cell.is_empty() && cell.chars().all(|ch| ch.is_ascii_digit()))
        .and_then(|cell| cell.parse().ok());

    let time_cell = value_of("时间");
    let (date, time) = match TABLE_TIME_RE.captures(&time_cell.replace(' ', "")) {
        Some(captures) => {
            let month: u32 = captures[1].parse().ok()?;
            let day: u32 = captures[2].parse().ok()?;
            let hour: u32 = captures[3].parse().ok()?;
            let minute: u32 = captures[4].parse().ok()?;
            (
                compose_date(year, start_month, month, day),
                Some(format!("{hour:02}:{minute:02}")),
            )
        }
        None => (None, None),
    };

    let from = clean_endpoint(&value_of("起点"));
    let to = clean_endpoint(&value_of("终点"));
    let vehicle = {
        let kind = value_of("车型");
        if kind.is_empty() {
            value_of("服务商")
        } else {
            kind
        }
    };
    let distance = value_of("里程").parse::<f64>().ok();
    let amount = value_of("金额").parse::<f64>().ok();

    if from.is_none() && to.is_none() && amount.is_none() {
        return None;
    }

    Some(Trip {
        seq: sequence,
        date,
        time,
        from,
        to,
        vehicle: non_empty(vehicle),
        seat: None,
        distance,
        amount,
    })
}

fn clean_endpoint(value: &str) -> Option<String> {
    let trimmed = value.trim().replace('|', " ");
    let cleaned = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    non_empty(cleaned)
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn compose_date(year: i32, start_month: u32, month: u32, day: u32) -> Option<String> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut resolved_year = year;
    if month < start_month {
        resolved_year += 1;
    }
    NaiveDate::from_ymd_opt(resolved_year, month, day)
        .map(|date| date.format("%Y-%m-%d").to_string())
        .or_else(|| NaiveDate::from_ymd_opt(year, month, day).map(|date| date.format("%Y-%m-%d").to_string()))
}

fn itinerary_year(text: &DocumentText) -> Option<(i32, u32)> {
    for line in &text.lines {
        if let Some(captures) = RANGE_RE.captures(&line.compact) {
            let year: i32 = captures[1].parse().ok()?;
            let month: u32 = captures[2].parse().ok()?;
            return Some((year, month));
        }
    }
    for line in &text.lines {
        if let Some(captures) = APPLY_DATE_RE.captures(&line.compact) {
            let year: i32 = captures[1].parse().ok()?;
            let month: u32 = captures[2].parse().ok()?;
            return Some((year, month));
        }
    }
    None
}

/// 铁路电子客票：一张票通常只对应一趟行程。
fn railway(text: &DocumentText) -> Vec<Trip> {
    let mut trips = Vec::new();

    for (index, line) in text.lines.iter().enumerate() {
        let Some(captures) = TRAIN_STATION_RE.captures(&line.compact) else {
            continue;
        };

        let mut trip = Trip {
            seq: Some(trips.len() as i64 + 1),
            from: Some(captures[1].to_string()),
            to: Some(captures[3].to_string()),
            vehicle: Some(captures[2].to_string()),
            ..Default::default()
        };

        // 乘车时间、车次与座位通常在同一行或相邻行。
        let nearby = text
            .lines
            .iter()
            .skip(index)
            .take(6)
            .chain(text.lines.iter().filter(|candidate| candidate.compact.contains("开")));
        for candidate in nearby {
            if trip.date.is_none() {
                if let Some(found) = TRAVEL_DATETIME_RE.captures(&candidate.compact) {
                    let year: i32 = found[1].parse().unwrap_or(0);
                    let month: u32 = found[2].parse().unwrap_or(0);
                    let day: u32 = found[3].parse().unwrap_or(0);
                    let hour: u32 = found[4].parse().unwrap_or(0);
                    let minute: u32 = found[5].parse().unwrap_or(0);
                    if let Some(date) = NaiveDate::from_ymd_opt(year, month, day) {
                        trip.date = Some(date.format("%Y-%m-%d").to_string());
                        trip.time = Some(format!("{hour:02}:{minute:02}"));
                    }
                }
            }
            if trip.seat.is_none() {
                if let (Some(seat), Some(class)) = (
                    SEAT_RE.captures(&candidate.compact),
                    SEAT_CLASS_RE.captures(&candidate.compact),
                ) {
                    trip.seat = Some(format!("{}车{}号 {}", &seat[1], &seat[2], &class[1]));
                } else if let Some(class) = SEAT_CLASS_RE.captures(&candidate.compact) {
                    trip.seat = Some(class[1].to_string());
                }
            }
            if trip.amount.is_none() {
                if let Some(price) = TICKET_PRICE_RE.captures(&candidate.compact) {
                    trip.amount = price[1].replace(',', "").parse().ok();
                }
            }
        }

        if trip.date.is_none() {
            // 兜底：整份文档找唯一一个“年月日 时:分 开”。
            for candidate in &text.lines {
                if let Some(found) = TRAVEL_DATETIME_RE.captures(&candidate.compact) {
                    let year: i32 = found[1].parse().unwrap_or(0);
                    let month: u32 = found[2].parse().unwrap_or(0);
                    let day: u32 = found[3].parse().unwrap_or(0);
                    if let Some(date) = NaiveDate::from_ymd_opt(year, month, day) {
                        trip.date = Some(date.format("%Y-%m-%d").to_string());
                        trip.time = Some(format!(
                            "{:02}:{:02}",
                            found[4].parse::<u32>().unwrap_or(0),
                            found[5].parse::<u32>().unwrap_or(0)
                        ));
                        break;
                    }
                }
            }
        }

        trips.push(trip);
    }

    trips
}

/// 航空运输电子客票行程单。
fn flight(text: &DocumentText) -> Vec<Trip> {
    let mut flight_number = None;
    let mut date = None;
    let mut from = None;
    let mut to = None;
    let mut amount = None;

    for line in &text.lines {
        let compact = &line.compact;
        if flight_number.is_none() {
            if let Some(found) = FLIGHT_NO_RE.captures(compact) {
                flight_number = Some(found[1].to_string());
            }
        }
        if date.is_none() {
            if let Some(found) = DEPART_DATE_RE.captures(compact) {
                let year: i32 = found[1].parse().unwrap_or(0);
                let month: u32 = found[2].parse().unwrap_or(0);
                let day: u32 = found[3].parse().unwrap_or(0);
                date = NaiveDate::from_ymd_opt(year, month, day)
                    .map(|value| value.format("%Y-%m-%d").to_string());
            }
        }
        if from.is_none() {
            if let Some((_, value)) = compact.split_once("出发地") {
                from = clean_endpoint(value.trim_start_matches([':', '：', ' ']));
            }
        }
        if to.is_none() {
            if let Some((_, value)) = compact.split_once("到达地") {
                to = clean_endpoint(value.trim_start_matches([':', '：', ' ']));
            }
        }
        if amount.is_none() {
            if let Some((_, value)) = compact.split_once("票价") {
                let digits: String = value
                    .chars()
                    .skip_while(|ch| !ch.is_ascii_digit())
                    .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
                    .collect();
                amount = digits.parse::<f64>().ok();
            }
        }
    }

    if flight_number.is_none() && date.is_none() && from.is_none() && to.is_none() {
        return Vec::new();
    }

    vec![Trip {
        seq: Some(1),
        date,
        time: None,
        from,
        to,
        vehicle: flight_number,
        seat: None,
        distance: None,
        amount,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CATEGORY_TAXI, DOC_INVOICE};
    use crate::text::DocumentText;

    #[test]
    fn railway_ticket_becomes_one_trip() {
        let text = DocumentText::from_lines(&[
            "电子发票（全国统铁一发路票监电制章子客票）",
            "发票号码:26349119423008607217 安徽省税务局 开票日期:2026年12月11日",
            "合肥南站 G87 延平站",
            "HefeiNan Yanping",
            "2026年11月22日 10:59开 03车01B号 二等座",
            "票价:￥307.00",
            "购买方名称:合肥耀安科技有限公司",
        ]);

        let trips = extract(&text, DOC_INVOICE, CATEGORY_TRAIN);
        assert_eq!(trips.len(), 1);
        let trip = &trips[0];
        assert_eq!(trip.vehicle.as_deref(), Some("G87"));
        assert_eq!(trip.from.as_deref(), Some("合肥南站"));
        assert_eq!(trip.to.as_deref(), Some("延平站"));
        assert_eq!(trip.date.as_deref(), Some("2026-11-22"));
        assert_eq!(trip.time.as_deref(), Some("10:59"));
        assert_eq!(trip.amount, Some(307.0));
        assert_eq!(trip.seat.as_deref(), Some("03车01B号 二等座"));
    }

    #[test]
    fn no_trips_for_plain_invoice() {
        let text = DocumentText::from_lines(&[
            "电子发票（普通发票）",
            "发票号码:25347000000143912194",
            "价税合计（小写）¥54.50",
        ]);
        assert!(extract(&text, DOC_INVOICE, CATEGORY_TAXI).is_empty());
        assert!(extract(&text, DOC_ITINERARY, CATEGORY_TAXI).is_empty());
    }

    #[test]
    fn composes_cross_year_dates() {
        assert_eq!(
            compose_date(2026, 12, 1, 5).as_deref(),
            Some("2027-01-05")
        );
        assert_eq!(
            compose_date(2026, 10, 12, 10).as_deref(),
            Some("2026-12-10")
        );
    }

    #[test]
    fn column_boundaries_split_row_cells() {
        let header = TextLine {
            words: vec![
                word("序号", 26.0, 41.0),
                word("车型", 53.5, 68.5),
                word("上车时间", 87.3, 117.3),
                word("城市", 136.1, 151.1),
                word("起点", 224.2, 239.2),
                word("终点", 367.2, 382.2),
                word("里程[公里]", 450.8, 485.8),
                word("金额[元]", 495.8, 523.3),
            ],
            compact: "序号车型上车时间城市起点终点里程公里金额元".to_string(),
            text: String::new(),
            left: 26.0,
            right: 523.3,
            bottom: 496.8,
            top: 506.8,
        };

        let columns = build_columns(&header, 595.0);
        assert_eq!(columns.len(), 8);
        assert_eq!(columns[6].name, "里程");
        assert_eq!(columns[7].name, "金额");

        assert_eq!(column_of(&columns, 33.0), Some(0), "序号");
        assert_eq!(column_of(&columns, 60.0), Some(1), "车型");
        assert_eq!(column_of(&columns, 103.0), Some(2), "上车时间");
        assert_eq!(column_of(&columns, 143.0), Some(3), "城市");
        assert_eq!(column_of(&columns, 230.0), Some(4), "起点");
        assert_eq!(column_of(&columns, 375.0), Some(5), "终点");
        assert_eq!(column_of(&columns, 468.0), Some(6), "里程");
        assert_eq!(column_of(&columns, 509.0), Some(7), "金额");
    }

    fn word(text: &str, left: f32, right: f32) -> crate::text::TextWord {
        crate::text::TextWord {
            text: text.to_string(),
            left,
            right,
            bottom: 496.8,
            top: 506.8,
        }
    }

    #[test]
    fn merges_wrapped_address_lines() {
        let header = TextLine {
            words: vec![
                word("序号", 26.0, 41.0),
                word("车型", 53.5, 68.5),
                word("上车时间", 87.3, 117.3),
                word("城市", 136.1, 151.1),
                word("起点", 224.2, 239.2),
                word("终点", 367.2, 382.2),
                word("金额[元]", 495.8, 523.3),
            ],
            compact: String::new(),
            text: String::new(),
            left: 26.0,
            right: 523.3,
            bottom: 496.8,
            top: 506.8,
        };
        let columns = build_columns(&header, 595.0);
        let mut row = vec![String::new(); columns.len()];
        let mut continuation = vec![String::new(); columns.len()];
        continuation[4] = "肯德基车速取餐点(金领谷".to_string();
        continuation[5] = "上海市徐汇区梅陇幼儿园(梅".to_string();
        continuation[2] = "周四".to_string();

        merge_continuation(&mut row, &continuation, &columns);
        assert_eq!(row[4], "肯德基车速取餐点(金领谷");
        assert_eq!(row[5], "上海市徐汇区梅陇幼儿园(梅");
        assert_eq!(row[2], "", "时间列不应被备注行污染");
    }
}

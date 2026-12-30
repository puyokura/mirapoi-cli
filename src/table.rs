use serde_json::Value;
use unicode_width::UnicodeWidthStr;

/// Renders tabular output with accurate CJK display width and ZERO truncation.
pub fn render_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let col_count = headers.len();
    let mut widths: Vec<usize> = headers.iter().map(|h| display_width(h)).collect();

    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < col_count {
                let sanitized = sanitize_cell(cell);
                let w = display_width(&sanitized);
                if w > widths[i] {
                    widths[i] = w;
                }
            }
        }
    }

    let mut out = String::new();
    // Header line
    for (i, h) in headers.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        out.push_str(&pad_right(h, widths[i]));
    }
    out.push('\n');

    // Separator line
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        for _ in 0..*w {
            out.push('-');
        }
    }
    out.push('\n');

    // Body lines (never truncated)
    for row in rows {
        for (i, width) in widths.iter().enumerate() {
            if i > 0 {
                out.push_str("  ");
            }
            let raw = row.get(i).map(String::as_str).unwrap_or("");
            let cell = sanitize_cell(raw);
            out.push_str(&pad_right(&cell, *width));
        }
        out.push('\n');
    }

    out
}

pub fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

fn sanitize_cell(s: &str) -> String {
    s.replace("\r\n", " ").replace(['\n', '\r'], " ")
}

fn pad_right(s: &str, target_width: usize) -> String {
    let w = display_width(s);
    if w >= target_width {
        s.to_string()
    } else {
        let mut out = String::with_capacity(s.len() + (target_width - w));
        out.push_str(s);
        for _ in 0..(target_width - w) {
            out.push(' ');
        }
        out
    }
}

pub fn format_value_as_table(view: &str, val: &Value) -> String {
    match view {
        "questions" | "featured-questions" => {
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                let headers = &[
                    "ID",
                    "カテゴリ",
                    "サブカテゴリ",
                    "状態",
                    "締切",
                    "予想数",
                    "タイトル",
                ];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        vec![
                            str_field(item, "id"),
                            str_field(item, "category"),
                            str_field(item, "subcategory"),
                            str_field(item, "status"),
                            str_field(item, "closesAt"),
                            first_field(item, &["predictionCount", "participants"]),
                            str_field(item, "title"),
                        ]
                    })
                    .collect();
                let mut out = render_table(headers, &rows);
                if let Some(cur) = val.get("nextCursor").and_then(Value::as_str) {
                    out.push_str(&format!("\nnextCursor: {cur}\n"));
                }
                return out;
            }
        }
        "gifts" => {
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                let headers = &["ID", "ギフト名", "必要コイン", "額面(円)"];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        vec![
                            str_field(item, "id"),
                            str_field(item, "name"),
                            first_field(item, &["coinCost", "pointCost"]),
                            str_field(item, "faceValueYen"),
                        ]
                    })
                    .collect();
                return render_table(headers, &rows);
            }
        }
        "predictions" => {
            if let Some(items) = val.get("predictions").and_then(Value::as_array) {
                let headers = &[
                    "ID",
                    "お題ID",
                    "状態",
                    "受取",
                    "予想pt",
                    "配当",
                    "結果",
                    "タイトル",
                ];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        vec![
                            first_field(item, &["predictionId", "id"]),
                            str_field(item, "questionId"),
                            str_field(item, "status"),
                            str_field(item, "claimStatus"),
                            first_field(item, &["amount", "stake"]),
                            str_field(item, "payout"),
                            str_field(item, "outcomeLabel"),
                            first_field(item, &["title", "questionTitle"]),
                        ]
                    })
                    .collect();
                return render_table(headers, &rows);
            }
        }
        "history" => {
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                let headers = &["日時", "種別", "通貨", "増減", "詳細"];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        let detail = item
                            .get("description")
                            .filter(|v| !v.is_null())
                            .map(compact_val)
                            .unwrap_or_else(|| str_field(item, "id"));
                        vec![
                            str_field(item, "createdAt"),
                            str_field(item, "kind"),
                            str_field(item, "currency"),
                            str_field(item, "amount"),
                            detail,
                        ]
                    })
                    .collect();
                return render_table(headers, &rows);
            }
        }
        "exchanges" | "redemptions" => {
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                let headers = &["ID", "状態", "ギフト名", "消費コイン", "日時"];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        vec![
                            str_field(item, "id"),
                            str_field(item, "status"),
                            first_field(item, &["giftName", "giftItemName"]),
                            first_field(item, &["coinAmount", "coinCost", "pointCost"]),
                            str_field(item, "createdAt"),
                        ]
                    })
                    .collect();
                return render_table(headers, &rows);
            }
        }
        "notifications" => {
            if let Some(items) = val.get("items").and_then(Value::as_array) {
                let headers = &["ID", "種別", "既読", "日時", "タイトル", "本文"];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| {
                        let read_at = match item.get("readAt") {
                            None | Some(Value::Null) => "未読".to_string(),
                            Some(v) => compact_val(v),
                        };
                        vec![
                            str_field(item, "id"),
                            str_field(item, "kind"),
                            read_at,
                            str_field(item, "createdAt"),
                            str_field(item, "title"),
                            str_field(item, "body"),
                        ]
                    })
                    .collect();
                return render_table(headers, &rows);
            }
        }
        "question-history" => {
            if let Some(items) = val.get("points").and_then(Value::as_array) {
                let headers = &["日時", "配分"];
                let rows: Vec<Vec<String>> = items
                    .iter()
                    .map(|item| vec![str_field(item, "at"), first_field(item, &["poolShares"])])
                    .collect();
                return render_table(headers, &rows);
            }
        }
        _ => {}
    }

    // Generic full key-value or array rendering without truncation
    generic_table(val)
}

fn generic_table(val: &Value) -> String {
    match val {
        Value::Object(map) => {
            let mut rows = Vec::new();
            flatten_object("", map, &mut rows);
            render_table(&["項目", "値"], &rows)
        }
        Value::Array(arr) => {
            let rows: Vec<Vec<String>> = arr
                .iter()
                .enumerate()
                .map(|(i, v)| vec![i.to_string(), compact_val(v)])
                .collect();
            render_table(&["#", "値"], &rows)
        }
        other => render_table(&["値"], &[vec![compact_val(other)]]),
    }
}

fn flatten_object(prefix: &str, map: &serde_json::Map<String, Value>, rows: &mut Vec<Vec<String>>) {
    for (k, v) in map {
        let key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Object(sub) if !sub.is_empty() => flatten_object(&key, sub, rows),
            _ => rows.push(vec![key, compact_val(v)]),
        }
    }
}

fn str_field(obj: &Value, key: &str) -> String {
    obj.get(key).map(compact_val).unwrap_or_default()
}

fn first_field(obj: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| obj.get(*key).filter(|v| !v.is_null()).map(compact_val))
        .unwrap_or_default()
}

fn compact_val(v: &Value) -> String {
    match v {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(v).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_width_aligns_columns_and_never_truncates() {
        let long_jp = "とても長い日本語のタイトルが省略されずにそのまま全文字表示されることを確認するテスト文字列";
        let rendered = render_table(
            &["ID", "タイトル"],
            &[
                vec!["1".to_string(), "短い".to_string()],
                vec!["2".to_string(), long_jp.to_string()],
            ],
        );
        assert!(rendered.contains(long_jp));
        assert!(!rendered.contains("..."));
        assert!(!rendered.contains('…'));

        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(lines.len(), 4);
        let w0 = display_width(lines[0]);
        let w1 = display_width(lines[1]);
        let w2 = display_width(lines[2]);
        let w3 = display_width(lines[3]);
        assert_eq!(w0, w1);
        assert_eq!(w1, w2);
        assert_eq!(w2, w3);
    }
}

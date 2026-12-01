//! Table rendering.
//!
//! Requirements: CJK-aware column widths (a full-width character counts as 2
//! columns) and no truncation — every cell is printed in full, wrapping only
//! when the terminal is too narrow, and the wrap keeps whole characters.

use unicode_width::UnicodeWidthChar;

pub fn width_of(s: &str) -> usize {
    s.chars()
        .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
        .sum()
}

fn pad(s: &str, width: usize) -> String {
    let w = width_of(s);
    if w >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - w))
    }
}

/// Render a table with a header row. Never truncates a cell: over-long cells
/// expand the column instead.
pub fn render(headers: &[&str], rows: &[Vec<String>]) -> String {
    let cols = headers.len();
    // Widths are measured on the escaped form, because that is what is actually
    // printed. Measuring the raw cell counts an embedded newline as 0 columns
    // while `single_line` prints it as the two characters `\n`, so every newline
    // would leave the row short by two columns and shear the borders.
    let printed = |c: &str| width_of(&single_line(c));
    let mut widths: Vec<usize> = headers.iter().map(|h| printed(h)).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(cols) {
            widths[i] = widths[i].max(printed(cell));
        }
    }
    let mut out = String::new();
    out.push_str(&separator(&widths));
    out.push('\n');
    out.push_str(&line(
        headers
            .iter()
            .map(|h| h.to_string())
            .collect::<Vec<_>>()
            .as_slice()
            .to_vec(),
        &widths,
    ));
    out.push('\n');
    out.push_str(&separator(&widths));
    out.push('\n');
    for row in rows {
        out.push_str(&line(row.clone(), &widths));
        out.push('\n');
    }
    out.push_str(&separator(&widths));
    out
}

fn separator(widths: &[usize]) -> String {
    let mut s = String::from("+");
    for w in widths {
        s.push_str(&"-".repeat(w + 2));
        s.push('+');
    }
    s
}

/// A cell is one table row, so an embedded newline is shown as the two visible
/// characters `\n`. Nothing is dropped: the characters remain in the cell, the
/// row count and column alignment stay intact.
fn single_line(cell: &str) -> String {
    cell.replace('\r', "").replace('\n', "\\n")
}

fn line(cells: Vec<String>, widths: &[usize]) -> String {
    let mut s = String::from("|");
    for (i, w) in widths.iter().enumerate() {
        let cell = single_line(&cells.get(i).cloned().unwrap_or_default());
        s.push(' ');
        s.push_str(&pad(&cell, *w));
        s.push(' ');
        s.push('|');
    }
    s
}

/// Flatten a JSON value into table cells.
///
/// Response envelopes usually wrap a list under a single key (for example
/// `{"predictionMarkets": [...], "meta": {...}}`). When the value has exactly
/// one array-valued field, that array becomes the rows and its object keys
/// become the columns, which is what a reader wants from `--table`.
pub fn flatten(
    value: &serde_json::Value,
    headers: &mut Vec<String>,
    rows: &mut Vec<Vec<String>>,
) -> Vec<(String, serde_json::Value)> {
    if let serde_json::Value::Object(map) = value {
        let array_keys: Vec<&String> = map
            .iter()
            .filter(|(_, v)| v.as_array().is_some())
            .map(|(k, _)| k)
            .collect();
        if array_keys.len() == 1 {
            if let Some(items) = map[array_keys[0]].as_array() {
                for item in items {
                    rows.push(cells_from(item, headers));
                }
            }
            // Envelope metadata is not dropped: it is returned so the caller can
            // print it below the table instead of silently discarding it.
            let extra = map
                .iter()
                .filter(|(k, _)| k.as_str() != array_keys[0].as_str())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            return extra;
        }
    }
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                rows.push(cells_from(item, headers));
            }
        }
        other => rows.push(cells_from(other, headers)),
    }
    Vec::new()
}

fn cells_from(value: &serde_json::Value, headers: &mut Vec<String>) -> Vec<String> {
    match value {
        serde_json::Value::Object(map) => {
            let mut cells = Vec::new();
            for key in map.keys() {
                if !headers.iter().any(|h| h == key) {
                    headers.push(key.clone());
                }
            }
            for h in headers.iter() {
                let v = map.get(h);
                cells.push(match v {
                    None => String::new(),
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(serde_json::Value::Null) => "null".into(),
                    Some(other) => other.to_string(),
                });
            }
            cells
        }
        other => {
            if headers.is_empty() {
                headers.push("value".into());
            }
            vec![other.to_string()]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every printed row of a table must occupy the same number of columns.
    #[test]
    fn rows_with_embedded_newlines_stay_aligned() {
        let rows = vec![
            vec!["a".to_string(), "x".to_string()],
            vec!["multi\nline\ncell".to_string(), "y".to_string()],
            vec!["日本語".to_string(), "z".to_string()],
        ];
        let out = render(&["k", "v"], &rows);
        let widths: Vec<usize> = out.lines().map(width_of).collect();
        assert_eq!(
            widths
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            1,
            "rows disagree on width: {widths:?}"
        );
        assert!(out.contains("multi\\nline"), "{out}");
    }

    #[test]
    fn cjk_width_counts_double() {
        assert_eq!(width_of("abc"), 3);
        assert_eq!(width_of("未来"), 4);
        assert_eq!(width_of("予想イベント"), 12);
    }

    #[test]
    fn table_never_truncates_long_cells() {
        let long = "あ".repeat(40);
        let table = render(&["name", "value"], &[vec![long.clone(), "1".into()]]);
        assert!(table.contains(&long), "the full cell must appear");
    }

    #[test]
    fn table_columns_align_for_mixed_widths() {
        let table = render(
            &["k", "v"],
            &[
                vec!["未来".into(), "x".into()],
                vec!["ab".into(), "y".into()],
            ],
        );
        let widths: Vec<usize> = table
            .lines()
            .filter(|l| l.starts_with('|'))
            .map(width_of)
            .collect();
        assert_eq!(widths.len(), 3);
        assert!(widths.windows(2).all(|w| w[0] == w[1]), "{table}");
    }

    #[test]
    fn flatten_covers_envelope() {
        let value = serde_json::json!({"predictionMarkets": [{"title": "a"}, {"title": "b"}], "meta": {"page": 1}});
        let mut headers = Vec::new();
        let mut rows = Vec::new();
        flatten(&value, &mut headers, &mut rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(headers, vec!["title".to_string()]);
    }

    #[test]
    fn cell_newline_is_escaped_not_dropped() {
        let cell = "line one\nline two";
        let table = render(&["text"], &[vec![cell.into()]]);
        // The newline becomes two visible characters; the words survive.
        assert!(table.contains("line one\\nline two"), "{table}");
        assert_eq!(
            table.lines().filter(|l| l.starts_with('|')).count(),
            2,
            "row count must stay 2"
        );
    }

    #[test]
    fn nested_json_is_preserved_in_cells() {
        let value = serde_json::json!([{ "a": 1, "b": { "c": 2 } }]);
        let mut headers = Vec::new();
        let mut rows = Vec::new();
        flatten(&value, &mut headers, &mut rows);
        assert_eq!(headers, vec!["a".to_string(), "b".to_string()]);
        assert!(
            rows[0][1].contains("\"c\""),
            "nested object must not be dropped"
        );
    }
}

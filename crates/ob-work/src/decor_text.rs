//! What a decorator's printed rows go through before they are kept: `cleanText` and `rowsOf` (`src/decorators.ts`), the column widths of
//! `src/term.ts`, and `JSON.stringify`'s number and key order, so a record is the bytes TypeScript wrote.

use serde_json::{Map, Value};

/// The longest error kept in a record (`MAX_ERROR_COLS`).
pub(crate) const MAX_ERROR_COLS: usize = 200;
/// Badges a row keeps, and the longest badge text.
const MAX_BADGES: usize = 4;
const MAX_BADGE_COLS: usize = 32;
/// The longest group name.
const MAX_GROUP_COLS: usize = 24;
/// Fields a row keeps, the longest field name and the longest field value.
const MAX_FIELDS: usize = 3;
const MAX_FIELD_NAME_COLS: usize = 12;
const MAX_FIELD_COLS: usize = 16;
/// The colours a badge may name (`COLORS` in `src/term.ts`).
const COLORS: [&str; 7] = ["red", "green", "yellow", "blue", "purple", "cyan", "grey"];

/// JavaScript's `\s`, which is also what `trim` strips.
const fn is_js_space(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// JavaScript's `trim`.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

/// A C0 or C1 control character or DEL (`stripControl`).
fn is_control(ch: char) -> bool {
    matches!(u32::from(ch), 0..=0x1f | 0x7f..=0x9f)
}

/// Columns one code point takes: 2 for emoji, 0 for variation selectors and joiners, 1 for private use and the rest.
fn char_width(ch: char) -> usize {
    let cp = u32::from(ch);

    if cp == 0xfe0f || cp == 0x200d {
        0
    } else if (0xe000..=0xf8ff).contains(&cp) || cp >= 0xf0000 {
        1
    } else if cp >= 0x1f000
        || matches!(
            cp,
            0x231b | 0x23f3 | 0x2705 | 0x2753 | 0x274c | 0x26aa | 0x26ab
        )
    {
        2
    } else {
        1
    }
}

fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// `text` cut to `cols` columns ending in an ellipsis, padded to exactly `cols` (`fit` past its width).
fn cut(text: &str, cols: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;

    for ch in text.chars() {
        let width = char_width(ch);

        if used.saturating_add(width) > cols.saturating_sub(1) {
            break;
        }
        out.push(ch);
        used = used.saturating_add(width);
    }
    out.push('…');
    out.push_str(&" ".repeat(cols.saturating_sub(1).saturating_sub(used)));

    out
}

/// `text` on one line, without control characters, cut to `cols` columns; "" when nothing is left.
pub(crate) fn clean_text(text: &str, cols: usize) -> String {
    let mut spaced = String::new();
    let mut after_space = false;

    for ch in text.chars() {
        if is_js_space(ch) {
            if !after_space {
                spaced.push(' ');
            }
            after_space = true;
        } else {
            spaced.push(ch);
            after_space = false;
        }
    }
    let stripped: String = spaced.chars().filter(|ch| !is_control(*ch)).collect();
    let one = js_trim(&stripped);

    if text_width(one) <= cols {
        one.to_owned()
    } else {
        cut(one, cols).trim_end_matches(is_js_space).to_owned()
    }
}

/// The key as an array index (`"0"` up to `"4294967294"`, no sign and no leading zero), which JavaScript lists first, ascending.
fn array_index(key: &str) -> Option<u32> {
    let plain =
        key.bytes().all(|byte| byte.is_ascii_digit()) && (key == "0" || !key.starts_with('0'));
    let num: u32 = key.parse().ok().filter(|_| plain)?;

    (num != u32::MAX).then_some(num)
}

/// An object's entries in the order JavaScript lists them: array-index keys ascending, then the rest as they came.
pub(crate) fn js_entries(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut indexed: Vec<(u32, (&String, &Value))> = Vec::new();
    let mut named: Vec<(&String, &Value)> = Vec::new();

    for (key, value) in map {
        match array_index(key) {
            Some(num) => indexed.push((num, (key, value))),
            None => named.push((key, value)),
        }
    }
    indexed.sort_by_key(|(num, _)| *num);

    indexed
        .into_iter()
        .map(|(_, pair)| pair)
        .chain(named)
        .collect()
}

/// A number as JavaScript prints it: no `.0`, no sign on zero, an exponent only past 1e21 and under 1e-6.
pub(crate) fn js_number(num: f64) -> String {
    if num == 0.0 {
        return "0".to_owned();
    }

    if num.abs() >= 1e21 || num.abs() < 1e-6 {
        let text = format!("{num:e}");

        return match text.split_once('e') {
            Some((mantissa, power)) if !power.starts_with('-') => format!("{mantissa}e+{power}"),
            _ => text,
        };
    }

    num.to_string()
}

fn write_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(num) => {
            out.push_str(&num.as_f64().map_or_else(|| "null".to_owned(), js_number));
        }
        Value::String(text) => out.push_str(&serde_json::to_string(text).unwrap_or_default()),
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (at, (key, item)) in js_entries(map).into_iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                write_json(item, out);
            }
            out.push('}');
        }
    }
}

/// `JSON.stringify(value)`.
pub(crate) fn js_json(value: &Value) -> String {
    let mut out = String::new();

    write_json(value, &mut out);

    out
}

fn badges_of(raw: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(items)) = raw else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let item = item.as_object()?;
            let text = clean_text(item.get("text")?.as_str()?, MAX_BADGE_COLS);

            if text.is_empty() {
                return None;
            }
            let mut badge = Map::new();

            badge.insert("text".to_owned(), Value::String(text));

            if let Some(color) = item
                .get("color")
                .and_then(Value::as_str)
                .filter(|color| COLORS.contains(color))
            {
                badge.insert("color".to_owned(), Value::String(color.to_owned()));
            }

            Some(Value::Object(badge))
        })
        .collect()
}

/// A row's fields: names and values cleaned and cut, a number written as text, the first `MAX_FIELDS` kept.
fn fields_of(raw: Option<&Value>) -> Map<String, Value> {
    let mut fields = Map::new();
    let Some(Value::Object(map)) = raw else {
        return fields;
    };

    for (raw_name, value) in js_entries(map) {
        if fields.len() >= MAX_FIELDS {
            break;
        }
        let shown = match value {
            Value::String(text) => text.clone(),
            Value::Number(num) => num.as_f64().map_or_else(String::new, js_number),
            Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => continue,
        };
        let name = clean_text(raw_name, MAX_FIELD_NAME_COLS);
        let text = clean_text(&shown, MAX_FIELD_COLS);

        if !name.is_empty() && !text.is_empty() && !fields.contains_key(&name) {
            fields.insert(name, Value::String(text));
        }
    }

    fields
}

/// One row, keeping what is valid; None when nothing is.
fn row_of(raw: &Value) -> Option<Value> {
    let raw = raw.as_object()?;
    let mut row = Map::new();
    let badges: Vec<Value> = badges_of(raw.get("badges"))
        .into_iter()
        .take(MAX_BADGES)
        .collect();

    if !badges.is_empty() {
        row.insert("badges".to_owned(), Value::Array(badges));
    }

    if let Some(sort) = raw.get("sort").filter(|sort| sort.is_number()) {
        row.insert("sort".to_owned(), sort.clone());
    }
    let group = raw
        .get("group")
        .and_then(Value::as_str)
        .map(|group| clean_text(group, MAX_GROUP_COLS));

    if let Some(group) = group.filter(|group| !group.is_empty()) {
        row.insert("group".to_owned(), Value::String(group));
    }
    let fields = fields_of(raw.get("fields"));

    if !fields.is_empty() {
        row.insert("fields".to_owned(), Value::Object(fields));
    }

    (!row.is_empty()).then_some(Value::Object(row))
}

/// `rows` (row key to row) keeping each valid row.
pub(crate) fn rows_of(rows: &Map<String, Value>) -> Map<String, Value> {
    js_entries(rows)
        .into_iter()
        .filter_map(|(name, raw)| row_of(raw).map(|row| (name.clone(), row)))
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::spaces_collapse("  a \n\t b  ", 10, "a b")]
    #[case::controls_go("a\u{1b}[31mb\u{85}c\u{7f}", 10, "a[31mbc")]
    #[case::nbsp_and_em_space_are_spaces("a\u{a0}\u{2003}b", 10, "a b")]
    #[case::spaces_a_control_left_stay("a \u{85} b", 10, "a  b")]
    #[case::cut_ends_in_an_ellipsis("abcdefghij", 5, "abcd…")]
    #[case::exactly_fits("abcde", 5, "abcde")]
    #[case::wide_chars_cut_by_columns("\u{2705}\u{2705}\u{2705}", 4, "\u{2705}…")]
    #[case::zero_width_joiners_are_free(
        "\u{1f44d}\u{200d}\u{1f3fd}\u{fe0f}",
        4,
        "\u{1f44d}\u{200d}\u{1f3fd}\u{fe0f}"
    )]
    #[case::private_use_is_one_column("\u{e000}\u{f8ff}", 2, "\u{e000}\u{f8ff}")]
    #[case::padding_after_a_cut_goes("ab\u{2705}c", 4, "ab…")]
    #[case::only_controls("\u{7}\u{1b}", 4, "")]
    fn clean_text_is_cleantext(#[case] text: &str, #[case] cols: usize, #[case] want: &str) {
        assert_eq!(clean_text(text, cols), want);
    }

    #[rstest]
    #[case::integers(json!(12), "12")]
    #[case::float_integer(json!(1.0), "1")]
    #[case::negative_zero(json!(-0.0), "0")]
    #[case::fraction(json!(2.5), "2.5")]
    #[case::large(json!(1e21), "1e+21")]
    #[case::just_under_large(json!(1e20), "100000000000000000000")]
    #[case::small(json!(1e-7), "1e-7")]
    #[case::mantissa(json!(-1.5e-9), "-1.5e-9")]
    #[case::beyond_53_bits(json!(12_345_678_901_234_567_890_u64), "12345678901234567000")]
    fn numbers_print_as_javascript_prints_them(#[case] value: Value, #[case] want: &str) {
        assert_eq!(js_json(&value), want);
    }

    #[test]
    fn index_keys_come_first_ascending_and_the_rest_keep_their_order() {
        let value: Value = serde_json::from_str(
            r#"{"b":1,"10":2,"a":3,"9":4,"01":5,"-1":6,"4294967295":7,"4294967294":8}"#,
        )
        .unwrap_or_default();

        assert_eq!(
            js_json(&value),
            r#"{"9":4,"10":2,"4294967294":8,"b":1,"a":3,"01":5,"-1":6,"4294967295":7}"#
        );
    }

    #[test]
    fn rows_keep_what_is_valid_and_drop_the_rest() {
        let raw = json!({
            "w": {
                "badges": [{"text": " hi ", "color": "red"}, {"text": "x", "color": "mauve"}, {"text": " "}, {"text": 7}, "no", {"text": "c"}, {"text": "d"}, {"text": "e"}],
                "sort": 2.5,
                "group": "  g ",
                "fields": {"a": "v", "b": true, "c": 1.5, "d": "w", "e": "dropped", "a ": "again"}
            },
            "blank": {"badges": [], "group": " ", "fields": {"": "x"}},
            "nope": 1,
            "list": [1]
        });
        let want = json!({
            "w": {
                "badges": [{"text": "hi", "color": "red"}, {"text": "x"}, {"text": "c"}, {"text": "d"}],
                "sort": 2.5,
                "group": "g",
                "fields": {"a": "v", "c": "1.5", "d": "w"}
            }
        });

        let none = Map::new();

        assert_eq!(
            Value::Object(rows_of(raw.as_object().unwrap_or(&none))),
            want
        );
    }
}

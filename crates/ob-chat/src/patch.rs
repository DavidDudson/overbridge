//! The patch of an edit tool's response, rebuilt from its `structuredPatch`.

use serde_json::Value;

fn field<'json>(value: &'json Value, key: &str) -> Option<&'json str> {
    value.get(key)?.as_str()
}

fn count(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

/// `None` when not well formed.
fn hunk_text(hunk: &Value) -> Option<Vec<String>> {
    let lines = hunk.get("lines")?.as_array()?;
    let header = format!(
        "@@ -{},{} +{},{} @@",
        count(hunk, "oldStart")?,
        count(hunk, "oldLines")?,
        count(hunk, "newStart")?,
        count(hunk, "newLines")?
    );
    let mut out = vec![header];
    out.extend(lines.iter().filter_map(Value::as_str).map(str::to_owned));

    Some(out)
}

/// A created file has no hunks: its whole content is the change.
fn created_text(content: Option<&str>) -> Vec<String> {
    let Some(text) = content.filter(|text| !text.is_empty()) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect();
    let mut out = vec![format!("@@ -0,0 +1,{} @@", lines.len())];
    out.extend(lines.iter().map(|line| format!("+{line}")));

    out
}

/// The hunks of an edit's response as unified diff lines; a `created` file is its whole content.
#[must_use]
pub fn patch_body(response: &Value, created: bool) -> Vec<String> {
    let hunks = response
        .get("structuredPatch")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let body: Vec<String> = hunks.iter().filter_map(hunk_text).flatten().collect();
    if body.is_empty() && created {
        return created_text(field(response, "content"));
    }

    body
}

/// Lines an edit's response added and removed. `None` for any other response.
pub(crate) fn changed_lines(response: &Value) -> Option<(u32, u32)> {
    response.get("structuredPatch")?.as_array()?;
    let lines = patch_body(response, field(response, "type") == Some("create"));
    let count = |sign| {
        let found = lines.iter().filter(|line| line.starts_with(sign)).count();

        u32::try_from(found).unwrap_or(u32::MAX)
    };

    (!lines.is_empty()).then(|| (count('+'), count('-')))
}

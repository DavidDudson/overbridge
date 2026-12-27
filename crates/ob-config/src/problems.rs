use crate::js::{
    MAX_SAFE, Obj, def, fmt_num, is_extension_key, is_int, js_keys, stringify, suggest,
};
use serde_json::Value;
use std::ops::RangeInclusive;

pub(crate) struct Problems {
    pub(crate) list: Vec<String>,
    /// Required keys may come from another layer of a merged config.
    pub(crate) partial: bool,
    /// Set when native code could not judge an input (see `ConfigError::Defer`).
    pub(crate) defer: Option<String>,
    /// `ob_channel::next_major`: settings nothing acts on are refused.
    pub(crate) next_major: bool,
}

pub(crate) fn at(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

impl Problems {
    pub(crate) fn new(partial: bool) -> Self {
        Self {
            list: Vec::new(),
            partial,
            defer: None,
            next_major: ob_channel::next_major(),
        }
    }

    pub(crate) fn add(&mut self, path: &str, message: &str) {
        self.list.push(if path.is_empty() {
            message.to_owned()
        } else {
            format!("{path}: {message}")
        });
    }

    pub(crate) fn defer(&mut self, why: &str) {
        self.defer.get_or_insert_with(|| why.to_owned());
    }

    /// Suggests the nearest valid key.
    pub(crate) fn unknown_keys(&mut self, obj: &Obj, allowed: &[&str], path: &str) {
        self.unknown_keys_with(obj, allowed, path, false);
    }

    /// As [`Self::unknown_keys`], but `x-*` keys are left for extensions.
    pub(crate) fn unknown_keys_with(
        &mut self,
        obj: &Obj,
        allowed: &[&str],
        path: &str,
        extensions: bool,
    ) {
        for key in js_keys(obj) {
            let section = path.is_empty() && crate::SECTION_NAMES.contains(&key.as_str());

            if section || allowed.contains(&key.as_str()) || (extensions && is_extension_key(key)) {
                continue;
            }

            let hint = suggest(key, allowed).map_or_else(
                || format!(" (allowed: {})", allowed.join(", ")),
                |handle| format!(", did you mean '{handle}'?"),
            );
            self.add(&at(path, key), &format!("unknown key{hint}"));
        }
    }

    pub(crate) fn string(
        &mut self,
        obj: &Obj,
        key: &str,
        path: &str,
        required: bool,
    ) -> Option<String> {
        let here = at(path, key);

        match obj.get(key) {
            None | Some(Value::Null) => {
                if required && !self.partial {
                    self.add(&here, "required");
                }

                None
            }
            Some(Value::Number(count)) => {
                Some(count.as_f64().map_or_else(|| count.to_string(), fmt_num))
            }
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            Some(_) => {
                self.add(&here, "expected a non-empty string");

                None
            }
        }
    }

    /// `None` when the key is absent.
    pub(crate) fn string_list(&mut self, obj: &Obj, key: &str, path: &str) -> Option<Vec<String>> {
        let here = at(path, key);

        let Value::Array(items) = def(obj, key)? else {
            self.add(&here, "expected a list of strings");

            return None;
        };
        let mut out: Vec<String> = Vec::new();

        for (idx, item) in items.iter().enumerate() {
            match item {
                Value::String(text) if !text.is_empty() => out.push(text.clone()),
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_)
                | Value::String(_) => {
                    self.add(&format!("{here}[{idx}]"), "expected a non-empty string");
                }
            }
        }

        Some(out)
    }

    /// 1 to `max`; `None` when the key is absent.
    pub(crate) fn positive_int(
        &mut self,
        obj: &Obj,
        key: &str,
        path: &str,
        max: Option<f64>,
    ) -> Option<i64> {
        self.whole_number(obj, key, path, 1.0..=max.unwrap_or(MAX_SAFE))
    }

    /// 0 or more; `None` when the key is absent.
    pub(crate) fn whole_int(&mut self, obj: &Obj, key: &str, path: &str) -> Option<i64> {
        self.whole_number(obj, key, path, 0.0..=MAX_SAFE)
    }

    fn whole_number(
        &mut self,
        obj: &Obj,
        key: &str,
        path: &str,
        range: RangeInclusive<f64>,
    ) -> Option<i64> {
        let (min, max) = (*range.start(), *range.end());
        let val = def(obj, key)?;

        if let Some(func) = val
            .as_f64()
            .filter(|func| is_int(*func) && *func >= min && *func <= max)
        {
            return format!("{func:.0}").parse().ok();
        }
        let bound = if max >= MAX_SAFE {
            " up".to_owned()
        } else {
            format!(" to {}", fmt_num(max))
        };
        self.add(
            &at(path, key),
            &format!(
                "expected a whole number from {}{bound} (got {})",
                fmt_num(min),
                stringify(val)
            ),
        );

        None
    }

    pub(crate) fn bool(&mut self, obj: &Obj, key: &str, path: &str) -> Option<bool> {
        let val = def(obj, key)?;

        val.as_bool().or_else(|| {
            self.add(
                &at(path, key),
                &format!("expected true or false (got {})", stringify(val)),
            );

            None
        })
    }

    pub(crate) fn one_of<'a>(
        &mut self,
        value: Option<&str>,
        choices: &[&'a str],
        path: &str,
    ) -> Option<&'a str> {
        let value = value?;

        if let Some(choice) = choices.iter().find(|ch| **ch == value) {
            return Some(choice);
        }

        self.add(
            path,
            &format!("expected one of {} (got \"{value}\")", choices.join(", ")),
        );

        None
    }

    pub(crate) fn finish(self, file: &str) -> Result<(), crate::error::ConfigError> {
        if let Some(why) = self.defer {
            return Err(crate::error::ConfigError::Defer(why));
        }

        if self.list.is_empty() {
            return Ok(());
        }

        let lines = self
            .list
            .iter()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n");

        Err(crate::error::ConfigError::Rejected(format!(
            "{file}:\n{lines}"
        )))
    }

    /// `false` (and a deferral) when native code cannot tell whether JS accepts it.
    pub(crate) fn pattern_ok(&mut self, source: &str) -> bool {
        let ok = crate::js::regex_compiles(source);

        if !ok {
            self.defer(&format!("regular expression /{source}/"));
        }

        ok
    }
}

use crate::js::{Obj, def, put_in};
use crate::problems::Problems;
use serde_json::Value;

const BROWSER_KEYS: &[&str] = &["mode", "idle-close-minutes", "profile"];
const BROWSER_MODES: &[&str] = &["auto", "manual", "off"];
const BROWSER_KEYS_NEXT: &[&str] = &["mode", "profile"];
const BROWSER_MODES_NEXT: &[&str] = &["manual", "off"];
const BROWSER_PROFILES: &[&str] = &["workspace", "repo"];

pub(super) fn browser(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "browser") else {
        return;
    };
    let Value::Object(block) = val else {
        let keys = if pred.next_major {
            BROWSER_KEYS_NEXT
        } else {
            BROWSER_KEYS
        };
        pred.add(
            "browser",
            &format!("expected a mapping with {}", keys.join(", ")),
        );

        return;
    };

    let (keys, modes) = if pred.next_major {
        (BROWSER_KEYS_NEXT, BROWSER_MODES_NEXT)
    } else {
        (BROWSER_KEYS, BROWSER_MODES)
    };
    pred.unknown_keys(block, keys, "browser");
    // YAML 1.1 reads a bare `off` as false.
    let mode = if block.get("mode") == Some(&Value::Bool(false)) {
        Some("off")
    } else {
        let text = pred.string(block, "mode", "browser", false);

        pred.one_of(text.as_deref(), modes, "browser.mode")
    };
    let text = pred.string(block, "profile", "browser", false);
    let profile = pred.one_of(text.as_deref(), BROWSER_PROFILES, "browser.profile");
    let idle = pred.whole_int(block, "idle-close-minutes", "browser");

    if let Some(mode) = mode {
        put_in(config, &["browser", "mode"], mode.into());
    }

    if let Some(profile) = profile {
        put_in(config, &["browser", "profile"], profile.into());
    }

    if let Some(idle) = idle {
        put_in(config, &["browser", "idleCloseMinutes"], idle.into());
    }
}

#[cfg(test)]
mod tests {
    use super::{Problems, browser};
    use serde_json::json;

    #[test]
    fn only_the_next_major_refuses_browser_settings_nothing_reads() {
        let raw = json!({ "browser": { "mode": "auto", "idle-close-minutes": 5 } });

        for (next_major, want) in [(false, 0), (true, 2)] {
            let mut pred = Problems::new(false);
            pred.next_major = next_major;
            browser(
                &mut pred,
                raw.as_object().expect("a mapping"),
                &mut json!({}),
            );

            assert_eq!(pred.list.len(), want, "next_major {next_major}");
        }
    }
}

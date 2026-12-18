//! The `browser` block of a config layer: when the browser panel opens, how long it may sit hidden and whose profile it uses.

use crate::js::{Obj, def, put_in};
use crate::problems::Problems;
use serde_json::Value;

const BROWSER_KEYS: &[&str] = &["mode", "idle-close-minutes", "profile"];
const BROWSER_MODES: &[&str] = &["auto", "manual", "off"];
const BROWSER_PROFILES: &[&str] = &["workspace", "repo"];

pub(super) fn browser(pred: &mut Problems, raw: &Obj, config: &mut Value) {
    let Some(val) = def(raw, "browser") else {
        return;
    };
    let Value::Object(block) = val else {
        pred.add(
            "browser",
            "expected a mapping with mode, idle-close-minutes, profile",
        );

        return;
    };

    pred.unknown_keys(block, BROWSER_KEYS, "browser");
    // YAML 1.1 reads a bare `off` as false
    let mode = if block.get("mode") == Some(&Value::Bool(false)) {
        Some("off")
    } else {
        let text = pred.string(block, "mode", "browser", false);

        pred.one_of(text.as_deref(), BROWSER_MODES, "browser.mode")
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

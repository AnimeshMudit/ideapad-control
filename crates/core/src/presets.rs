//! Presets: named bundles of settings applied together.
//!
//! The built-in ones live here so the daemon, the CLI and the GUI agree on them. Your own are
//! stored by the daemon; everything that comes from a user (names, control ids, values) goes
//! through [`clean_name`] and [`clean_steps`] first.

use crate::control::all_controls;

pub const MAX_NAME_CHARS: usize = 40;
pub const MAX_STEPS: usize = 12;

/// A named set of `(control id, value)` steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub steps: Vec<(String, String)>,
    /// Built-in presets are fixed; yours can be replaced or deleted.
    pub builtin: bool,
}

fn builtin(name: &str, steps: &[(&str, &str)]) -> Preset {
    Preset { name: name.into(), steps: steps.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), builtin: true }
}

pub fn builtins() -> Vec<Preset> {
    vec![
        builtin("Travel / Max runtime", &[("profile", "power-saver"), ("cpu-boost", "off"), ("kbd-backlight", "off")]),
        // Balanced can't be applied while CPU boost is off, so boost is part of this preset.
        builtin("Docked at desk", &[("cpu-boost", "on"), ("profile", "balanced"), ("conservation", "on"), ("charge-type", "long-life")]),
        builtin("Heavy build / Compute", &[("profile", "performance"), ("cpu-boost", "on"), ("charge-type", "fast")]),
    ]
}

/// A name you can show and store: trimmed, 1..=40 characters, no control characters.
pub fn clean_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("a preset needs a name".into());
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(format!("the name is too long (at most {MAX_NAME_CHARS} characters)"));
    }
    if name.chars().any(char::is_control) {
        return Err("the name cannot contain control characters".into());
    }
    Ok(name.to_string())
}

/// Check every step against the real controls and return them with canonical values.
/// Unknown controls, values a control does not accept, repeats and empty or huge lists are errors.
pub fn clean_steps(raw: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    if raw.is_empty() {
        return Err("a preset needs at least one setting".into());
    }
    if raw.len() > MAX_STEPS {
        return Err(format!("too many settings (at most {MAX_STEPS})"));
    }
    let controls = all_controls();
    let mut out: Vec<(String, String)> = Vec::new();
    for (id, value) in raw {
        let id = id.trim();
        let c = controls
            .iter()
            .find(|c| c.id() == id)
            .ok_or_else(|| format!("unknown setting '{id}' (known: {})", controls.iter().map(|c| c.id()).collect::<Vec<_>>().join(", ")))?;
        let canonical = c.parse(value.trim()).map_err(|_| format!("'{value}' is not a value for {id} (allowed: {})", c.allowed().join(", ")))?;
        if out.iter().any(|(i, _)| i == id) {
            return Err(format!("{id} is set twice"));
        }
        out.push((id.to_string(), canonical));
    }
    Ok(out)
}

/// The order to apply steps in. power-profiles-daemon can only leave power-saver while CPU boost
/// is on, so turning boost ON goes first and turning it OFF goes last; everything else keeps its order.
pub fn order_steps<T: AsRef<str>>(steps: &mut [(T, T)]) {
    steps.sort_by_key(|(id, v)| match (id.as_ref(), v.as_ref()) {
        ("cpu-boost", "on") => 0,
        ("cpu-boost", _) => 2,
        _ => 1,
    });
}

/// "Power saver · Boost off · Backlight off": a one-line summary of what a preset does.
pub fn describe(steps: &[(String, String)]) -> String {
    let words = |id: &str, v: &str| -> String {
        match (id, v) {
            ("profile", "power-saver") => "Power saver".into(),
            ("profile", p) => capitalise(p),
            ("cpu-boost", v) => format!("Boost {v}"),
            ("kbd-backlight", v) => format!("Backlight {v}"),
            ("conservation", v) => format!("Conservation {v}"),
            ("charge-type", "long-life") => "Long life charging".into(),
            ("charge-type", "fast") => "Fast charge".into(),
            ("charge-type", "standard") => "Standard charge".into(),
            ("fn-lock", v) => format!("Fn lock {v}"),
            ("usb-charging", v) => format!("USB charging {v}"),
            (id, v) => format!("{id} {v}"),
        }
    };
    steps.iter().map(|(i, v)| words(i, v)).collect::<Vec<_>>().join(" · ")
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The steps that would recreate the machine's current settings: `(id, current value, supported)`
/// for every control, minus the ones this laptop lacks. Conservation is left out when the charge
/// type is there, because on IdeaPads they are the same switch and one entry says it all.
pub fn from_current(controls: &[(String, String, bool)]) -> Vec<(String, String)> {
    let has_charge_type = controls.iter().any(|(id, cur, ok)| id == "charge-type" && *ok && !cur.is_empty());
    controls
        .iter()
        .filter(|(id, cur, ok)| *ok && !cur.is_empty() && !(id == "conservation" && has_charge_type))
        .map(|(id, cur, _)| (id.clone(), cur.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn the_three_builtins_are_what_they_always_were() {
        let b = builtins();
        assert_eq!(b.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Travel / Max runtime", "Docked at desk", "Heavy build / Compute"]);
        assert!(b.iter().all(|p| p.builtin));
    }

    /// Every built-in step must name a real control and a value that control reports back as-is,
    /// because applying skips a step by comparing the control's current value with the preset's text.
    #[test]
    fn builtin_steps_use_each_controls_own_vocabulary() {
        for p in builtins() {
            assert_eq!(clean_steps(&p.steps).unwrap(), p.steps, "{} is not canonical", p.name);
        }
    }

    #[test]
    fn builtins_do_not_set_a_control_twice_and_fit_the_limits() {
        for p in builtins() {
            assert!(p.steps.len() <= MAX_STEPS && clean_name(&p.name).is_ok());
            let mut ids: Vec<_> = p.steps.iter().map(|s| s.0.clone()).collect();
            ids.sort();
            let n = ids.len();
            ids.dedup();
            assert_eq!(n, ids.len(), "{} sets a control twice", p.name);
        }
    }

    fn ids(steps: &[(String, String)]) -> Vec<String> {
        steps.iter().map(|(i, v)| format!("{i}={v}")).collect()
    }

    #[test]
    fn boost_on_goes_first_and_boost_off_goes_last() {
        let mut up = steps(&[("profile", "balanced"), ("cpu-boost", "on"), ("kbd-backlight", "off")]);
        order_steps(&mut up);
        assert_eq!(ids(&up), ["cpu-boost=on", "profile=balanced", "kbd-backlight=off"]);
        let mut down = steps(&[("cpu-boost", "off"), ("kbd-backlight", "off"), ("profile", "power-saver")]);
        order_steps(&mut down);
        assert_eq!(ids(&down), ["kbd-backlight=off", "profile=power-saver", "cpu-boost=off"]);
    }

    #[test]
    fn every_builtin_that_leaves_power_saver_turns_boost_on_first() {
        for p in builtins() {
            if p.steps.iter().any(|(id, v)| id == "profile" && v != "power-saver") {
                let mut s = p.steps.clone();
                order_steps(&mut s);
                assert_eq!(s[0], ("cpu-boost".to_string(), "on".to_string()), "{} must enable boost before changing the profile", p.name);
            }
        }
    }

    #[test]
    fn names_are_trimmed_and_limited() {
        assert_eq!(clean_name("  Gaming  ").unwrap(), "Gaming");
        assert!(clean_name("").is_err() && clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(41)).is_err());
        assert!(clean_name(&"x".repeat(40)).is_ok());
        assert!(clean_name("two\nlines").is_err() && clean_name("tab\there").is_err() && clean_name("bell\u{7}").is_err());
        assert_eq!(clean_name("Café ☕").unwrap(), "Café ☕", "ordinary Unicode is fine");
    }

    #[test]
    fn steps_are_checked_against_the_real_controls() {
        assert_eq!(clean_steps(&steps(&[("profile", " balanced ")])).unwrap(), steps(&[("profile", "balanced")]));
        assert!(clean_steps(&[]).unwrap_err().contains("at least one"));
        assert!(clean_steps(&steps(&[("fan-speed", "max")])).unwrap_err().contains("unknown setting 'fan-speed'"));
        assert!(clean_steps(&steps(&[("profile", "turbo")])).unwrap_err().contains("allowed: power-saver, balanced, performance"));
        assert!(clean_steps(&steps(&[("profile", "balanced"), ("profile", "performance")])).unwrap_err().contains("set twice"));
        let many: Vec<_> = (0..13).map(|_| ("fn-lock".to_string(), "on".to_string())).collect();
        assert!(clean_steps(&many).unwrap_err().contains("too many"));
    }

    #[test]
    fn descriptions_read_naturally() {
        let d = |v: &[(&str, &str)]| describe(&steps(v));
        assert_eq!(d(&[("profile", "power-saver"), ("cpu-boost", "off"), ("kbd-backlight", "off")]), "Power saver · Boost off · Backlight off");
        assert_eq!(d(&[("profile", "performance"), ("cpu-boost", "on"), ("charge-type", "fast")]), "Performance · Boost on · Fast charge");
        assert_eq!(d(&[("conservation", "on"), ("charge-type", "long-life"), ("fn-lock", "on"), ("usb-charging", "off")]), "Conservation on · Long life charging · Fn lock on · USB charging off");
        assert_eq!(d(&[("future", "x")]), "future x");
        assert_eq!(d(&[]), "");
    }

    #[test]
    fn saving_current_settings_skips_missing_controls_and_the_linked_duplicate() {
        let c = |id: &str, v: &str, ok: bool| (id.to_string(), v.to_string(), ok);
        let all = [c("conservation", "off", true), c("profile", "balanced", true), c("charge-type", "fast", true), c("cpu-boost", "on", true), c("kbd-backlight", "", false), c("fn-lock", "", true)];
        assert_eq!(ids(&from_current(&all)), ["profile=balanced", "charge-type=fast", "cpu-boost=on"]);
        let no_charge_type = [c("conservation", "off", true), c("charge-type", "", false)];
        assert_eq!(ids(&from_current(&no_charge_type)), ["conservation=off"], "conservation stays when there is no charge type");
        assert!(from_current(&[]).is_empty());
    }

    #[test]
    fn current_settings_always_make_a_valid_preset() {
        let c = |id: &str, v: &str| (id.to_string(), v.to_string(), true);
        let saved = from_current(&[c("profile", "performance"), c("cpu-boost", "off"), c("charge-type", "fast"), c("usb-charging", "on")]);
        assert_eq!(clean_steps(&saved).unwrap(), saved);
    }
}

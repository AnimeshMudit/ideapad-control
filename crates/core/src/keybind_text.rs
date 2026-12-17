//! Plain-language descriptions of Hyprland binds, for people who do not read code.
//!
//! Hyprland reports a bind as a dispatcher name, an argument, or (for a Lua config) a function
//! and the values it captured. [`crate::keybinds`] digs those out; this module turns the ones it
//! recognises into a sentence ("Go to workspace 3", "Turn the volume up") and says nothing when it
//! does not, so the caller can fall back to the technical text instead of guessing.

/// `(name, value)` pairs a Lua function captured.
pub type Ups = [(String, String)];

fn up<'a>(ups: &'a Ups, name: &str) -> Option<&'a str> {
    ups.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// `camelCase` or `snake_case` as a sentence: "refreshDevices" becomes "Refresh devices".
pub fn humanise(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c == '_' || c == '-' {
            out.push(' ');
        } else if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else if i == 0 {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A shortcut an app (usually the desktop shell) registered with Hyprland.
pub fn global(name: &str) -> String {
    let (app, rest) = name.split_once(':').unwrap_or(("", name));
    if app == "caelestia" {
        let known = match rest {
            "launcher" => "Open the app launcher",
            "session" => "Open the session menu (log out, shut down)",
            "sidebar" => "Show or hide the sidebar",
            "clearNotifs" => "Clear all notifications",
            "showall" => "Show all the shell's panels",
            "lock" => "Lock the screen",
            "mediaToggle" => "Play or pause the music",
            "mediaNext" => "Next track",
            "mediaPrev" => "Previous track",
            "mediaStop" => "Stop the music",
            _ => "",
        };
        if !known.is_empty() {
            return known.to_string();
        }
        return format!("Desktop shell action: {}", humanise(rest).to_lowercase());
    }
    format!("Shortcut handled by an app: {name}")
}

const PROGRAMS: &[(&str, &str)] = &[
    ("kitty", "Open the terminal"),
    ("foot", "Open the terminal"),
    ("alacritty", "Open the terminal"),
    ("wezterm", "Open the terminal"),
    ("konsole", "Open the terminal"),
    ("thunar", "Open the file manager"),
    ("nautilus", "Open the file manager"),
    ("dolphin", "Open the file manager"),
    ("nemo", "Open the file manager"),
    ("pcmanfm", "Open the file manager"),
    ("firefox", "Open the web browser (Firefox)"),
    ("brave", "Open the web browser (Brave)"),
    ("chromium", "Open the web browser (Chromium)"),
    ("google-chrome-stable", "Open the web browser (Chrome)"),
    ("zen-browser", "Open the web browser (Zen)"),
    ("code", "Open the code editor"),
    ("codium", "Open the code editor"),
    ("pwvucontrol", "Open the volume mixer"),
    ("pavucontrol", "Open the volume mixer"),
    ("hyprlock", "Lock the screen"),
    ("loginctl lock-session", "Lock the screen"),
    ("systemctl suspend", "Put the laptop to sleep"),
    ("systemctl poweroff", "Shut down"),
    ("systemctl reboot", "Restart the laptop"),
];

/// What a shell command does, in words, for the common ones; otherwise `Run: <command>`.
pub fn command(cmd: &str) -> String {
    let c = cmd.split_whitespace().collect::<Vec<_>>().join(" ");
    let has = |s: &str| c.contains(s);

    if has("wpctl") || has("pactl") {
        if has("set-volume") {
            return if has("%+") { "Turn the volume up" } else if has("%-") { "Turn the volume down" } else { "Change the volume" }.to_string();
        }
        if has("set-mute") || has("set-sink-mute") || has("set-source-mute") {
            let mic = has("SOURCE") || has("source");
            return format!("Mute or unmute the {}", if mic { "microphone" } else { "speakers" });
        }
    }
    if has("brightnessctl") {
        return if has("+") || has("up") { "Turn the screen brightness up" } else if has("-") || has("down") { "Turn the screen brightness down" } else { "Change the screen brightness" }.to_string();
    }
    if has("playerctl") {
        return if has("play-pause") { "Play or pause the music" } else if has("next") { "Next track" } else if has("previous") { "Previous track" } else if has("stop") { "Stop the music" } else { "Control the music player" }.to_string();
    }
    for (needle, text) in [
        ("caelestia emoji", "Open the emoji picker"),
        ("caelestia clipboard", "Open the clipboard history"),
        ("caelestia screenshot", "Take a screenshot"),
        ("caelestia shell -k", "Stop the desktop shell (Caelestia)"),
        ("caelestia shell -r", "Restart the desktop shell (Caelestia)"),
        ("caelestia shell -d", "Start the desktop shell (Caelestia)"),
    ] {
        if has(needle) {
            return text.to_string();
        }
    }
    // A bare program name, optionally started through a wrapper such as `app2unit --`.
    let words: Vec<&str> = c.split_whitespace().collect();
    let program = match words.as_slice() {
        ["app2unit", "--", rest @ ..] | ["uwsm", "app", "--", rest @ ..] => rest.join(" "),
        _ => c.clone(),
    };
    for (name, text) in PROGRAMS {
        if program == *name || program.starts_with(&format!("{name} ")) {
            return text.to_string();
        }
    }
    format!("Run: {c}")
}

/// Hyprland numbers directions 0 up, 1 right, 2 down, 3 left (and prints them as `3.0`).
fn direction(arg: &str) -> Option<&'static str> {
    match arg.parse::<f64>().ok()? as i64 {
        0 => Some("up"),
        1 => Some("right"),
        2 => Some("down"),
        3 => Some("left"),
        _ => None,
    }
}

/// A relative workspace such as `-1`, `+1` or `-10`.
fn relative_steps(arg: &str) -> Option<String> {
    let n: i64 = arg.strip_prefix('e').unwrap_or(arg).parse().ok().filter(|_| arg.starts_with(['+', '-']) || arg.starts_with("e+") || arg.starts_with("e-"))?;
    Some(match n {
        -1 => "the previous workspace".to_string(),
        1 => "the next workspace".to_string(),
        n if n < 0 => format!("the workspace {} places back", -n),
        n => format!("the workspace {n} places forward"),
    })
}

/// A relative workspace such as `-1` or `+1`.
fn relative_workspace(arg: &str) -> Option<String> {
    relative_steps(arg)
}

/// A bind a classic (non-Lua) dispatcher made, or that Hyprland reports by dispatcher and argument.
pub fn classic(dispatcher: &str, arg: &str) -> Option<String> {
    let words: Vec<&str> = arg.split_whitespace().collect();
    match (dispatcher, words.as_slice()) {
        ("exec" | "exec_cmd", _) if !arg.is_empty() => Some(command(arg)),
        ("killactive" | "close", _) => Some("Close the window".into()),
        ("togglefloating", _) => Some("Switch the window between floating and tiled".into()),
        ("fullscreen", [mode, ..]) if mode.starts_with('1') => Some("Maximize the window, or restore it".into()),
        ("fullscreen", _) => Some("Switch the window to or from full screen".into()),
        ("pin", _) => Some("Keep the window on top (pin)".into()),
        ("workspace", [n]) => Some(format!("Go to workspace {n}")),
        ("movetoworkspace" | "movetoworkspacesilent", [n]) => Some(format!("Move the window to workspace {n}")),
        // Workspace moves as Hyprland reports them: `focus -1`, `move +1 false`, `move special:special false`.
        ("focus", [rel]) => relative_workspace(rel).map(|w| format!("Go to {w}")).or_else(|| direction(rel).map(|d| format!("Move focus to the window {}", match d { "up" => "above", "down" => "below", "left" => "on the left", _ => "on the right" }))),
        ("move", [target, follow]) => {
            let stay = if *follow == "false" { " (and stay here)" } else { " and go there" };
            if *target == "e+0" {
                Some("Move the window from the scratchpad to this workspace".to_string())
            } else if let Some(w) = relative_workspace(target) {
                Some(format!("Move the window to {w}{stay}"))
            } else if target.starts_with("special:") {
                Some(format!("Move the window to the scratchpad{}", if *follow == "false" { " (and stay here)" } else { "" }))
            } else {
                None
            }
        }
        ("move", [one]) => direction(one).map(|d| format!("Move the window {}", match d { "up" => "up", "down" => "down", "left" => "to the left", _ => "to the right" })).or_else(|| (one.parse::<f64>().ok() == Some(-1.0)).then(|| "Take the window out of its group".to_string())),
        ("center", _) => Some("Center the window".into()),
        ("float", _) => Some("Switch the window between floating and tiled".into()),
        ("cycle_next", [next, ..]) => Some(if *next == "true" { "Switch to the next window" } else { "Switch to the previous window" }.into()),
        ("next", _) => Some("Switch to the next window in the group (tabs)".into()),
        ("prev", _) => Some("Switch to the previous window in the group (tabs)".into()),
        ("toggle", []) => Some("Turn the window into a group (tabs), or ungroup it".into()),
        ("lock", _) => Some("Lock the window group so no more windows join it".into()),
        ("drag", _) => Some("Drag the window with the mouse".into()),
        ("resize", _) => Some("Resize the window with the mouse".into()),
        _ => None,
    }
}

/// A built-in dispatcher closure and the argument it was made with.
pub fn builtin(name: &str, args: &[String]) -> Option<String> {
    match (name, args.first()) {
        ("exec_cmd", Some(cmd)) => Some(command(cmd)),
        ("global", Some(n)) => Some(global(n)),
        (n, _) => classic(n, &args.join(" ")),
    }
}

fn number(s: &str) -> Option<i64> {
    s.trim().parse().ok()
}

/// A Lua function, from the dispatcher calls in its source and the values it captured.
pub fn lua(calls: &[(String, String)], ups: &Ups) -> Option<String> {
    let has = |name: &str| calls.iter().any(|(n, _)| n == name);
    let args_of = |name: &str| calls.iter().find(|(n, _)| n == name).map(|(_, a)| a.as_str());

    // Workspace keys (focus / move / move silently), built by one shared function in the config.
    if has("focus") && has("window.move") {
        if let (Some(action), Some(i)) = (up(ups, "action"), up(ups, "i")) {
            let ws = if up(ups, "range") == Some("group") { format!("workspace {i} of your current group") } else { format!("workspace {i}") };
            return match action {
                "focus" => Some(format!("Go to {ws}")),
                "move" => Some(format!("Move the window to {ws} and go there")),
                "move_silent" => Some(format!("Move the window to {ws} (and stay here)")),
                _ => None,
            };
        }
    }
    // Scratchpads ("special workspaces").
    if has("workspace.toggle_special") {
        return up(ups, "special_workspace").map(|n| format!("Show or hide the \"{n}\" scratchpad"));
    }
    // Resize the window by a step with the keyboard.
    if let (Some(args), Some(x), Some(y)) = (args_of("window.resize"), up(ups, "x").and_then(number), up(ups, "y").and_then(number)) {
        if args.contains("relative = true") {
            let (word, by) = match (x, y) {
                (x, 0) if x > 0 => ("wider", x),
                (x, 0) if x < 0 => ("narrower", -x),
                (0, y) if y > 0 => ("taller", y),
                (0, y) if y < 0 => ("shorter", -y),
                _ => return None,
            };
            return Some(format!("Make the window {word} ({by} pixels)"));
        }
    }
    if has("window.float") && has("window.pin") {
        return Some("Make the window float and keep it on top".into());
    }
    if args_of("window.resize").is_some_and(|a| a.contains("resize_by_screen")) && has("window.center") {
        return Some("Resize the window to a preset size and center it".into());
    }
    // Anything else: every call must be one we know, or we say nothing.
    let mut parts = Vec::new();
    for (name, args) in calls {
        let unquoted = args.trim().trim_matches(|c| c == '"' || c == '\'');
        parts.push(match name.as_str() {
            "exec_cmd" => command(unquoted),
            "global" => global(unquoted),
            "window.close" => "Close the window".into(),
            "window.kill" => "Force-close the window".into(),
            "window.float" => "Switch the window between floating and tiled".into(),
            "window.fullscreen" => "Switch the window to or from full screen".into(),
            "window.center" => "Center the window".into(),
            "window.pin" => "Keep the window on top".into(),
            _ => return None,
        });
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ups(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn call(name: &str, args: &str) -> (String, String) {
        (name.to_string(), args.to_string())
    }

    /// The three calls of the workspace function in a real Caelestia config.
    fn workspace_calls() -> Vec<(String, String)> {
        vec![call("window.move", "{ workspace = z }"), call("window.move", "{ workspace = z, follow = false }"), call("focus", "{ workspace = z }")]
    }

    #[test]
    fn workspace_keys_say_where_they_go_and_what_they_do_to_the_window() {
        let c = workspace_calls();
        assert_eq!(lua(&c, &ups(&[("i", "3"), ("action", "focus")])).as_deref(), Some("Go to workspace 3"));
        assert_eq!(lua(&c, &ups(&[("i", "3"), ("action", "move")])).as_deref(), Some("Move the window to workspace 3 and go there"));
        assert_eq!(lua(&c, &ups(&[("i", "3"), ("action", "move_silent")])).as_deref(), Some("Move the window to workspace 3 (and stay here)"));
        assert_eq!(lua(&c, &ups(&[("range", "group"), ("i", "10"), ("action", "focus")])).as_deref(), Some("Go to workspace 10 of your current group"));
        assert_eq!(lua(&c, &ups(&[("i", "3"), ("action", "teleport")])), None, "an action we do not know is not guessed at");
    }

    #[test]
    fn scratchpads_resizes_and_pins_are_described() {
        assert_eq!(lua(&[call("workspace.toggle_special", "target"), call("focus", "{ workspace = \"special:\" .. special_workspace }")], &ups(&[("special_workspace", "music")])).as_deref(), Some("Show or hide the \"music\" scratchpad"));
        let r = vec![call("window.resize", "{ x = w, y = h, relative = true }"), call("no_op", "")];
        assert_eq!(lua(&r, &ups(&[("x", "10"), ("y", "0")])).as_deref(), Some("Make the window wider (10 pixels)"));
        assert_eq!(lua(&r, &ups(&[("x", "-10"), ("y", "0")])).as_deref(), Some("Make the window narrower (10 pixels)"));
        assert_eq!(lua(&r, &ups(&[("x", "0"), ("y", "10")])).as_deref(), Some("Make the window taller (10 pixels)"));
        assert_eq!(lua(&r, &ups(&[("x", "0"), ("y", "-10")])).as_deref(), Some("Make the window shorter (10 pixels)"));
        assert_eq!(lua(&r, &ups(&[("x", "5"), ("y", "5")])), None);
        assert_eq!(lua(&[call("window.float", ""), call("window.pin", "{ action = \"on\" }")], &[]).as_deref(), Some("Make the window float and keep it on top"));
        assert_eq!(lua(&[call("window.resize", "fn.resize_by_screen(55, 70)"), call("window.center", "")], &[]).as_deref(), Some("Resize the window to a preset size and center it"));
    }

    #[test]
    fn simple_function_bodies_use_the_same_words_as_single_binds() {
        let c = vec![call("exec_cmd", "\"caelestia shell -d\""), call("global", "\"caelestia:lock\"")];
        assert_eq!(lua(&c, &[]).as_deref(), Some("Start the desktop shell (Caelestia); Lock the screen"));
        assert_eq!(lua(&[call("window.close", "")], &[]).as_deref(), Some("Close the window"));
        assert_eq!(lua(&[call("window.close", ""), call("mystery", "x")], &[]), None, "one unknown call means we say nothing rather than half the story");
        assert_eq!(lua(&[], &[]), None);
    }

    #[test]
    fn shell_shortcuts_are_named_and_unknown_ones_are_made_readable() {
        assert_eq!(global("caelestia:launcher"), "Open the app launcher");
        assert_eq!(global("caelestia:mediaNext"), "Next track");
        assert_eq!(global("caelestia:refreshDevices"), "Desktop shell action: refresh devices");
        assert_eq!(global("someapp:thing"), "Shortcut handled by an app: someapp:thing");
        assert_eq!(humanise("clearNotifs"), "Clear notifs");
        assert_eq!(humanise("move_silent"), "Move silent");
    }

    #[test]
    fn common_commands_are_described_and_the_rest_are_shown_as_commands() {
        for (cmd, want) in [
            ("wpctl set-mute @DEFAULT_AUDIO_SINK@ 0; wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 10%+", "Turn the volume up"),
            ("wpctl set-mute @DEFAULT_AUDIO_SINK@ 0; wpctl set-volume @DEFAULT_AUDIO_SINK@ 10%-", "Turn the volume down"),
            ("wpctl set-mute @DEFAULT_AUDIO_SINK@ toggle", "Mute or unmute the speakers"),
            ("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle", "Mute or unmute the microphone"),
            ("hyprlock", "Lock the screen"),
            ("thunar", "Open the file manager"),
            ("app2unit -- brave", "Open the web browser (Brave)"),
            ("app2unit -- firefox --new-window", "Open the web browser (Firefox)"),
            ("pwvucontrol", "Open the volume mixer"),
            ("pkill fuzzel || caelestia emoji -p", "Open the emoji picker"),
            ("pkill fuzzel || caelestia clipboard -d", "Open the clipboard history"),
            ("playerctl play-pause", "Play or pause the music"),
            ("brightnessctl set 5%+", "Turn the screen brightness up"),
            ("whatrust --minimized", "Run: whatrust --minimized"),
            ("sleep 0.5s && ydotool type -d 1 \"$(cliphist list | head -1 | cliphist decode)\"", "Run: sleep 0.5s && ydotool type -d 1 \"$(cliphist list | head -1 | cliphist decode)\""),
        ] {
            assert_eq!(command(cmd), want, "{cmd}");
        }
        assert_eq!(command("firefoxy"), "Run: firefoxy", "a program that merely starts with a known name is not that program");
    }

    #[test]
    fn classic_dispatchers_and_workspace_moves_are_described() {
        for (d, a, want) in [
            ("exec", "kitty", Some("Open the terminal")),
            ("killactive", "", Some("Close the window")),
            ("workspace", "3", Some("Go to workspace 3")),
            ("movetoworkspace", "3", Some("Move the window to workspace 3")),
            ("focus", "-1", Some("Go to the previous workspace")),
            ("focus", "+1", Some("Go to the next workspace")),
            ("move", "+1 false", Some("Move the window to the next workspace (and stay here)")),
            ("move", "-1 true", Some("Move the window to the previous workspace and go there")),
            ("move", "special:special false", Some("Move the window to the scratchpad (and stay here)")),
            ("drag", "", Some("Drag the window with the mouse")),
            ("resize", "0.0", Some("Resize the window with the mouse")),
            ("focus", "3.0", Some("Move focus to the window on the left")),
            ("focus", "1.0", Some("Move focus to the window on the right")),
            ("focus", "0.0", Some("Move focus to the window above")),
            ("focus", "2.0", Some("Move focus to the window below")),
            ("move", "2.0", Some("Move the window down")),
            ("move", "3.0", Some("Move the window to the left")),
            ("move", "-1.0", Some("Take the window out of its group")),
            ("move", "e+0 false", Some("Move the window from the scratchpad to this workspace")),
            ("focus", "-10", Some("Go to the workspace 10 places back")),
            ("focus", "+10", Some("Go to the workspace 10 places forward")),
            ("cycle_next", "true -1.0 -1.0", Some("Switch to the next window")),
            ("cycle_next", "false -1.0 -1.0", Some("Switch to the previous window")),
            ("next", "true", Some("Switch to the next window in the group (tabs)")),
            ("prev", "false", Some("Switch to the previous window in the group (tabs)")),
            ("toggle", "", Some("Turn the window into a group (tabs), or ungroup it")),
            ("lock", "0.0", Some("Lock the window group so no more windows join it")),
            ("center", "", Some("Center the window")),
            ("float", "0.0", Some("Switch the window between floating and tiled")),
            ("fullscreen", "2.0 true", Some("Switch the window to or from full screen")),
            ("fullscreen", "1.0 true", Some("Maximize the window, or restore it")),
            ("focus", "left", None),
            ("focus", "7.0", None),
            ("mystery", "x", None),
        ] {
            assert_eq!(classic(d, a).as_deref(), want, "{d} {a}");
        }
    }

    #[test]
    fn built_in_closures_use_their_argument() {
        assert_eq!(builtin("global", &["caelestia:lock".into()]).as_deref(), Some("Lock the screen"));
        assert_eq!(builtin("exec_cmd", &["caelestia shell -k".into()]).as_deref(), Some("Stop the desktop shell (Caelestia)"));
        assert_eq!(builtin("mystery", &["x".into()]), None);
    }
}

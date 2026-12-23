# IdeaPad Control

[![CI](https://github.com/AnimeshMudit/ideapad-control/actions/workflows/ci.yml/badge.svg)](https://github.com/AnimeshMudit/ideapad-control/actions/workflows/ci.yml)

A Lenovo-Vantage-style control panel for IdeaPad laptops on Linux, written in Rust: a window, a command
line and a small root daemon. Power profile, battery limits, CPU boost, keyboard backlight, Fn lock, USB
charging, automatic power modes, live graphs and battery-wear tracking.

![Overview, full screen](docs/screenshots/overview.png)

> **Not affiliated with Lenovo or AMD.** It only talks to standard Linux kernel interfaces.
> **Status: early (0.2).** Tested on one machine: IdeaPad Slim 5 14AKP10, Ryzen AI 7, CachyOS, Hyprland.
> Other IdeaPads on the mainline `ideapad-laptop` driver should work (see [Other laptops](#other-laptops)); please report what you find.

## Contents

[Screenshots](#screenshots) · [What it does](#what-it-does) · [Install](#install) · [Use](#use) · [Shortcuts](#keyboard-shortcuts-hyprland) · [Troubleshooting](#when-something-does-not-work) · [Other laptops](#other-laptops) · [Limits](#what-it-deliberately-does-not-do) · [Design](#how-it-is-built) · [Development](#development)

## Screenshots

Full-screen captures (1920×1200) made by the app itself.

<table>
<tr>
<td width="50%"><a href="docs/screenshots/performance.png"><img src="docs/screenshots/performance.png" alt="Performance page"></a><br><b>Performance</b>: clocks, busy programs and the clock test.</td>
<td width="50%"><a href="docs/screenshots/controls.png"><img src="docs/screenshots/controls.png" alt="Controls page"></a><br><b>Controls</b>: every setting, each with a "?" in plain words.</td>
</tr>
<tr>
<td width="50%"><a href="docs/screenshots/insights.png"><img src="docs/screenshots/insights.png" alt="Insights page"></a><br><b>Insights</b>: temperature, power and charge history, or every reading.</td>
<td width="50%"><a href="docs/screenshots/shortcuts.png"><img src="docs/screenshots/shortcuts.png" alt="Shortcuts page"></a><br><b>Shortcuts</b>: put an action or any command on a Hyprland key.</td>
</tr>
<tr>
<td width="50%"><a href="docs/screenshots/settings.png"><img src="docs/screenshots/settings.png" alt="Settings page"></a><br><b>Settings</b>: health checks, appearance, motion, keys, glossary.</td>
</tr>
</table>

**Light appearance** (Settings → Appearance):

![Overview in the light appearance](docs/screenshots/overview-light.png)

## What it does

| Area | Control | Kernel interface |
|---|---|---|
| Power | Power profile (saver / balanced / performance) | `power-profiles-daemon` |
| Battery | Charge type (fast / standard / long life) | `power_supply/BAT*/charge_types` |
| Battery | Conservation mode | `ideapad-laptop` `conservation_mode` |
| CPU | Boost on/off | `cpufreq/boost` (AMD) or `intel_pstate/no_turbo` (Intel) |
| Keyboard | Backlight level, Fn lock | LED class, `ideapad-laptop` `fn_lock` |
| Ports | Always-on USB charging | `ideapad-laptop` `usb_charging` |

Every change is validated, written, **read back** and **rolled back** if it did not stick. Controls a laptop
lacks are hidden or marked "not available".

| Feature | What it does |
|---|---|
| **Auto power mode** (off by default) | Plugged in: saves your profile, boost and charge type, then switches to Performance, boost on, Fast charge. Unplugged: restores exactly what was saved, even after a crash or reboot. Never touches conservation mode. |
| **Battery saver** (off by default) | On battery at 10, 20 or 30%: Power saver with boost off; plugging in restores your settings. Shares the saved snapshot with auto power mode, so the two cannot fight. |
| **Notifications** (off by default) | A desktop notification when auto power mode or the battery saver switches, saying what is now applied. Switch it on under Controls → Auto power mode, or with `systemctl --user enable --now ideapad-control-notify.service`. |
| **After sleep** | Re-applies your saved settings (firmware can reset some) and the active rule. |
| **Presets** | Named bundles. Built in: Travel / Max runtime, Docked at desk, Heavy build / Compute. Save your own in the window or CLI. One authorization applies the whole bundle, skips what the laptop lacks, orders steps safely and stops at the first failure. |
| **Performance** | Each core's clock against what the profile allows, temperature, chip power and the busiest programs. A clock test loads one core, all cores, or only the fast or compact ones, for 15 s to 5 min, and reports peak and settled clocks. |
| **Insights** | Kept 35 days: energy on battery (24 h / 7 d / 30 d), time on battery vs plugged in, draw per profile, daily energy, time left. Counted on battery only; sleep never counted. `insights --csv` exports it. |
| **History** | Temperatures, power and charge for 24 h, plus battery-wear tracking over months. |
| **This laptop** | Model, BIOS, kernel, CPU, memory, battery, drivers, supported controls. Serial numbers are never read. |
| **Sensor browser** | Every reading the machine exposes, filterable; pin the ones you care about. |

Auto power mode and the battery saver run in the daemon, so they work with the window closed. Notifications
come from a separate user service (the root daemon cannot post to your desktop); disable it with
`systemctl --user disable --now ideapad-control-notify.service` before uninstalling.

## Install

Needs `power-profiles-daemon`, polkit and systemd.

**Arch, prebuilt** (no Rust needed): get the package and its `.sha256` from the
[latest release](https://github.com/AnimeshMudit/ideapad-control/releases/latest).

```bash
sha256sum -c ideapad-control-*.pkg.tar.zst.sha256
sudo pacman -U ./ideapad-control-*.pkg.tar.zst
sudo systemctl enable --now ideapad-controld.service
```

> If you installed a package older than **0.1.9-2**, reinstall it: those packages recorded their files as
> owned by the builder instead of root. Installs from `install.sh` were never affected.

**From source** (needs Rust):

```bash
cargo build --release
sudo ./packaging/install.sh --dry-run   # shows exactly what would change
sudo ./packaging/install.sh
```

**Arch, `makepkg`:** a `PKGBUILD` is in [`packaging/arch/`](packaging/arch) (`makepkg -si`; AUR submission is planned).
Packages use `/usr/bin`, so remove any `install.sh` copy first.

Installing never changes a hardware setting. The script puts files in `/usr/local/bin`, plus one systemd unit,
one D-Bus policy, one polkit action, the icon and shell completions. Remove it all with
`sudo ./packaging/uninstall.sh` (`--purge` also deletes saved settings and history).
Maintainers: `packaging/arch/build-release.sh [--ref <git-ref>] [--out <dir>]` builds the portable,
root-owned release package and its checksum; it installs nothing.

## Use

Open **IdeaPad Control** from your app menu, or use the command line:

```bash
ideapad-control status                    # all readings (add --json)
ideapad-control controls                  # what can be changed, and the allowed values
ideapad-control set profile balanced      # asks for authorization via polkit (--dry-run to preview)
ideapad-control toggle cpu-boost          # flip an on/off control (also: fn-lock, usb-charging, auto)
ideapad-control cycle profile             # next value (also: kbd-backlight, charge-type)
ideapad-control auto on                   # maximum performance while plugged in (off to disable)
ideapad-control saver on 20               # battery saver at 20% (off to disable)
ideapad-control bench                     # clock test: one core for 30 s
ideapad-control bench --load all --seconds 90   # or fast, compact; --core N picks one core
ideapad-control notify                    # notify on those switches (or enable the user service)
ideapad-control preset apply "Gaming"     # one authorization for the whole bundle
ideapad-control preset save "Gaming"      # store the current settings under a name
ideapad-control preset save Gaming profile=performance cpu-boost=on   # or define one by hand
ideapad-control preset list               # built-in presets and yours (also: preset delete "Gaming")
ideapad-control insights [--csv]          # energy, time on battery, draw per profile, time left
ideapad-control history --window 3600     # sensor samples from the last hour as CSV
ideapad-control keybinds                  # your keyboard shortcuts (below)
ideapad-control doctor                    # why something does not work (no root, changes nothing)
ideapad-control report                    # what this laptop exposes, to paste into an issue
```

Tab completion for bash, zsh and fish is installed with the package and by `install.sh`.

### In the window

Six pages: **Overview** (battery and temperatures now, power profile, quick presets, automatic modes, anything
needing attention), **Controls**, **Performance**, **Insights**, **Shortcuts** and **Settings**.

| | |
|---|---|
| **Keys** | `Ctrl+1` to `Ctrl+6` switch pages · `/` jumps to the filter box · `Esc` closes whatever is open |
| **Feedback** | A card at the bottom right: green done, red failed (with why), amber waiting for authorization. Changes have **Undo** for a few seconds. |
| **Safety** | Presets that turn on conservation mode ask first. |
| **No service?** | A banner says what is switched off; **Find out why** runs the `doctor` checks in place. |
| **Plain language** | A "?" explains each setting (the Settings glossary has the same text); errors say what to do. A first-run card points out the useful things. |
| **Appearance** | Dark (default) or Light, remembered. Body text is 4.5:1 contrast or better in both (tested). Does not follow the system setting. |
| **Motion** | A pill slides between options and tabs, switches glide, pages fade in a little, and mouse-wheel scrolling eases (about 110 px a notch, more in a taller window; touchpads are left as they are). Settings → Reduced makes everything instant. Nothing animates while nothing changes. |
| **Remembered** | Page, pinned readings, appearance, motion: `~/.config/ideapad-control/gui`. |
| **Layout** | Adapts from about 500 px wide (half a screen) up to full screen. |

### Keyboard shortcuts (Hyprland)

The **Shortcuts** page does three things:

- **This app's actions** on a key: profile (set or cycle), CPU boost, Fn lock, USB charging, auto power mode,
  backlight, charge type, any preset, open the window. Conservation mode is deliberately not an action: it is
  a setting to choose on purpose, not to flip with a stray key.
- **Your own shortcuts**: run any command on a key, take over one you already have (`SUPER + W` opens Firefox
  instead of Brave), or switch one off.
- **Everything Hyprland has bound**, in plain words ("Go to workspace 3", "Lock the screen"); hover for the
  technical detail. Each row has **Change** and **Switch off**.

Your own Hyprland config is never edited. Changes live in a small Lua file in `~/.config/ideapad-control/`,
applied to the running session at once and loaded *after* your binds, which is how they win. To load them at
login, add this line to your config once (with Caelestia: `~/.config/caelestia/hypr-user.lua`); the page has a
copy button:

```lua
pcall(dofile, os.getenv("HOME") .. "/.config/ideapad-control/hyprland-binds.lua")
```

```bash
ideapad-control keybinds all lock                      # every bind mentioning "lock", in plain words (--details for the technical form)
ideapad-control keybinds actions                       # this app's actions
ideapad-control keybinds set profile-cycle "SUPER + F5"
ideapad-control keybinds set preset:Gaming "SUPER + ALT + G"
ideapad-control keybinds add "SUPER + J" "whatrust --minimized" --name WhatRust
ideapad-control keybinds change "SUPER + W" "app2unit -- firefox" --name Firefox   # take over a bind
ideapad-control keybinds disable "SUPER + Return"      # switch a bind off
ideapad-control keybinds remove "SUPER + W"            # hand the key back (at the next reload)
```

`set` and `add` refuse a combination already in use (`--force` takes it; `change` is the deliberate way and
remembers what it replaced). A key without a modifier is refused. Commands run as you, through a shell; an
action that changes a setting asks for the same authorization as the window, remembered for a few minutes.
Explanations are read-only: the app asks Hyprland for each bind's function, reads those lines from your config
and translates the ones it recognises; anything else is "A custom action from your Hyprland config", never shown as code.
Tested on Hyprland 0.57.2 with its Lua config (Caelestia); needs `hyprctl`. Other versions and compositors are untested.

### When something does not work

Run `ideapad-control doctor`. It checks that the files are installed, the service is enabled, starts at boot and
answers, `power-profiles-daemon` is present, the sandbox may write the files this laptop's controls use, and every
control can be read. Each problem comes with what to do, and the exit status is 1 if something needs fixing.
If it points at something the project should handle, open an issue with `ideapad-control report` too.

## Other laptops

Controls appear only when the kernel exposes them, and sensors are found by what the machine reports
(`BAT0`/`BAT1`, `k10temp`/`coretemp`, any `VPC2004:*` device, AMD or Intel boost; Intel's inverted
`no_turbo` is handled). Missing parts are marked "Not exposed by this laptop" and left out of graphs.
This is covered by tests against fake machines (an Intel laptop with `BAT1`, a different device number, one
lacking half the switches), but I have one real laptop. On another IdeaPad, run `ideapad-control report` and
paste the output into an issue (model, drivers, controls, sensors; never serial numbers), with what worked.

## Resource use

Measured on the tested laptop (0.1.3, release build, idle desktop), from `/proc` over two minutes:

| Part | Memory | CPU | Notes |
|---|---|---|---|
| Daemon `ideapad-controld` | about 4.5 MB (peak 5 MB) | about 0.7% of one core | Always on. Wakes every 2 s for the charger, every 10 s to record sensors. |
| Window `ideapad-control-gui` | about 85 MB (16 MB its own, the rest shared libraries and graphics drivers) | about 0.5% idle | Only while open. Refreshes every 2 s. |
| CLI `ideapad-control` | about 12 MB | 15 to 30 ms per command | Exits when done; `report` takes about 150 ms. |

Disk: the programs are 3.9, 4.4 and 26 MB; history about 0.7 MB (capped near 8 MB); usage insights well under
1 MB, all in `/var/lib/ideapad-control`. For a lighter daemon, raise `--sample-interval` (default 10 s) at the
price of coarser graphs. Your numbers will differ.

## What it deliberately does not do

- **Camera switch.** The kernel accepts `camera_power` writes, but on the tested model the webcam stays powered
  and enumerated, so it would be a privacy switch that does nothing.
- **Fan speed or fan mode.** No fan sensor is registered on this BIOS. The kernel's `fan_mode` file has been
  reported to start the dust-cleaning routine for every non-zero value on a similar IdeaPad, with no way to read
  the fan back. The embedded controller's map names no fan-speed field, and its bytes did not follow the fans.
  A guessed byte shown as "RPM" would be made up, so nothing is shown.
- **Fan control, CPU power limits (TDP).** No safe interface on this machine; the alternatives need raw EC or
  `/dev/mem` access. This project will not do raw EC writes, BIOS changes or risky GPU overrides. For AMD GPU
  tuning see [LACT](https://github.com/ilya-zlobintsev/LACT).

## How it is built

| Crate | Role |
|---|---|
| `ideapad-control-core` | Read-only sensor backends and the control logic (validate, write, read back, roll back). |
| `ideapad-controld` | Small root daemon on the system bus. Reads are open; every write is checked against **polkit** (`org.ideapadcontrol.set-control`, admin authentication) and fails closed. Strict systemd sandbox; restores saved settings at boot; records history. |
| `ideapad-control` | Command-line tool. |
| `ideapad-control-gui` | The graphical app ([iced](https://iced.rs)). |

`unsafe` code is forbidden workspace-wide.

## Development

The daemon has a safe development mode: a private session bus, a **fake sysfs tree** and an in-memory fake power
profile. It never touches real hardware and refuses to run as root.

```bash
mkdir -p /tmp/fake && cargo run -p ideapad-controld -- --dev --root /tmp/fake
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

CI runs those two on every push. The code has not been run through `rustfmt`, so there is no formatting check.
The window has developer flags for screenshots (`--screenshot`, `--demo`, `--theme`, `--scale`); see the top of
[`crates/gui/src/main.rs`](crates/gui/src/main.rs). [`docs/ux-audit.md`](docs/ux-audit.md) records the UI review.

## Prior art

[KVantage](https://www.mintlify.com/kosail/KVantage/introduction),
[LenovoLegionLinux](https://github.com/johnfanv2/LenovoLegionLinux) (Legion laptops), the GNOME
[IdeaPad extension](https://github.com/laurento/gnome-shell-extension-ideapad),
[Cinnamon Vantage](https://cinnamon-spices.linuxmint.com/applets/view/395) and
[asusctl](https://github.com/flukejones/asusctl) (ASUS).

## License

MIT, see [LICENSE](LICENSE).

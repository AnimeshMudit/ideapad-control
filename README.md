# IdeaPad Control

[![CI](https://github.com/AnimeshMudit/ideapad-control/actions/workflows/ci.yml/badge.svg)](https://github.com/AnimeshMudit/ideapad-control/actions/workflows/ci.yml)

A hardware control panel for Lenovo IdeaPad laptops on Linux, written in Rust.
It covers the everyday things Lenovo Vantage does on Windows: power profile,
battery charging limits, CPU boost, keyboard backlight, Fn lock and USB charging, an **auto power mode** that maxes everything out while plugged in,
plus live graphs and battery-wear tracking.

> **Not affiliated with Lenovo or AMD.** "Lenovo", "IdeaPad" and "Vantage" are
> trademarks of their owners. This project only talks to standard Linux kernel
> interfaces.

**Status: early (0.1).** Developed and tested on one machine only (IdeaPad
Slim 5 14AKP10, AMD Ryzen AI 7, CachyOS, Hyprland). Other IdeaPads that use the
mainline `ideapad-laptop` driver should work, because nothing is hard-coded to one
model (see [Other laptops](#other-laptops)), but that is checked only against
simulated machines. Please report what you find.

## Screenshots

Captured by the app itself from a real run on the tested machine, at the width a window gets when
tiled next to another one (about 740 px; the layout adapts from about 500 px up).

**Overview**: how the laptop is doing and the things you do most.

![Overview page](docs/screenshots/overview.png)

**Controls**: every setting, with a "?" that explains it in plain words.

![Controls page](docs/screenshots/controls.png)

**Insights**: charts of temperature, power and charge (or every reading, behind a switch).

![Insights page](docs/screenshots/insights.png)

**Shortcuts**: put this app's actions, or any command, on a key in Hyprland.

![Shortcuts page](docs/screenshots/shortcuts.png)

**Settings**: health checks, dark or light appearance, reduced motion, the window's keys, a glossary, and details of this laptop.

![Settings page](docs/screenshots/settings.png)

**Light appearance**: the same window with Settings, Appearance, set to Light.

![Overview page in the light appearance](docs/screenshots/overview-light.png)

## What it does

| Area | Control | Kernel interface |
|---|---|---|
| Power | Power profile (saver / balanced / performance) | `power-profiles-daemon` (`powerprofilesctl`) |
| Battery | Charge type (fast / standard / long life) | `power_supply/BAT*/charge_types` |
| Battery | Conservation mode | `ideapad-laptop` (`conservation_mode`) |
| CPU | Boost on/off | `cpufreq/boost` (AMD) or `intel_pstate/no_turbo` (Intel) |
| Keyboard | Backlight level, Fn lock | LED class, `ideapad-laptop` (`fn_lock`) |
| Ports | Always-on USB charging | `ideapad-laptop` (`usb_charging`) |

**Auto power mode** (off by default) runs in the daemon, so it works with the window
closed. When the charger is plugged in it saves your current power profile, CPU boost
and charge type, then switches to Performance, boost on and Fast charging. When you
unplug, it puts back exactly what was saved. The temporary maximum is never written to
the saved settings, so a reboot cannot mistake it for your preference, and the saved
values survive a crash or reboot while plugged in. Conservation mode is never touched.

**Battery saver** (also off by default) is the opposite rule: on battery, once the charge
falls to a level you pick (10, 20 or 30%), it switches to Power saver with CPU boost off, and
plugging in puts your settings back. It shares the saved snapshot with auto power mode, so
the two can never fight: going from one to the other always puts your own settings back first.

After **sleep**, the daemon re-applies your saved settings (firmware can reset some of them)
and re-asserts whichever rule is active.

**Energy and usage** (on the Metrics page) is kept by the daemon for 35 days: the energy
drawn on battery over the last 24 hours, 7 days and 30 days, the time on battery and plugged
in, the average draw per power profile, and the energy used on each of the last seven days.
The top bar shows the time left on battery at the recent draw. Energy is only counted on
battery, where the draw is actually measured; while charging, the battery only reports how
fast it is being charged, so that is shown separately. Time spent asleep is never counted.
`ideapad-control insights --csv` exports the hourly rows, and `ideapad-control history`
exports the last hours of sensor samples.

A **This laptop** page shows the model, BIOS, kernel, processor, memory, battery details,
which drivers are loaded and which controls this machine supports. Serial numbers are never
read or shown.

**Presets** are named bundles of settings. Three are built in (Travel / Max runtime, Docked at
desk, Heavy build / Compute) and you can save your own: type a name on the Controls page and
choose "Save current", or define one from the command line. Your presets are stored by the
daemon, applied with a single authorization, and shared between the window and the CLI. Applying
skips anything this laptop lacks or that is already set, orders the steps safely (CPU boost on
before leaving Power saver, boost off last) and stops at the first step that fails, telling you
what was applied. Built-in presets cannot be replaced or deleted.

Also: a filterable **sensor browser**, and a background
**history recorder** (temperatures, power, battery charge for 24 h) with
**battery-wear tracking** over months. Controls the machine does not offer are
hidden or marked "not available".

### Other laptops

A control is offered only when the kernel exposes it, and the window finds the battery and the
CPU and GPU sensors by what the machine reports (`BAT0` or `BAT1`, `k10temp` or `coretemp`,
and so on) instead of assuming mine. Things a laptop lacks are marked "Not exposed by this
laptop" and left out of the graphs. The IdeaPad switches are found on whichever
`VPC2004:*` platform device the driver creates, and CPU boost works through either the AMD
`cpufreq/boost` file or Intel's `intel_pstate/no_turbo` (which means the opposite, and is
handled). Auto power mode, the battery saver, presets and usage insights only use those
detected pieces.

All of that is covered by tests against fake machines (an Intel laptop with `BAT1`, an
IdeaPad with a different device number, one lacking half the switches), but I have only had
one real laptop. If you have another IdeaPad, run

```bash
ideapad-control report
```

and paste the output into an issue: it lists the model, drivers, which controls are offered and
which sensors exist, and never includes serial numbers or other identifiers. Add
what worked and what did not.

### Resource use

A background service should say what it costs. Measured on the tested laptop (0.1.3, release
build, an idle desktop, the window open on one page), read from `/proc` over two minutes:

| Part | Memory (resident) | CPU | Notes |
|---|---|---|---|
| Daemon (`ideapad-controld`) | about 4.5 MB (peak 5 MB) | about 0.7% of one core | 5 threads; wakes every 2 s to watch the charger and every 10 s to record sensors. Always running. |
| Window (`ideapad-control-gui`) | about 85 MB, of which about 16 MB is its own and the rest is shared libraries and graphics drivers | about 0.5% of one core while idle | Refreshes every 2 s. Only runs while the window is open; closing it frees all of that. |
| Command line (`ideapad-control`) | about 12 MB | 15 to 30 ms per command | Exits when done. `report` takes about 150 ms. |

On disk: the three programs are 3.9 MB, 4.4 MB and 26 MB. Sensor history keeps 24 hours at
10 s intervals, about 0.7 MB (capped at roughly 8 MB), and the usage insights keep 35 days of
hourly rows, well under 1 MB. Everything lives in `/var/lib/ideapad-control`.

The daemon is not free: 0.7% of one core is roughly 0.8 s of CPU time every two minutes. If you want it lower, `--sample-interval`
(default 10) makes the recorder wake less often, at the price of coarser graphs. Your numbers
will differ with the laptop and the sensors it exposes.

### What it deliberately does not do
There is no **camera switch**. The kernel exposes `camera_power` and accepts writes, but on the
tested IdeaPad Slim 5 14AKP10 the webcam stays powered and enumerated, so it would be a
privacy switch that does nothing.

There is no **fan speed reading** and no **fan mode switch** (Super Silent, Dust Cleaning). The
kernel's `lenovo_wmi_other` driver registers no fan sensor on this BIOS, and the kernel's `fan_mode`
file is documented with four modes but has been reported to start the dust-cleaning routine for
every non-zero value on a similar IdeaPad, with no way to read the fan back. The embedded
controller's memory map in the BIOS names no fan-speed field, and reading the controller's bytes
while the fans spun up and down showed nothing that follows fan speed. A guessed byte shown as
"RPM" would be a made-up number, so nothing is shown.

On the tested machine there is no safe interface for **fan control** or
**CPU power limits (TDP)**: the firmware exposes neither through the kernel,
and the alternatives need raw EC or `/dev/mem` access. This project will not do
raw EC writes, BIOS changes or risky GPU overrides. For AMD GPU tuning see
[LACT](https://github.com/ilya-zlobintsev/LACT).

## How it is built

* `ideapad-control-core`: read-only sensor backends and the control logic.
  Every change is validated, written, **read back to verify**, and **rolled
  back** if the value did not stick.
* `ideapad-controld`: a small root daemon on the system bus. Reads are open;
  every write is checked against **polkit** (`org.ideapadcontrol.set-control`,
  admin authentication) and fails closed. It runs under a strict systemd
  sandbox, restores your saved settings at boot and records history.
* `ideapad-control`: command-line tool.
* `ideapad-control-gui`: the graphical app ([iced](https://iced.rs)).

`unsafe` code is forbidden workspace-wide.

## Install

Requires Rust, `power-profiles-daemon`, polkit and systemd.

```bash
cargo build --release
sudo ./packaging/install.sh --dry-run   # shows exactly what would change
sudo ./packaging/install.sh
```

**Arch Linux, prebuilt (no Rust needed):** download the package and its `.sha256` from the
[latest release](https://github.com/AnimeshMudit/ideapad-control/releases/latest), then:

```bash
sha256sum -c ideapad-control-*.pkg.tar.zst.sha256
sudo pacman -U ./ideapad-control-*.pkg.tar.zst
sudo systemctl enable --now ideapad-controld.service
```

**Arch Linux, from source:** a `PKGBUILD` is in [`packaging/arch/`](packaging/arch). Build and
install it with `makepkg -si`, then enable the service as above. Packages install to `/usr/bin`,
so remove any copy installed with `install.sh` first. (AUR submission is planned.)

Maintainers: `packaging/arch/build-release.sh [--ref <git-ref>] [--out <dir>]` builds the portable
release package (generic x86-64 code, no build-machine paths or package list inside) and writes a
`.sha256` next to it. It installs nothing.

The script install puts files in `/usr/local/bin`, plus one systemd unit, one D-Bus policy and
one polkit action. It never changes any hardware setting. Remove everything with:

```bash
sudo ./packaging/uninstall.sh           # add --purge to also delete saved settings and history
```

## Use

```bash
ideapad-control status                    # all readings (add --json)
ideapad-control controls                  # what can be changed and the allowed values
ideapad-control set profile balanced --dry-run
ideapad-control set profile balanced      # asks for authorization via polkit
ideapad-control auto on                   # maximum performance while plugged in (off to disable)
ideapad-control auto status
ideapad-control saver on 20              # battery saver at 20% (off to disable)
ideapad-control preset list              # built-in presets and yours
ideapad-control preset apply "Gaming"    # one authorization for the whole bundle (--dry-run to preview)
ideapad-control preset save "Gaming"     # store the current settings under a name
ideapad-control preset save Gaming profile=performance cpu-boost=on   # or define one by hand
ideapad-control preset delete "Gaming"
ideapad-control insights                 # energy used, time on battery, draw per profile, time left
ideapad-control insights --csv           # the hourly usage rows (35 days) as CSV
ideapad-control history --window 3600    # sensor samples from the last hour as CSV
ideapad-control toggle cpu-boost         # flip an on/off control (also: fn-lock, usb-charging, auto)
ideapad-control cycle profile            # next value (also: kbd-backlight, charge-type)
ideapad-control keybinds                 # your keyboard shortcuts (see below)
ideapad-control doctor                   # why something does not work (changes nothing, no root)
ideapad-control report                   # what this laptop exposes, to paste into an issue
```

### Keyboard shortcuts (Hyprland)

The **Shortcuts** page does three things:

- **This app's actions**: give a key combination to switching or cycling the power profile, toggling
  CPU boost, Fn lock, USB charging or auto power mode, stepping the keyboard backlight, choosing fast
  or standard charging, applying any of your presets, or opening the window. Battery conservation
  mode is deliberately not an action: it is a setting to choose on purpose, never one to flip with a
  stray key press.
- **Your own shortcuts**: run any command on a key (`SUPER + K` for a program you use), or take over a
  shortcut you already have, for example make `SUPER + W` open Firefox instead of Brave, or switch a
  shortcut off.
- **Everything Hyprland has bound**, with what each one does in plain words ("Go to workspace 3",
  "Turn the volume up", "Switch to the next window", "Lock the screen") instead of the opaque "Lua
  function" Hyprland reports. Hover a line for the technical detail behind it. Each row has
  **Change** (replace what it runs) and **Switch off**.

Your own Hyprland config is never edited. Everything is kept in `~/.config/ideapad-control/`, written
as a small Lua file and applied to the running session immediately. That file loads *after* your own
binds, which is how a change or a switch-off wins over yours; removing it hands the key back at the
next Hyprland reload (the page has a **Reload Hyprland** button, which also puts this app's shortcuts
back). To have them load at login, add this one line to your own config once (with Caelestia that is
`~/.config/caelestia/hypr-user.lua`); the page shows it with a copy button:

```lua
pcall(dofile, os.getenv("HOME") .. "/.config/ideapad-control/hyprland-binds.lua")
```

From the command line:

```bash
ideapad-control keybinds all lock                      # every Hyprland bind mentioning "lock", in plain words
ideapad-control keybinds all --details                 # ...with the technical detail under each
ideapad-control keybinds actions                       # this app's actions
ideapad-control keybinds set profile-cycle "SUPER + F5"
ideapad-control keybinds set preset:Gaming "SUPER + ALT + G"
ideapad-control keybinds add "SUPER + J" "whatrust --minimized" --name WhatRust
ideapad-control keybinds change "SUPER + W" "app2unit -- firefox" --name Firefox   # take over a bind
ideapad-control keybinds disable "SUPER + Return"      # switch a bind off
ideapad-control keybinds remove "SUPER + W"            # hand the key back (at the next reload)
```

`set` and `add` refuse a combination something else already uses (`--force` takes it over, and
`change` is the deliberate way to do it, remembering what it replaced). A bare key without a modifier
is refused too. Pass a command that has flags of its own as one quoted argument. The command runs as
you, through a shell, when you press the keys; pressing one of this app's actions that changes a
setting goes through the same authorization as the window does, remembered for a few minutes.

How the explanations work: Hyprland's Lua runtime keeps, for every bind, the function behind it. The
app asks it (read-only) for each function's arguments, or for its source file and line range, reads
those lines from your own config, and turns the ones it recognises (workspaces, windows, volume,
brightness, media, scratchpads, groups, resizing, the common programs and the desktop shell's own
actions) into a sentence. Anything it does not recognise is called "A custom action from your
Hyprland config" with its file and line, never shown as code; the technical form is always in the
hover text.

This was written and tested against Hyprland 0.57.2 with its Lua config (Caelestia), and needs
`hyprctl` on your path. Other versions and other compositors are untested or unsupported.

### Shell completions

Tab completion for bash, zsh and fish (commands, controls and their values, your preset names, the
shortcut actions) is installed with the package and by `packaging/install.sh`.

### When something does not work

Run `ideapad-control doctor`. It checks, in plain words, that the files are installed, that the
service is enabled, starts at boot and answers, that `power-profiles-daemon` is there, that the
service's sandbox is allowed to write the files this laptop's controls use, and that every
detected control can be read. Each problem comes with what to do about it, and the command exits
with status 1 if something has to be fixed, so it also works in scripts. If it points at something
the project should handle, open an issue with the output of `ideapad-control report` as well.

or open **IdeaPad Control** from your application menu.

### In the window

Five pages: **Overview** (the page it opens on: battery and temperatures right now, the power
profile, quick presets, whether the automatic modes are on, and anything that needs attention),
**Controls** (every setting), **Insights** (the charts, or every reading, one switch apart),
**Shortcuts** (My shortcuts, or All shortcuts, with a search box) and **Settings** (health checks,
about, the window's keys, what it remembers, and the details of this laptop).

- **What just happened** appears as a small card at the bottom right: green when it worked, red when
  it did not (with why), amber while it waits for you to authorize. A change to a control has an
  **Undo** button for a few seconds. Cards go away by themselves.
- **Presets that turn on conservation mode** (the battery then stops charging at about 60%) ask
  first.
- **If the background service is not running**, a banner under the top bar says what that switches
  off (auto power mode, the battery saver, the history). **Find out why** runs the same checks as
  `ideapad-control doctor` right there, and **Copy the start command** puts the usual fix on the
  clipboard.
- **Keys:** `Ctrl+1` to `Ctrl+5` switch pages, `/` jumps to the filter box on the Sensors and
  Shortcuts pages, `Esc` closes whatever is open (a question, an editor, the checks, the cards).
- **Remembered between runs:** the page you were on, the readings you pinned, and your appearance and motion choices
  (`~/.config/ideapad-control/gui`).
- **Plain language:** a small **?** next to a setting explains it in a sentence or two (hover it);
  **Settings** lists the same explanations as a glossary for anyone who cannot hover. Error messages
  say what to do ("You did not authorize the change, or the authorization window was closed"),
  not what the program saw. The first time you open the window a short card on the Overview points
  out the useful things; "Got it" hides it for good (Settings, Forget, brings it back).
- **Appearance:** dark (the default) or light, chosen in Settings and remembered. Both keep body text at
  4.5:1 contrast or better on every surface (a test checks it); the light one uses a deeper amber because the
  bright amber is too pale to read as text on white. It does not follow the system setting.
- **Motion:** pages and buttons fade and slide a little; Settings has a Reduced option that makes
  them change at once. Nothing animates while nothing is changing.
- **Icon:** the app has its own icon (`packaging/ideapad-control.svg`, the same bolt as the logo in the
  window), installed under `/usr/share/icons/hicolor` (launchers ignore icons under `/usr/local` unless that theme folder has
  an `index.theme`) and matched to its window by the application id.
- **Narrow windows:** the layout adapts, down to about 500 px wide, because tiled windows are often
  half a screen.

## Development

The daemon has a safe development mode: a private session bus, a **fake sysfs
tree** and an in-memory fake power profile. It never touches real hardware and
refuses to run as root.

```bash
mkdir -p /tmp/fake && cargo run -p ideapad-controld -- --dev --root /tmp/fake
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

CI runs those two on every push. The code has not been run through `rustfmt`, so there is no
formatting check.

## Prior art

Other projects cover parts of this space, and are worth a look:
[KVantage](https://www.mintlify.com/kosail/KVantage/introduction),
[LenovoLegionLinux](https://github.com/johnfanv2/LenovoLegionLinux) (Legion
laptops), the GNOME
[IdeaPad extension](https://github.com/laurento/gnome-shell-extension-ideapad),
[Cinnamon Vantage](https://cinnamon-spices.linuxmint.com/applets/view/395) and
[asusctl](https://github.com/flukejones/asusctl) (ASUS).

## License

MIT, see [LICENSE](LICENSE).

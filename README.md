# IdeaPad Control

A hardware control panel for Lenovo IdeaPad laptops on Linux, written in Rust.
It covers the everyday things Lenovo Vantage does on Windows: power profile,
battery charging limits, CPU boost, keyboard backlight and Fn lock, plus live
graphs and battery-wear tracking.

> **Not affiliated with Lenovo or AMD.** "Lenovo", "IdeaPad" and "Vantage" are
> trademarks of their owners. This project only talks to standard Linux kernel
> interfaces.

**Status: early (0.1).** Developed and tested on one machine only (IdeaPad
Slim 5 14AKP10, AMD Ryzen AI 7, CachyOS, Hyprland). Other IdeaPads that use the
mainline `ideapad-laptop` driver will probably work, but that is unverified.
Please report what you find.

## Screenshots

Captured from a real run on the tested machine (15-minute history window).

| Controls | Metrics | Sensors |
|---|---|---|
| ![Controls page](docs/screenshots/controls.png) | ![Metrics page](docs/screenshots/metrics.png) | ![Sensors page](docs/screenshots/sensors.png) |

## What it does

| Area | Control | Kernel interface |
|---|---|---|
| Power | Power profile (saver / balanced / performance) | `power-profiles-daemon` (`powerprofilesctl`) |
| Battery | Charge type (fast / standard / long life) | `power_supply/BAT*/charge_types` |
| Battery | Conservation mode | `ideapad-laptop` (`conservation_mode`) |
| CPU | Boost on/off | `cpufreq/boost` |
| Keyboard | Backlight level, Fn lock | LED class, `ideapad-laptop` (`fn_lock`) |

Also: one-click **presets**, a filterable **sensor browser**, and a background
**history recorder** (temperatures, power, battery charge for 24 h) with
**battery-wear tracking** over months. Controls the machine does not offer are
hidden or marked "not available".

### What it deliberately does not do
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

**Arch Linux:** a `PKGBUILD` is in [`packaging/arch/`](packaging/arch). Build and install it with
`makepkg -si`, then run `sudo systemctl enable --now ideapad-controld.service`. Packages install
to `/usr/bin`, so remove any copy installed with `install.sh` first. (AUR submission is planned.)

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
```

or open **IdeaPad Control** from your application menu.

## Development

The daemon has a safe development mode: a private session bus, a **fake sysfs
tree** and an in-memory fake power profile. It never touches real hardware and
refuses to run as root.

```bash
mkdir -p /tmp/fake && cargo run -p ideapad-controld -- --dev --root /tmp/fake
cargo test --workspace
```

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

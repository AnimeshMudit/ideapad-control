# UX audit (working document)

Method: every page rendered with the app's own `--screenshot` flag on the real machine (read-only),
at three simulated widths using the developer flag `--scale`. On the tested laptop (monitor scale
1.25) the captured window is 926 px wide, which is **about 740 logical pixels: what a half-screen
tile gets in Hyprland**. `--scale 1.45` stresses it (about 510), `--scale 0.75` widens it (about 990).
Contrast is calculated, not judged by eye (WCAG 2.x ratios; 4.5 is the guideline for body text).

## Findings

| # | Finding | Severity | Where it gets fixed |
|---|---|---|---|
| 1 | **Fixed in phase 1.** At ~740 px the Controls page breaks: two columns, headings wrap into thin strips, segmented controls squeeze their titles; at ~510 px text overlaps. Hyprland users tile windows, so this is a normal width, not an edge case. | high | phase 1 (responsive layout) |
| 2 | **Fixed in phase 1.** Metrics tiles crowd at narrow widths ("BATTERY HEALTH" collides with its dot). | medium | phase 1 |
| 3 | **Fixed in phase 1.** Faintest text colour was 3.3:1 on cards (guideline 4.5) and used ~19 times for real information; 11-13 px text ~115 times. | medium | phase 1 (done: new colours and a type scale) |
| 4 | **Fixed in phase 3.** "Supported controls" shows internal ids (`kbd-backlight`, `charge-type`). | medium | phase 4 |
| 5 | **Fixed in phase 1.** Quiet buttons ("Switch off", "Reload Hyprland", the X) look like plain text: no affordance. | medium | phase 1 |
| 6 | **Fixed in phase 4.** Jargon: Governor, Energy preference, Platform target, amd-pmf, BAT0 draw, "Health 101 %" (looks like a bug). No hover help outside Shortcuts. | medium | phase 4 |
| **Fixed in phase 2.** 7 | A stopped daemon is signalled only by a small pill in the corner; features silently stop. | high | phase 2 (banner + built-in checks) |
| **Fixed in phase 2.** 8 | Result of an action is one line of faint status text. | medium | phase 2 (toasts, undo) |
| **Fixed in phase 2.** 9 | Presets that change conservation mode apply with no warning. | medium | phase 2 (confirmation) |
| **Fixed in phase 2.** 10 | No in-app keyboard use; page, pins and filters are not remembered. | low-medium | phase 2 |
| **Fixed in phase 3.** 11 | The Shortcuts page is long (about 20 action rows plus up to 150 binds in one scroll). | medium | phase 3 (restructure), not started |
| 12 | Sensors, This laptop and Shortcuts hold up at ~740 px. | ok | none |

## Not covered
- Behaviour that depends on feel (animation speed, whether feedback is noticed) needs a person at the real window.
- The daemon-stopped state, the Shortcuts editor open, and Hyprland-not-running are checked in tests but were not part of this capture.
- Screen-reader support is limited by the toolkit (iced); not assessed.

## Phase 1 result
Re-captured at the same widths: at ~740 px Controls is one column with headings beside their controls and
Metrics cards wrap 3 + 2; at ~510 px headings and tiles stack with no overlap and the top bar takes two rows;
wide windows keep two columns. Text colours now measure 14.5 / 7.6 / 5.3 on a card (primary / secondary /
tertiary); every size is a named step of `theme::ty`.

## Phase 2 result
- A stopped service now shows a banner under the top bar, with the built-in checks and the start command.
- Each outcome is a toast (waiting / done / failed, auto-dismissing); a changed control offers Undo.
- Presets that turn conservation mode on ask before applying.
- Keys: Ctrl+1..5, `/`, Esc. The page and pins are remembered between runs.
- Verified by tests (318) and by screenshots of the toast, confirmation and banner states (`--demo`). **Not
  verified on real key presses, the real authorization prompt, or over several real runs** (persistence is
  covered by tests with a temporary folder): those need someone at the window.

## Phase 3 result
- Pages are now Overview, Controls, Insights, Shortcuts, Settings (five tabs, as before). Overview is new and opens first;
  Insights merges Metrics and Sensors behind a Charts / All readings switch; Settings holds This laptop, the checks, About,
  the window's keys and a Forget button. Old `--page` names and saved pages (metrics, sensors, laptop) still work.
- Each setting lives in one place: presets and the live snapshot moved from Controls to Overview.
- Shortcuts is split into My shortcuts / All shortcuts, with one search box that narrows whichever is showing; once the
  one-time setup is done it shrinks to a single status line.
- Supported controls show readable names. The top bar shows the laptop name and live readout only when there is room
  (found by a collision at about 1235 px during this phase).
- Verified by tests (331) and by screenshots of every new page at half-screen and wider widths. Not verified: how the new
  structure feels to use day to day.

## Phase 4 result
- One catalogue of plain-language explanations (`help.rs`, 19 terms) feeds both a hover "?" beside each setting and a
  glossary in Settings, so they cannot disagree; tests require every entry to be a complete sentence, short enough
  to hover, and free of unexplained plumbing words (sysfs, ACPI, polkit, D-Bus, daemon).
- Confusing labels renamed: Governor -> "CPU speed policy", Energy preference -> "Speed or saving", Platform target ->
  "Platform power mode", Health -> "Capacity" (with "60.8 Wh now, 60.0 Wh new", which shows why it can read above 100%).
  "Daemon" is "background service" everywhere a person reads it.
- Errors: raw messages are translated into what happened and what to do (not authorized, change not accepted, not
  supported, service not running, power-profiles-daemon missing); unknown text is passed through, not invented. A stale
  core message ("needs root until the daemon exists (Phase 3)") was corrected.
- First-run tips on the Overview, dismissible and remembered.
- Verified by tests (339) and screenshots (tips card, "?" marks, renamed tiles, Capacity card, glossary). Hover itself
  cannot be captured by the screenshot tool, so the hover cards were not seen; the glossary shows the same text.

## Phase 5 result
- The app has its own icon (an SVG of the amber bolt used in the window), the desktop entry points at it and its
  description no longer claims to control the GPU, and the window announces the same application id so launchers can pair
  them. `packaging/install.sh` installs and removes the icon; a test checks the three agree.
- Motion review: animation is limited to page fades and selection glows, and the window only requests frames while
  something is moving (idle cost is nil). A **Reduce motion** choice in Settings makes both instant, and is remembered.
  The system's own "reduce animations" preference is not read: on a tiling-compositor desktop there is no single place
  to read it from, so the choice lives in the app.
- README screenshots replaced with the five current pages, captured with the app's own flag and a throwaway home
  folder (no local paths or personal shortcuts), at the half-screen tile width.

## Phase 6 result
- The icon was missing from launchers such as Caelestia's: `packaging/install.sh` put it under `/usr/local/share/icons/hicolor`,
  which has no `index.theme`, so Qt-based launchers skipped it. It now installs to `/usr/share/icons/hicolor`, the old copy is
  removed on install and uninstall, and the icon cache is refreshed.
- **A light theme, after all.** Phase 5 skipped it as too much work for too little use; that was the wrong call for the person
  using the app. Colours are now two palettes (`theme::DARK`, `theme::LIGHT`) read through `theme::col()`, and Settings has an
  **Appearance** choice (Dark | Light), remembered as `theme=light` in `~/.config/ideapad-control/gui`. The light palette is warm
  paper with a deeper amber, since the bright amber is about 2:1 on white.
- Verified by tests (the palettes are checked for 4.5:1 text contrast on the page, card, inset, hover and tile surfaces, for the
  accent colours as text, and for button text on amber, and the choice is shown to persist) and by in-app screenshots of all five
  pages in light. Not done: following the system's light/dark preference (there is no single place to read it on a tiling desktop).
- **Packaging fix (security).** Packages made by `build-release.sh` up to 0.1.9-1 (and the releases from 0.1.5) recorded every file as
  owned by the builder's uid, not root, because the repack step unpacks as a normal user. Installed, that made the daemon binary, its
  unit file and the polkit policy writable by an ordinary user, and the daemon runs as root. The script now forces root ownership and
  refuses to produce a package with any other owner; 0.1.9-2 is the first correct package. Installs from `packaging/install.sh` were
  never affected. If you installed an older package, reinstall the 0.1.9-2 one (or run `sudo chown -R root:root` on the files
  `pacman -Ql ideapad-control` lists as files).
- **Screenshots retaken full screen** (1920x1200, the wide two-column layout) on an otherwise empty workspace, with the app's own
  `--screenshot` flag run fullscreen, a throwaway home folder and `--demo clean`. The README was rewritten shorter: tables and
  bullets instead of paragraphs, same facts.
- **Smoother motion.** Segmented choices and the top-bar tabs now have one pill that slides to the chosen option (its place follows
  the per-option highlight that was already eased, so no new state), instead of each option fading on its own. Mouse-wheel scrolling
  was iced's fixed 60 px jump per notch; a transparent layer over the page now takes the wheel and eases the page toward a target
  (about 110 px a notch, scaled to the window, settling in about a fifth of a second). Touchpad pixel deltas are applied as they
  come, since the compositor already smooths them. Reduced motion makes both instant. Verified by tests of the scroll model and
  the pill geometry, and screenshots of the resting states at full, half and stacked widths. Not verified: how it feels under a
  real wheel; the constants (`smooth::TAU`, the notch size) are in one place to tune.

#!/usr/bin/env bash
# Install IdeaPad Control (CLI + root daemon) system-wide.
#
#   sudo ./packaging/install.sh              install and start the service
#   sudo ./packaging/install.sh --no-start   install files only, do not start
#        ./packaging/install.sh --dry-run    print what would happen, change nothing
#
# Installing does NOT change any hardware setting. The daemon only applies a
# setting when someone asks it to (and re-applies saved ones at boot).
# Undo everything with ./packaging/uninstall.sh.
set -euo pipefail

usage() { sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

DRY=0
START=1
for arg in "$@"; do
  case "$arg" in
    --dry-run)  DRY=1 ;;
    --no-start) START=0 ;;
    -h|--help)  usage; exit 0 ;;
    *) echo "unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(dirname "$HERE")
# DESTDIR stages files into a directory instead of the live system (used for
# testing). In that mode nothing is started and root is not needed.
DESTDIR=${DESTDIR:-}
# shellcheck source=files.sh
. "$HERE/files.sh"

say()  { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die()  { printf 'error: %s\n' "$*" >&2; exit 1; }
# Run a command, or just show it in --dry-run.
run()  { if ((DRY)); then printf '+ %s\n' "$*"; else "$@"; fi; }
live() { [ -z "$DESTDIR" ]; }   # touching the real system?

# ---------------------------------------------------------------- preflight
if live && ((!DRY)) && [ "$EUID" -ne 0 ]; then
  die "needs root to install system files. Re-run with: sudo $0 $*"
fi

for f in "${FILES[@]}"; do
  IFS='|' read -r src _ _ <<<"$f"
  src=${src//@BIN@/$REPO/target/release}
  case "$src" in /*) ;; *) src="$HERE/$src" ;; esac
  [ -f "$src" ] || die "missing $src
       Build first, as your normal user (not root):  cargo build --release"
done

if live; then
  command -v systemctl >/dev/null || die "systemd is required (systemctl not found)"
  command -v busctl    >/dev/null || die "busctl not found (needed to check the daemon)"
  command -v pkaction  >/dev/null || die "polkit is required: without it every write is denied"
  command -v powerprofilesctl >/dev/null || warn "power-profiles-daemon not found; the 'profile' control will be unavailable"
  systemctl is-active --quiet dbus.service || warn "dbus.service is not reported active"
fi

# ----------------------------------------------- show state before changing
if live; then
  say "Current settings (the install will not change these):"
  say "  conservation mode : $(cat /sys/bus/platform/devices/VPC2004:00/conservation_mode 2>/dev/null || echo 'n/a')  (1 = on)"
  say "  power profile     : $(powerprofilesctl get 2>/dev/null || echo 'n/a')"
  say ""
fi

# ------------------------------------------------------------- copy files
OWNER=()
live && OWNER=(-o root -g root)   # staging runs unprivileged, so only set owner on a live install

say "Installing files${DESTDIR:+ into $DESTDIR}:"
for f in "${FILES[@]}"; do
  IFS='|' read -r src dst mode <<<"$f"
  src=${src//@BIN@/$REPO/target/release}
  case "$src" in /*) ;; *) src="$HERE/$src" ;; esac
  say "  $dst"
  run install -D -m "$mode" "${OWNER[@]}" "$src" "$DESTDIR$dst"
done

for l in "${LEGACY[@]}"; do
  if [ -e "$DESTDIR$l" ]; then
    say "  removing old $l"
    run rm -f -- "$DESTDIR$l"
  fi
done

if ! live; then
  say ""
  say "Staged into $DESTDIR (nothing started, no system changes)."
  exit 0
fi

# -------------------------------------------------- activate on the system
refresh_icon_cache

say ""
say "Reloading systemd and D-Bus configuration..."
run systemctl daemon-reload
# dbus-broker and dbus-daemon both honour reload on the dbus.service alias.
run systemctl reload dbus.service || warn "could not reload D-Bus; new bus policy applies after a reboot"

if ((!START)); then
  say ""
  say "Installed, not started (--no-start). Start it with:"
  say "  sudo systemctl enable --now $SERVICE"
  exit 0
fi

say "Starting $SERVICE..."
# On a re-install the old daemon is still running the previous binary; restart it
# so the new one takes effect. (No-op if it isn't running yet.)
run systemctl try-restart "$SERVICE"
run systemctl enable --now "$SERVICE"

if ((DRY)); then
  say ""
  say "(dry run: nothing was changed)"
  exit 0
fi

# ------------------------------------------------------------------ verify
ok=0
for _ in 1 2 3 4 5 6 7 8 9 10; do
  if busctl --system call org.ideapadcontrol.Daemon1 /org/ideapadcontrol/Daemon1 org.ideapadcontrol.Daemon1 List >/dev/null 2>&1; then
    ok=1; break
  fi
  sleep 0.5
done

if ((!ok)); then
  warn "the daemon did not answer on the system bus. Disabling it again."
  systemctl disable --now "$SERVICE" || true
  say "Diagnose with:  journalctl -u $SERVICE -b --no-pager | tail -30"
  say "Remove files with:  sudo $HERE/uninstall.sh"
  exit 1
fi

cat <<EOF

Installed and running.

Open the app:  IdeaPad Control in your app menu, or run: ideapad-control-gui

Or use the command line (read-only first):
  ideapad-control controls
  ideapad-control set conservation on --dry-run

A real change (asks polkit; you should get a password prompt):
  ideapad-control set conservation on
  ideapad-control set conservation off      # put it back

Logs:       journalctl -u $SERVICE -f
Remove all: sudo $HERE/uninstall.sh      (add --purge to also delete saved settings)
EOF

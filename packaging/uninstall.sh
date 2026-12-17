#!/usr/bin/env bash
# Remove IdeaPad Control from the system. Removes exactly the files listed in files.sh.
#
#   sudo ./packaging/uninstall.sh            stop the service, delete installed files
#   sudo ./packaging/uninstall.sh --purge    also delete saved settings (/var/lib/ideapad-control)
#        ./packaging/uninstall.sh --dry-run  print what would happen, change nothing
#
# This does NOT revert hardware settings you changed (battery conservation mode
# lives in your laptop's firmware and persists). To put them back first, run:
#   ideapad-control set conservation off
#   ideapad-control set profile balanced
set -euo pipefail

usage() { sed -n '2,12p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

DRY=0
PURGE=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY=1 ;;
    --purge)   PURGE=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown option: $arg" >&2; usage >&2; exit 2 ;;
  esac
done

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
DESTDIR=${DESTDIR:-}
# shellcheck source=files.sh
. "$HERE/files.sh"

say()  { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die()  { printf 'error: %s\n' "$*" >&2; exit 1; }
run()  { if ((DRY)); then printf '+ %s\n' "$*"; else "$@"; fi; }
live() { [ -z "$DESTDIR" ]; }

if live && ((!DRY)) && [ "$EUID" -ne 0 ]; then
  die "needs root. Re-run with: sudo $0 $*"
fi

# Every path we delete must be an absolute path from files.sh; refuse anything else.
case "$STATE_DIR" in /var/lib/ideapad-control) ;; *) die "unexpected STATE_DIR '$STATE_DIR'" ;; esac

if live; then
  say "Settings as they are right now (uninstall will not change them):"
  say "  conservation mode : $(cat /sys/bus/platform/devices/VPC2004:00/conservation_mode 2>/dev/null || echo 'n/a')  (1 = on)"
  say "  power profile     : $(powerprofilesctl get 2>/dev/null || echo 'n/a')"
  say ""
  say "Stopping $SERVICE..."
  # Ignore errors: it may already be stopped, disabled or never have been installed.
  run systemctl disable --now "$SERVICE" 2>/dev/null || true
fi

say "Removing files${DESTDIR:+ from $DESTDIR}:"
for f in "${FILES[@]}"; do
  IFS='|' read -r _ dst _ <<<"$f"
  case "$dst" in /*) ;; *) die "refusing non-absolute path '$dst'" ;; esac
  if [ -e "$DESTDIR$dst" ]; then
    say "  $dst"
    run rm -f -- "$DESTDIR$dst"
  else
    say "  $dst (already gone)"
  fi
done

for l in "${LEGACY[@]}"; do
  [ -e "$DESTDIR$l" ] && { say "  $l (old location)"; run rm -f -- "$DESTDIR$l"; }
done

if ((PURGE)); then
  say "Deleting saved settings: $STATE_DIR"
  # STATE_DIR was checked above to be exactly /var/lib/ideapad-control, so this path can never collapse to "/".
  run rm -rf -- "$DESTDIR$STATE_DIR"
else
  [ -d "$DESTDIR$STATE_DIR" ] && say "Kept saved settings in $STATE_DIR (use --purge to delete)."
fi

if live; then
  refresh_icon_cache
  run systemctl daemon-reload
  run systemctl reload dbus.service || warn "could not reload D-Bus; the old bus policy lingers until reboot"
fi

if ((DRY)); then say ""; say "(dry run: nothing was changed)"; else say ""; say "Done."; fi

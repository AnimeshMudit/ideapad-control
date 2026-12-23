# Shared by install.sh and uninstall.sh so the two can never disagree about
# what gets installed. Sourced, not executed.
#
# Each entry:  source | destination | mode
# `@BIN@` is replaced with the release build directory by install.sh.

STATE_DIR=/var/lib/ideapad-control
SERVICE=ideapad-controld.service

FILES=(
  "@BIN@/ideapad-control|/usr/local/bin/ideapad-control|0755"
  "@BIN@/ideapad-controld|/usr/local/bin/ideapad-controld|0755"
  "@BIN@/ideapad-control-gui|/usr/local/bin/ideapad-control-gui|0755"
  "ideapad-control.desktop|/usr/share/applications/ideapad-control.desktop|0644"
  "ideapad-control.svg|/usr/share/icons/hicolor/scalable/apps/ideapad-control.svg|0644"
  "ideapad-controld.service|/etc/systemd/system/ideapad-controld.service|0644"
  "ideapad-control-notify.service|/etc/systemd/user/ideapad-control-notify.service|0644"
  "org.ideapadcontrol.Daemon1.conf|/etc/dbus-1/system.d/org.ideapadcontrol.Daemon1.conf|0644"
  "org.ideapadcontrol.policy|/usr/share/polkit-1/actions/org.ideapadcontrol.policy|0644"
  "completions/ideapad-control.bash|/usr/local/share/bash-completion/completions/ideapad-control|0644"
  "completions/_ideapad-control|/usr/local/share/zsh/site-functions/_ideapad-control|0644"
  "completions/ideapad-control.fish|/usr/local/share/fish/vendor_completions.d/ideapad-control.fish|0644"
)

# Where earlier versions put things. Removed on install and uninstall.
# (The icon used to live under /usr/local, whose hicolor tree has no
# index.theme, so launchers such as Caelestia ignored it.)
LEGACY=(
  "/usr/local/share/icons/hicolor/scalable/apps/ideapad-control.svg"
)

# Refresh the icon cache so launchers notice a new or removed icon. Live only.
refresh_icon_cache() {
  if command -v gtk-update-icon-cache >/dev/null 2>&1 && [ -f /usr/share/icons/hicolor/index.theme ]; then
    run gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || warn "could not refresh the icon cache"
  fi
}

#!/bin/sh
# Checks a bundle from build.sh without running it or fetching its runtime:
# it installs into a scratch directory with --no-deps, and what it installed
# is looked at.
#
#   flatpak/check.sh BINARY ARCH BUNDLE
set -eu

[ $# -eq 3 ] || { echo "usage: $0 BINARY ARCH BUNDLE" >&2; exit 2; }
binary=$1 arch=$2 bundle=$3
id=dev.abadima.Parousia

FLATPAK_USER_DIR=$(mktemp -d)
export FLATPAK_USER_DIR
trap 'rm -rf "$FLATPAK_USER_DIR"' EXIT

flatpak --user install -y --noninteractive --no-deps "$bundle"

permissions=$(flatpak --user info --show-permissions "$id")
for needed in "shared=network;" "org.kde.StatusNotifierWatcher=talk" "org.freedesktop.Notifications=talk" \
  "org.kde.StatusNotifierItem-2-1=own" "xdg-run/app/com.discordapp.Discord"; do
  printf '%s\n' "$permissions" | grep -Fq "$needed" || { echo "the Flatpak lacks $needed" >&2; exit 1; }
done

for file in "applications/$id.desktop" "icons/hicolor/scalable/apps/$id.svg"; do
  [ -s "$FLATPAK_USER_DIR/exports/share/$file" ] || { echo "the Flatpak did not export $file" >&2; exit 1; }
done

# What it holds is the binary it was given, and it is the architecture asked for.
cmp "$binary" "$FLATPAK_USER_DIR/app/$id/$arch/stable/active/files/bin/Parousia-Desktop"
echo "the Flatpak is as expected"

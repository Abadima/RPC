#!/bin/sh
# Packages release binaries as Flatpak bundles, with `flatpak` alone: the
# binaries are static, so there is nothing for flatpak-builder to build.
#
#   flatpak/build.sh [--sign] OUT_DIR ARCH=BINARY...    (x86_64=parousia-desktop-linux-x86_64 ...)
#
# OUT_DIR gets `parousia-desktop-linux-ARCH.flatpak` for each. The bundles name
# Flathub as the source of their runtime, so installing one fetches the
# Freedesktop runtime when it isn't there yet.
#
# With --sign, the update path is made too. Every commit and the repository's
# summary are signed with the secret key in the current gpg keyring
# ($GNUPGHOME), which has to be the one `parousia.gpg` is the public half of, and
# OUT_DIR/site gets what a web server serves at `repo-url`'s parent: `repo/`
# (an OSTree repository, static files) and the `.flatpakref` and `.flatpakrepo`
# that install from it. The bundles then add that repository as a remote that
# trusts only that key, so `flatpak update` follows it, and are made from the
# repository's commits. It is made fresh each time and holds only these
# binaries: an older install fetches the newest files whole, and nothing here is
# state to keep. Nightly builds don't sign, so a nightly never "updates" to a
# release.
#
# PAROUSIA_FLATPAK_URL and PAROUSIA_FLATPAK_KEYS replace `repo-url` and
# `parousia.gpg`, which is how check-update.sh tries all this with a key that
# isn't Parousia's.
set -eu

sign=
if [ "${1:-}" = "--sign" ]; then sign=1; shift; fi
[ $# -ge 2 ] || { echo "usage: $0 [--sign] OUT_DIR ARCH=BINARY..." >&2; exit 2; }
out=$1
shift

here=$(cd "$(dirname "$0")" && pwd)
id=dev.abadima.Parousia
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

repo=$work/repo
sign_options=
if [ -n "$sign" ]; then
  url=${PAROUSIA_FLATPAK_URL:-$(cat "$here/repo-url")}
  keys=${PAROUSIA_FLATPAK_KEYS:-$here/parousia.gpg}
  home=${GNUPGHOME:-$HOME/.gnupg}
  [ -s "$keys" ] || { echo "no signing key at $keys (made once, as .github/CONTRIBUTING.md says)" >&2; exit 1; }

  fingerprint() { awk -F: '/^fpr/ { print $10; exit }'; }
  wanted=$(gpg --batch --show-keys --with-colons "$keys" | fingerprint)
  signing=$(gpg --batch --homedir "$home" --list-secret-keys --with-colons | fingerprint)
  [ -n "$signing" ] || { echo "no secret key in $home to sign with" >&2; exit 1; }
  [ "$wanted" = "$signing" ] || { echo "the signing key ($signing) is not the one in $keys ($wanted)" >&2; exit 1; }

  repo=$out/site/repo
  [ ! -e "$repo" ] || { echo "$repo exists already" >&2; exit 1; }
  mkdir -p "$out/site"
  sign_options="--gpg-sign=$signing --gpg-homedir=$home"
fi

for entry in "$@"; do
  arch=${entry%%=*} binary=${entry#*=}
  case "$arch" in x86_64 | aarch64) ;; *) echo "unknown architecture in $entry" >&2; exit 2 ;; esac

  tree=$work/tree-$arch
  mkdir -p "$tree/files/bin" "$tree/export/share/applications" "$tree/export/share/icons/hicolor/scalable/apps"
  install -m 755 "$binary" "$tree/files/bin/Parousia-Desktop"
  cp "$here/$id.desktop" "$tree/export/share/applications/"
  cp "$here/../assets/parousia.svg" "$tree/export/share/icons/hicolor/scalable/apps/$id.svg"
  sed "s/@ARCH@/$arch/g" "$here/metadata" > "$tree/metadata"
  # shellcheck disable=SC2086  # two words each, no spaces inside
  flatpak build-export --arch="$arch" $sign_options "$repo" "$tree" stable
done

[ -z "$sign" ] || flatpak build-update-repo --gpg-sign="$signing" --gpg-homedir="$home" "$repo"

for entry in "$@"; do
  arch=${entry%%=*}
  set -- --arch="$arch" --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo
  [ -z "$sign" ] || set -- "$@" --repo-url="$url" --gpg-keys="$keys"
  flatpak build-bundle "$@" "$repo" "$out/parousia-desktop-linux-$arch.flatpak" "$id" stable
done

if [ -n "$sign" ]; then
  key=$(base64 -w0 "$keys")
  cat > "$out/site/$id.flatpakref" <<REF
[Flatpak Ref]
Title=Parousia Desktop
Name=$id
Branch=stable
Url=$url
SuggestRemoteName=parousia
IsRuntime=false
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
GPGKey=$key
REF
  cat > "$out/site/parousia.flatpakrepo" <<REF
[Flatpak Repo]
Title=Parousia
Url=$url
Homepage=https://parousia.abadima.dev
GPGKey=$key
REF
fi

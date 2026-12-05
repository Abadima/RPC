#!/bin/sh
# Checks the update path end to end, with a key made for the check and a web
# server on loopback: installs version 1 from a bundle, publishes version 2 as
# a fresh repository, and `flatpak update` has to bring it. A repository signed
# by any other key must be refused.
#
#   flatpak/check-update.sh BINARY ARCH
#
# It only installs into a scratch directory (--no-deps), so nothing runs and no
# runtime is fetched.
set -eu

[ $# -eq 2 ] || { echo "usage: $0 BINARY ARCH" >&2; exit 2; }
binary=$1 arch=$2
here=$(cd "$(dirname "$0")" && pwd)
id=dev.abadima.Parousia

work=$(mktemp -d)
server=
cleanup() {
  [ -z "$server" ] || kill "$server" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT

# A key is made per name; the keyring in use is the one just made.
newkey() {
  GNUPGHOME=$work/gnupg-$1
  export GNUPGHOME
  mkdir -m 700 "$GNUPGHOME"
  gpg --batch --quiet --passphrase '' --quick-generate-key "Parousia Flatpak check $1" ed25519 sign never
  gpg --batch --export > "$work/$1.gpg"
}

# Version 1 is the binary given, version 2 the same with a byte more.
cp "$binary" "$work/v1"
{ cat "$binary"; printf '2'; } > "$work/v2"
chmod +x "$work/v1" "$work/v2"

# The "release" key, and a bundle of version 1 that follows the server below.
newkey real
newkey other
export PAROUSIA_FLATPAK_URL=http://127.0.0.1:0/repo

(mkdir -p "$work/www" && cd "$work/www" && python3 -u -m http.server 0 --bind 127.0.0.1 > "$work/server.log" 2>&1 & echo $! > "$work/server.pid")
server=$(cat "$work/server.pid")
port=
for _ in $(seq 1 50); do
  port=$(sed -n 's/.*port \([0-9][0-9]*\).*/\1/p' "$work/server.log" | head -n 1)
  [ -z "$port" ] || break
  sleep 0.1
done
[ -n "$port" ] || { echo "the web server did not start" >&2; cat "$work/server.log" >&2; exit 1; }
export PAROUSIA_FLATPAK_URL=http://127.0.0.1:$port/site/repo

publish() { # publish NAME BINARY KEY: the repository of that version, signed by KEY
  GNUPGHOME=$work/gnupg-$3 PAROUSIA_FLATPAK_KEYS=$work/$3.gpg "$here/build.sh" --sign "$work/$1" "$arch=$2"
}

publish one "$work/v1" real
mkdir -p "$work/www/site"
cp -r "$work/one/site/." "$work/www/site/"

FLATPAK_USER_DIR=$work/user
export FLATPAK_USER_DIR
unset GNUPGHOME
flatpak --user install -y --noninteractive --no-deps "$work/one/parousia-desktop-linux-$arch.flatpak"
installed=$FLATPAK_USER_DIR/app/$id/$arch/stable/active/files/bin/Parousia-Desktop
cmp "$work/v1" "$installed"

# The remote the bundle added is the repository, and it checks signatures.
flatpak --user remotes --columns=name,url | grep -F "$PAROUSIA_FLATPAK_URL" > /dev/null \
  || { echo "the bundle did not add the repository as a remote" >&2; exit 1; }
flatpak --user update -y --noninteractive --no-deps "$id" > "$work/same.log" 2>&1 \
  || { cat "$work/same.log" >&2; exit 1; }
cmp "$work/v1" "$installed"

# A repository signed by someone else is not followed, whatever it holds. Flatpak
# may call that "nothing to update", so what counts is what stayed installed.
publish evil "$work/v2" other
rm -rf "$work/www/site/repo"
cp -r "$work/evil/site/repo" "$work/www/site/repo"
flatpak --user update -y --noninteractive --no-deps "$id" > "$work/evil.log" 2>&1 || true
cmp "$work/v1" "$installed" || { echo "an update signed by another key was installed" >&2; cat "$work/evil.log" >&2; exit 1; }

# The real one is, as a repository that never held version 1.
publish two "$work/v2" real
rm -rf "$work/www/site/repo"
cp -r "$work/two/site/repo" "$work/www/site/repo"
flatpak --user update -y --noninteractive --no-deps "$id" > "$work/update.log" 2>&1 \
  || { cat "$work/update.log" >&2; exit 1; }
cmp "$work/v2" "$installed"

# Someone who never had the bundle installs from the website's two files.
base=http://127.0.0.1:$port/site
FLATPAK_USER_DIR=$work/fresh
flatpak --user install -y --noninteractive --no-deps "$base/$id.flatpakref" > "$work/ref.log" 2>&1 \
  || { cat "$work/ref.log" >&2; exit 1; }
cmp "$work/v2" "$FLATPAK_USER_DIR/app/$id/$arch/stable/active/files/bin/Parousia-Desktop"
FLATPAK_USER_DIR=$work/fresh2
flatpak --user remote-add parousia "$base/parousia.flatpakrepo"
flatpak --user remote-ls --app parousia | grep -F "$id" > /dev/null \
  || { echo "the repository does not list $id" >&2; exit 1; }
echo "updates arrive, and only the release key's"

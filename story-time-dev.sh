#!/usr/bin/env bash
# story-time-dev.sh: build Story Time from this copy of the source and open it, on Linux or macOS.
#
# The app keeps running when you close the terminal. It opens the same bookshelf as an installed Story Time would, and
# is a finished copy, so changing the source or updating it doesn't touch an app that's open: close it and run this
# again. The first build takes several minutes; later ones only build what changed.
set -euo pipefail

here="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"
target="${CARGO_TARGET_DIR:-$here/target}"
app="$target/debug/story-time-desktop"
log="$target/story-time-dev.log"

fail() {
  printf '%s\n' "$@" >&2
  exit 1
}

for tool in cargo npm; do
  command -v "$tool" >/dev/null ||
    fail "Building Story Time needs $tool, which isn't installed." 'README.md lists what to install, under "Running it".'
done
if [ "$(uname)" = Linux ] && ! pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
  fail "Building Story Time needs the WebKitGTK 4.1 development package, which isn't installed." \
    'README.md has the command that installs it, under "Running it".'
fi

running="$(ps -A -ww -o command=)"
if grep -Fxq -- "$app" <<<"$running"; then
  fail "Story Time is already open from this folder. Close it, then run this again to open the newest build."
fi

cd "$here/apps/desktop"
if [ ! -e node_modules/.package-lock.json ] || [ package-lock.json -nt node_modules/.package-lock.json ]; then
  npm ci
fi
npm run tauri build -- --debug --no-bundle

# In a session of its own where there's setsid (macOS has none), and with the terminal's hang-up ignored either way.
detach=(nohup)
if command -v setsid >/dev/null; then
  detach=(setsid nohup)
fi
cd "$HOME"
"${detach[@]}" "$app" >"$log" 2>&1 </dev/null &
pid=$!

# Long enough to notice an app that can't start, such as one with no screen to open on.
sleep 2
if ! kill -0 "$pid" 2>/dev/null; then
  fail "Story Time closed as soon as it opened. It said:" "$(tail -n 20 "$log")"
fi
echo "Story Time is open. You can close this terminal. Anything the app reports goes to $log"

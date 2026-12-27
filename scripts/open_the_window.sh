#!/usr/bin/env bash
# open_the_window.sh <folder of a package>: starts the packaged game for real, as its first player does (T03-114).
#
# `--help` opens no window, so 0.1.0 went out with a Linux program that started on hardly any Linux. This draws some pictures
# in the window (`--smoke-frames`), and then starts the game without its data: the page that asks for the game's folder has to
# come up and stay. It needs a desktop: on Linux run it under `xvfb-run` or with WAYLAND_DISPLAY set.
set -euo pipefail

try="$(mktemp -d)"
cp -r "$1/." "${try}/"
app="${try}/ss2-app"
if [ -e "${app}.exe" ]; then app="${app}.exe"; fi
log="${try}/ss2-data/logs/ss2-app.log"
# Nobody is there to press Enter.
export SS2_NO_PAUSE=1

echo "== 60 pictures in the window"
"${app}" --smoke-frames 60

echo "== the first start"
"${app}" --portable > "${try}/said.txt" 2>&1 &
game=$!
drawing=""
for _ in $(seq 60); do
  if ! kill -0 "${game}" 2>/dev/null; then break; fi
  # The line that names the graphics card comes when the window is there.
  if grep -q "GPU: " "${log}" 2>/dev/null; then drawing=yes; break; fi
  sleep 1
done
sleep 5
if [ -z "${drawing}" ] || ! kill -0 "${game}" 2>/dev/null; then
  cat "${try}/said.txt"
  echo "::error::the game does not start"
  exit 1
fi
kill "${game}"
wait "${game}" || true
grep -m 5 "first-run\|GPU: \|audio" "${log}"
if grep -q "panicked" "${try}/said.txt"; then
  cat "${try}/said.txt"
  echo "::error::the game stopped with an error"
  exit 1
fi
echo "== it starts"

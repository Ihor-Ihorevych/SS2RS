# Sourced by apk_in_an_emulator.sh, whose functions it uses: the two ways a player gives the app the game's files (T03-125).
# shellcheck shell=bash

# Our own pages are pictures, so Android's tool cannot find their buttons: a tap at a share (in thousandths) of the screen.
tap_at() {
  local wide high size
  size=$(adb shell wm size | tr -d '\r' | grep -oE "[0-9]+x[0-9]+" | tail -1)
  # The game lies on its side.
  wide=${size#*x} high=${size%x*}
  if [ "${wide}" -lt "${high}" ]; then size=${wide} wide=${high} high=${size}; fi
  adb shell input tap $((wide * $1 / 1000)) $((high * $2 / 1000))
}
# see <name>: keeps what is on the screen, for the one who looks into a failure.
see() {
  adb exec-out screencap -p > "${out}/$1.png"
  screen > "${out}/$1.xml"
}
fresh_start() {
  adb shell pm clear "${package}" > /dev/null
  sleep 2
  adb logcat -c || true
  start
  within 90 logged "first-run" || fail "the first screen did not come up"
  sleep 6
  if shows "Got it"; then tap "Got it"; sleep 2; fi
}
game="/sdcard/Download/My games/Serious Sam 2"

echo "== the game's folder, inside another one in Download"
python3 "${here}/made_up_install.py" "${out}/made-up" 300
adb shell "mkdir -p '${game}'"
adb push "${out}/made-up/." "${game}/" > /dev/null
rm -rf "${out}/made-up"
adb shell "ls -l '${game}'"

echo "== allow access, and the game is found where it lies"
fresh_start
tap_at 500 620
sleep 5
see access
if [ "${api}" -ge 30 ]; then
  tap "Allow access to manage all files"
  sleep 2
  see access-given
  adb shell input keyevent KEYCODE_BACK
else
  tap "Allow"
fi
if ! within 40 logged "an install was found in place"; then see not-found; fail "the game's folder was not found"; fi
sleep 10
see found
adb logcat -d -s SS2RS:* | tee "${out}/found.txt" | grep -E "install|folder| W | E " | tail -15 || true

echo "== choose the folder, and it is copied"
fresh_start
tap_at 500 755
sleep 6
see picker
adb shell dumpsys activity activities | tr -d '\r' | grep -m 1 -iE "documentsui" || fail "the folder picker did not open"

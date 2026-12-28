# Sourced by apk_in_an_emulator.sh, whose functions it uses: the two ways a player gives the app the game's files (T03-125).
# shellcheck shell=bash

# see <name>: keeps what is on the screen, for the one who looks into a failure.
see() {
  adb exec-out screencap -p > "${out}/$1.png"
  screen > "${out}/$1.xml"
}
# What Android itself puts over us, and the button that takes it away: a hint, and on Android 8 its own system bar's crash.
clear_the_way() {
  tap "Got it" || true
  if shows "System UI has stopped"; then
    echo "(Android's own system bar crashed)"
    adb logcat -d -b crash | grep -vE "^-" | head -12
    tap "Close app" || true
    sleep 3
  fi
}
fresh_start() {
  adb shell am force-stop "${package}"
  adb shell pm clear "${package}" > /dev/null
  # Clearing its data takes no permission away.
  if [ "${api}" -ge 30 ]; then
    adb shell appops set "${package}" MANAGE_EXTERNAL_STORAGE default
  else
    adb shell pm revoke "${package}" android.permission.READ_EXTERNAL_STORAGE || true
  fi
  sleep 2
  adb logcat -c || true
  start
  within 90 logged "first-run" || fail "the first screen did not come up"
  sleep 6
  clear_the_way
}
# into <folder>: opens it in the system's picker, scrolling down to it.
into() {
  for _ in 1 2 3 4 5 6 7 8; do
    if tap "$1"; then sleep 3; return; fi
    adb shell input swipe $((wide / 2)) $((high * 7 / 10)) $((wide / 2)) $((high * 4 / 10)) 400
    sleep 2
  done
  see lost
  screen | grep -oE 'text="[^"]+"' | head -30
  fail "the folder picker does not show \"$1\""
}
size=$(adb shell wm size | tr -d '\r' | grep -oE "[0-9]+x[0-9]+" | tail -1)
# The game lies on its side.
wide=${size#*x} high=${size%x*}
if [ "${wide}" -lt "${high}" ]; then size=${wide} wide=${high} high=${size}; fi
# Our own pages are pictures, so Android's tool cannot find their buttons: a tap at a share (in thousandths) of the screen.
tap_at() { adb shell input tap $((wide * $1 / 1000)) $((high * $2 / 1000)); }

game="/sdcard/Download/My games/Serious Sam 2"
copy="/sdcard/Android/data/${package}/files/game-data"

echo "== the game's folder, inside another one in Download"
python3 "${here}/made_up_install.py" "${out}/made-up" 300
adb shell "mkdir -p '${game}'"
adb push "${out}/made-up/." "${game}/" > /dev/null
rm -rf "${out}/made-up"
adb shell "df -h /sdcard | tail -1; ls '${game}'"

echo "== allow access, and the game is found where it lies"
fresh_start
tap_at 500 620
sleep 5
clear_the_way
see access
if [ "${api}" -ge 30 ]; then
  tap "Allow access to manage all files" || fail "Android's page for the permission did not open"
  sleep 2
  adb shell input keyevent KEYCODE_BACK
else
  tap "Allow" || fail "Android did not ask for the permission"
fi
if ! within 40 logged "an install was found in place"; then see not-found; fail "the game's folder was not found"; fi
within 60 logged "chosen in the wizard" || fail "the folder was not opened"
sleep 5
see found

echo "== choose the folder, and it is copied"
fresh_start
tap_at 500 755
sleep 6
see picker
adb shell dumpsys activity activities | tr -d '\r' | grep -m 1 -iE "documentsui" || fail "the folder picker did not open"
into "Download"
into "My games"
into "Serious Sam 2"
see picked
tap "Use this folder" || tap "Select" || fail "the picker has no button to take the folder"
sleep 3
see allow
tap "Allow" || true
within 30 logged "copying the game's files" || fail "the copy did not begin"
see copying
within 300 logged "the game's files are copied" || { see stuck; fail "the copy did not end"; }
within 60 logged "chosen in the wizard" || fail "the copy was not opened"
sleep 5
see copied
adb logcat -d -s SS2RS:* | grep -E "import_flow|wizard_scene|import:" | cut -c1-240
same() { [ "$(adb shell "cd '${game}' && sha1sum *.gro")" = "$(adb shell "cd '${copy}' && sha1sum *.gro")" ]; }
adb shell "ls -la '${copy}'"
same || fail "the copy is not the same as the player's files"
echo "== the import works on Android API ${api}"

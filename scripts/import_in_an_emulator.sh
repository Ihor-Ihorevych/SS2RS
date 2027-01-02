# Sourced by apk_in_an_emulator.sh, whose functions it uses: the two ways a player gives the app the game's files (T03-125).
# T03-142: the welcome page's buttons stay where tap_at finds them (the welcome text above them is only longer by a clause).
# T10-197: the import also copies the loose language files of an edition; the made-up install has none, so the pages here stay as they were.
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
# As a new player: the app has nothing and may do nothing (clearing its data would take no permission away).
fresh_start() {
  adb uninstall "${package}" > /dev/null
  within 60 installed || fail "the APK does not install again"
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
    before=$(screen)
    if tap "$1"; then
      sleep 3
      # A tap while the list is still being filled does nothing.
      if [ "$(screen)" != "${before}" ]; then return; fi
      continue
    fi
    # The picker stands upright.
    adb shell input swipe $((high / 2)) $((wide * 7 / 10)) $((high / 2)) $((wide * 4 / 10)) 400
    sleep 2
  done
  see lost
  screen | grep -oE 'text="[^"]+"' || true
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
  tap "Allow" || { tap_at 500 620; sleep 4; tap "Allow"; } || fail "Android did not ask for the permission"
fi
if ! within 40 logged "an install was found in place"; then see not-found; fail "the game's folder was not found"; fi
within 60 logged "chosen in the wizard" || fail "the folder was not opened"
sleep 5
see found

# The system's folder picker, from our button to the folder.
open_the_picker() {
  tap_at 500 755
  sleep 6
  see "$1-picker"
  # Read to its end: a reader that stops early makes the whole line fail.
  adb shell dumpsys activity activities > "${out}/activities.txt"
  grep -q "documentsui" "${out}/activities.txt" || fail "the folder picker did not open"
}
pick_the_folder() {
  if [ "${api}" = 30 ]; then by_hand=yes; fi
  into "Download"
  into "My games"
  into "Serious Sam 2"
  see "$1-picked"
  tap "Use this folder" || tap "Select" || fail "the picker has no button to take the folder"
  sleep 3
  see "$1-allow"
  tap "Allow" || true
  by_hand=""
}
# T03-141: a copy that was begun and not finished carries a small mark, taken away when the copy is whole and checked.
marked() { grep -q "^.ss2rs-copy-unfinished$" <<< "$(adb shell "ls -a '${copy}'" | tr -d '\r')"; }
# No answer is not a copy without the mark.
unmarked() {
  local files
  files=$(adb shell "ls -a '${copy}'" | tr -d '\r') && [ -n "${files}" ] && ! grep -q "^.ss2rs-copy-unfinished$" <<< "${files}"
}
same() { [ "$(adb shell "cd '${game}' && sha1sum *.gro")" = "$(adb shell "cd '${copy}' && sha1sum *.gro")" ]; }

echo "== choose the folder, and it is copied"
fresh_start
open_the_picker copy
pick_the_folder copy
within 30 logged "copying the game's files" || fail "the copy did not begin"
see copying
within 300 logged "the game's files are copied" || { see stuck; fail "the copy did not end"; }
within 60 logged "chosen in the wizard" || fail "the copy was not opened"
within 30 unmarked || fail "the finished copy still says it was not finished"
sleep 5
see copied
adb logcat -d -s SS2RS:* | grep -E "import_flow|wizard_scene|import:" | cut -c1-240
adb shell "ls -la '${copy}'"
same || fail "the copy is not the same as the player's files"

# Now there is a menu, and with it the way into a level.
# shellcheck source=scripts/level_in_an_emulator.sh
. "${here}/level_in_an_emulator.sh"

echo "== the app is closed in the middle of a copy, and goes on with it"
fresh_start
open_the_picker half
app=$(pid)
pick_the_folder half &
picking=$!
# On the phone itself: over the cable the copy would be done before the answer is here.
adb shell "while [ \"\$(stat -c %s '${copy}/All_PC_01.gro.part' 2>/dev/null || echo 0)\" -lt 80000000 ]; do sleep 0.05; done; kill -9 ${app}"
wait "${picking}" || true
adb shell "ls -la '${copy}'"
marked || fail "the copy that was cut off does not say it was not finished"
sleep 2
adb logcat -c || true
start
within 60 logged "first-run" || fail "the first screen did not come up after the copy was cut off"
sleep 6
see half-again
tap_at 646 755
within 300 logged "the game's files are copied" || { see stuck; fail "the copy did not go on"; }
adb logcat -d -s SS2RS:* | grep "the game's files are copied" | cut -c1-240
within 60 unmarked || fail "the copy that went on is whole but still says it was not finished"
logged " 1 of them went on where they had stopped" || fail "the copy began again from the start"
same || fail "the copy that went on is not the same as the player's files"

echo "== Android closes the app while the picker is open"
fresh_start
open_the_picker closed
# Android 8 says no to the polite way as long as our page is just behind the picker; to Android both are the same.
app=$(pid)
adb shell am kill "${package}"
gone() { ! running; }
within 5 gone || adb shell kill -9 "${app}"
within 10 gone || fail "Android did not close the app"
adb logcat -c || true
pick_the_folder closed
within 60 logged "first-run" || { see closed; fail "the app does not come back after Android closed it"; }
sleep 5
see closed
running || fail "the app closed by itself after it came back"
echo "== the import works on Android API ${api}"

# Sourced by import_in_an_emulator.sh once the made-up files are in place: a level in play, left and entered again (T03-135).
# shellcheck shell=bash
# T03-144: fingers near the edges (the stick's push, the Back swipe, Netricsa's tap): the taps below land where no button is, as before.
# T03-146: the menus' finger slop is 8 dp now and a tap off a slider's track only selects its row; the pause menu's taps below are unchanged.
#
# There is no level of the game on GitHub, but the test room is built into the app: walls with pictures, light, the numbers on the
# screen and the buttons for the fingers. Nothing in it moves, so what a player sees after coming back has to be what was there
# before.

# in_the_room <name>: the picture is the room's. It has thousands of colours, a page of the menu some hundreds.
in_the_room() {
  adb exec-out screencap -p > "${out}/level-$1.png"
  python3 "${here}/picture_has_colours.py" "${out}/level-$1.png" 3000 > /dev/null
}
on_a_page() { ! in_the_room "$1"; }
# as_before <name>: the room again, as in the picture `level-left`. A line of text may have come or gone.
as_before() { in_the_room "$1" && python3 "${here}/pictures_alike.py" "${out}/level-left.png" "${out}/level-$1.png" 3; }
entered() { logged "level on the GPU"; }
# arrived <name>: the loading screen is done and waits for a tap ("Tap to continue"), and after it there is the room. The tap lands
# where the room has no button.
arrived() {
  if in_the_room "$1"; then return 0; fi
  if logged "level entered"; then tap_at 600 300; fi
  sleep 2
  in_the_room "$1"
}
# go_on <where from> <name>: the game waits in its pause menu, and "Resume" shows the room as it was left, nothing loaded anew.
go_on() {
  within 20 on_a_page "$2-paused" || fail "the game does not wait after: $1"
  sleep 1
  tap_at 500 331
  within 30 as_before "$2" || { see "level-$2"; fail "the level is not as it was left after: $1"; }
  if [ "$(pid)" != "${opened}" ]; then fail "the app closes in a level at: $1"; fi
  if entered; then fail "the level was loaded anew after: $1"; fi
  echo "$1: as it was left"
}

echo "== a level: the way in"
opened=$(pid)
adb logcat -c || true
# New Game, the only level there is, Start Game. On a phone the rows of the last two pages are as tall as a finger, not as on a PC.
tap_at 500 331
sleep 3
see level-list
tap_at 500 428
sleep 3
see level-settings
tap_at 290 657
within 120 entered || { see level-stuck; fail "the level does not load"; }
within 60 arrived first || { see level-stuck; fail "no picture of the level"; }
sleep 5
in_the_room first || { see level-stuck; fail "the picture of the level is gone again"; }
adb logcat -d -s SS2RS:* | grep -E "level entered|level on the GPU| E " | cut -c1-240 || true

echo "== a level: a finger looks round, another one walks"
# seen_from_elsewhere <before> <now>: the picture is another one.
seen_from_elsewhere() {
  in_the_room "$2" && ! python3 "${here}/pictures_alike.py" "${out}/level-$1.png" "${out}/level-$2.png" 4
}
swipe() { adb shell input swipe $((wide * $1 / 1000)) $((high * $2 / 1000)) $((wide * $3 / 1000)) $((high * $4 / 1000)) "$5"; }
# Over the buttons: a finger that lands on one presses it and turns nothing.
swipe 700 300 600 300 600
within 10 seen_from_elsewhere first looked || { see level-stuck; fail "a finger does not turn the view"; }
swipe 150 750 150 600 3000
within 10 seen_from_elsewhere looked left || { see level-stuck; fail "a finger does not walk"; }
# Nothing moves any more: two looks see the same.
sleep 3
in_the_room left
sleep 2
as_before still || { see level-stuck; fail "the picture does not come to rest"; }

echo "== a level: left and entered again"
adb logcat -c || true
adb shell input keyevent KEYCODE_BACK
go_on "the back button" back
for round in 1 2; do
  adb shell input keyevent KEYCODE_HOME
  sleep 4
  start
  within 20 in_front || fail "the app does not come back to a level"
  go_on "the home screen" "home-${round}"
done
within 10 logged "left_off.*game saved\|game saved.*left_off" || fail "the game was not saved on the way out"
# Android 8 without a lock screen stops the app here without a word: the game notices the frames that were not asked for
# (T03-135, T03-140) and waits in its pause menu as after the other ways out.
adb shell input keyevent KEYCODE_SLEEP
sleep 5
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard || true
within 20 in_front || fail "the app does not come back to a level after a dark screen"
go_on "a dark screen" dark
adb shell cmd statusbar expand-notifications || true
sleep 3
adb shell cmd statusbar collapse || true
sleep 2
go_on "the notifications" notifications
# Upright, on the other side, upright again, and as it was. The game goes on, or waits when Android took the screen meanwhile.
for round in 1 2 3 4; do
  adb emu rotate > /dev/null
  sleep 3
done
within 20 in_front || fail "the app does not come back to a level after a turn"
if within 10 as_before turned; then echo "a turn of the phone: it goes on as it was"; else go_on "a turn of the phone" turned; fi

# Older versions do not say by name what a window asks for.
if [ "${api}" -ge 30 ]; then
  echo "== a level: the screen may go dark over a game that waits, and not over one that is played"
  # kept_on: our window asks Android for the screen (T03-168). Android's own time for it is made long, so that only the wish is seen.
  adb shell settings put system screen_off_timeout 1800000
  kept_on() {
    adb shell dumpsys window windows > "${out}/window-screen.txt"
    grep -q "fl=.*KEEP_SCREEN_ON" "${out}/window-screen.txt"
  }
  let_go() { ! kept_on; }
  kept_on || fail "the screen may go dark over a level in play"
  adb shell input keyevent KEYCODE_BACK
  sleep 100
  kept_on || fail "the screen may go dark over a pause of less than two minutes"
  within 60 let_go || fail "the screen stays on over a game that waits for more than two minutes"
  go_on "two minutes of pause" rested
  within 10 kept_on || fail "the screen may go dark over a level that goes on"
fi

echo "== a level: Android closes the app, and Continue goes on where it was left"
adb logcat -c || true
adb shell input keyevent KEYCODE_HOME
within 20 logged "game saved" || fail "the game was not saved on the way out"
sleep 2
adb shell kill -9 "${opened}" 2>/dev/null || adb shell am kill "${package}"
away() { ! running; }
within 10 away || fail "Android did not close the app"
adb logcat -c || true
start
within 60 logged "GPU: " || fail "the app does not start again"
sleep 8
within 20 on_a_page again || fail "a level shows before anyone asked for it"
tap_at 500 331
within 120 entered || { see level-stuck; fail "Continue does not load the level"; }
within 60 arrived continued || { see level-stuck; fail "no picture of the level after Continue"; }
within 20 as_before continued || { see level-stuck; fail "the player is not where the game was left"; }
adb logcat -d -s SS2RS:* | grep -E " [EW] " | cut -c1-200 | sort -u -k 8 | tail -12 || true
echo "== a level can be left and entered again on Android API ${api}"

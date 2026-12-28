#!/usr/bin/env bash
# apk_in_an_emulator.sh <apk> <API level> <folder for its pictures and logs> [kind of image]: starts the APK in an Android
# emulator, as a player does who has just installed it (T03-124). The kind is `default` (Android without Google's apps), or
# `google_apis_ps16k` for a phone with memory pages of 16 KB (API 35 and newer).
#
# Only one model of phone was ever tried by us, and the app says it runs from Android 8 on. There is no game data here, so this
# covers the way to the first screen (the library loads, the renderer comes up, the Java helper is found) and what happens after a
# crash: the dialog that offers a report (T03-122), and the report itself. It says nothing about the game or its speed.
#
# Needs Linux with KVM and the Android SDK (ANDROID_HOME) with its command line tools; downloads the emulator and one system
# image (about 1 GB). Made for a throwaway machine: it makes a virtual device named `ss2rs` and replaces an old one.
set -euo pipefail

arguments=("$@")
apk="$1"
api="$2"
out="$3"
kind="${4:-default}"
: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK folder}"
here="$(cd "$(dirname "$0")" && pwd)"
package="io.github.ihorihorevych.ss2rs"
tools="${ANDROID_HOME}/cmdline-tools/latest/bin"
# Without a limit `adb` waits for ever for a phone that is not there.
adb() { timeout 120 "${ANDROID_HOME}/platform-tools/adb" "$@"; }
mkdir -p "${out}"
# `avdmanager` and the emulator do not agree on where the virtual devices are kept unless they are told.
export ANDROID_AVD_HOME="${HOME}/.android/avd"
mkdir -p "${ANDROID_AVD_HOME}"

fail() {
  echo "::error::Android API ${api}: $1"
  if ! booted; then exit 1; fi
  adb exec-out screencap -p > "${out}/failed.png" || true
  adb logcat -d > "${out}/logcat.txt" || true
  grep -E "SS2RS|RustPanic|RustStdoutStderr|AndroidRuntime|DEBUG  |ActivityManager.*ss2rs" "${out}/logcat.txt" | tail -80 || true
  exit 1
}

# within <seconds> <command...>: whether the command succeeds in that time.
within() {
  local until=$((SECONDS + $1))
  shift
  while ! "$@"; do
    if [ "${SECONDS}" -ge "${until}" ]; then return 1; fi
    sleep 1
  done
}

booted() { [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; }
answers() { [ "$(adb shell echo here 2>/dev/null | tr -d '\r')" = here ]; }
# The connection is made anew for it, and now and then the first try finds it closed.
rooted() {
  adb root > /dev/null 2>&1 || true
  sleep 3
  adb wait-for-device
  [ "$(adb shell id -u 2>/dev/null | tr -d '\r')" = 0 ]
}
booted_or_dead() { booted || ! kill -0 "${emulator}" 2>/dev/null; }
installed() { adb install -r "${apk}" > /dev/null 2>&1; }
pid() { adb shell pidof "${package}" | tr -d '\r'; }
running() { [ -n "$(pid)" ]; }
logged() { adb logcat -d -s SS2RS:* | grep -q "$1"; }
start() { adb shell am start -W -n "${package}/android.app.NativeActivity" | tr -d '\r' | grep -E "Status|Error" || true; }
# What is on the screen, as Android's own test tool sees it.
# Not into the phone's storage: the page that chooses a folder shows that, and begins anew with every file written there.
screen() {
  # A dump that fails must not leave the one before it to be read.
  adb shell rm -f /data/local/tmp/ss2rs-ui.xml
  adb shell uiautomator dump /data/local/tmp/ss2rs-ui.xml > /dev/null 2>&1 || true
  adb shell cat /data/local/tmp/ss2rs-ui.xml 2>/dev/null | tr -d '\r'
}
shows() { screen | grep -qi "text=\"$1\""; }
# press <x> <y>: as long as a finger. With `by_hand` the emulator itself is touched (from the upright phone's corner), not Android's
# tool used: before Android 12 that one does not say that it is a finger, and the folder picker of Android 11 leaves it alone.
by_hand=""
press() {
  if [ -n "${by_hand}" ]; then
    adb emu event mouse "$1" "$2" 0 1 > /dev/null
    sleep 0.1
    adb emu event mouse "$1" "$2" 0 0 > /dev/null
  else
    adb shell input swipe "$1" "$2" "$1" "$2" 80
  fi
}
# tap <text>: the middle of the first thing that says so. A hint of Android's can go by itself before it is tapped: false then.
tap() {
  local at
  at=$(screen | grep -oiE "text=\"$1\"[^>]*bounds=\"\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]\"" | head -1 | grep -oE "[0-9]+,[0-9]+" | tail -2 | tr ',\n' '  ' || true)
  if [ -z "${at}" ]; then return 1; fi
  # shellcheck disable=SC2086
  set -- ${at}
  press $((($1 + $3) / 2)) $((($2 + $4) / 2))
}

# What lies over the app at its first start on a newer Android: how to leave the full screen.
offered() {
  tap "Got it" || true
  shows "Send report"
}

echo "== a phone with Android API ${api} (${kind})"
image="system-images;android-${api};${kind};x86_64"
(yes || true) | "${tools}/sdkmanager" --install emulator platform-tools "${image}" > /dev/null
echo no | "${tools}/avdmanager" create avd --force --name ss2rs --package "${image}" > /dev/null
# A common screen, and no keys below it: without its own ones on the screen the system bar of Android 8 crashes.
printf 'hw.lcd.width=720\nhw.lcd.height=1280\nhw.lcd.density=320\nhw.mainKeys=no\n' >> "${ANDROID_AVD_HOME}/ss2rs.avd/config.ini"
"${ANDROID_HOME}/emulator/emulator" -avd ss2rs -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect -memory 4096 -cores 4 > "${out}/emulator.txt" 2>&1 &
emulator=$!
system=""
# The image with pages of 16 KB loses its own system process now and then, each time in another place of it (T03-125), and every
# app with it. That says nothing about ours: once more from the start, three times at most.
finish() {
  local code=$? now="" why=""
  trap - EXIT
  if [ "${code}" != 0 ] && [ -n "${system}" ]; then
    # The connection has pauses of its own: only an answer counts.
    if within 60 answers; then
      # A system that is only just coming up again has no such process yet.
      now=$(adb shell pidof system_server | tr -d '\r' || true)
      if [ "${now}" != "${system}" ]; then why="Android's own system process died"; fi
    else
      why="the emulator does not answer any more"
    fi
  fi
  if [ -n "${why}" ]; then timeout 30 "${ANDROID_HOME}/platform-tools/adb" logcat -d -b crash 2>/dev/null | head -20 || true; fi
  adb emu kill > /dev/null 2>&1 || kill "${emulator}" 2>/dev/null || true
  if [ -n "${why}" ] && [ "${SS2_EMULATOR_TRY:-1}" -lt 3 ]; then
    echo "::warning::Android API ${api}: ${why} (${system}, now ${now:-none}); once more from the start"
    wait "${emulator}" 2>/dev/null || true
    SS2_EMULATOR_TRY=$((${SS2_EMULATOR_TRY:-1} + 1)) exec "$0" "${arguments[@]}"
  fi
  exit "${code}"
}
trap finish EXIT
if ! within 420 booted_or_dead || ! booted; then
  tail -30 "${out}/emulator.txt"
  fail "the emulator does not start"
fi
pages=$(adb shell getconf PAGE_SIZE 2>/dev/null | tr -cd '0-9' || true)
echo "Android $(adb shell getprop ro.build.version.release | tr -d '\r'), pages of ${pages:-4096} bytes"
system=$(adb shell pidof system_server | tr -d '\r')
# Off the lock screen: on Android 8 the system bar crashes over anything shown there.
adb shell wm dismiss-keyguard || true
within 60 installed || { adb install -r "${apk}" || true; fail "the APK does not install"; }

echo "== the first start"
adb logcat -c || true
start
within 90 logged "GPU: " || fail "no picture: the renderer did not come up"
within 30 logged "first-run" || fail "the first screen did not come up"
sleep 10
running || fail "the app closed by itself"
# Our own dialog after a failure keeps the app alive.
if offered; then fail "the app stopped with an error"; fi
sleep 1
adb exec-out screencap -p > "${out}/first-start.png"
adb logcat -d -s SS2RS:* | tee "${out}/first-start.txt" | grep -E "GPU: |driver: |limits requested|audio device|first-run| E " | head -20 || true
if ! python3 "${here}/picture_has_colours.py" "${out}/first-start.png" 12; then fail "the first screen is empty"; fi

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


echo "== the picker, twelve times"
adb shell "mkdir -p '/sdcard/Download/My games'"
full=0 empty=0
for round in $(seq 1 12); do
  adb shell am force-stop "${package}"
  for other in com.google.android.documentsui com.android.documentsui com.android.externalstorage; do adb shell am force-stop "${other}" 2>/dev/null || true; done
  sleep 2
  adb logcat -c || true
  start > /dev/null
  within 90 logged "first-run" || fail "the first screen did not come up"
  sleep 6
  clear_the_way
  tap_at 500 755
  sleep 9
  if shows "Download"; then full=$((full + 1)); echo "round ${round}: full"; else
    empty=$((empty + 1)); echo "round ${round}: EMPTY"; see "empty-${round}"; screen | grep -oE 'text="[^"]+"' | head -5 || true
  fi
  adb logcat -d | grep -cE "PickActivity: Recovered" | sed 's/^/  made anew by a turn: /' || true
  adb shell input keyevent KEYCODE_BACK
  sleep 4
  adb exec-out screencap -p > "${out}/after-${round}.png"
done
echo "RESULT Android ${api}: ${full} full, ${empty} empty"

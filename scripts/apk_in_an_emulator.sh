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
# T03-143: the touches of this script do not depend on the main menu's Back, the update question or the permission dialog of Android 6 to 10 changed there.
set -Eeuo pipefail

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

# What says why it ended goes to the log, wherever the output of the command that failed goes.
exec 3>&1
fail() {
  exec >&3
  echo "::error::Android API ${api}: $1"
  if ! booted; then exit 1; fi
  adb exec-out screencap -p > "${out}/failed.png" || true
  adb logcat -d > "${out}/logcat.txt" || true
  grep -E "SS2RS|RustPanic|RustStdoutStderr|AndroidRuntime|DEBUG  |ActivityManager.*ss2rs" "${out}/logcat.txt" | tail -80 || true
  exit 1
}

# A command that nobody expected to fail says which one it was.
trap '[ "${BASH_SUBSHELL}" != 0 ] || fail "${BASH_SOURCE[0]##*/}, line ${LINENO}: ${BASH_COMMAND}"' ERR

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
# The process there was at the start, `opened`. A single question gets no answer now and then, so ask `within` some seconds: an app
# that closed has no process then, and one that Android made anew has another.
still_open() { [ "$(pid)" = "${opened}" ]; }
# `grep -q` leaves with the first match. At the end of a pipe that is a failure of what still writes, and so of the whole check
# (`pipefail`), now and then: it gets all of the text at once instead, here and below.
logged() { grep -q "$1" <<< "$(adb logcat -d -s SS2RS:*)"; }
start() { adb shell am start -W -n "${package}/android.app.NativeActivity" | tr -d '\r' | grep -E "Status|Error" || true; }
# What is on the screen, as Android's own test tool sees it.
# Not into the phone's storage: the page that chooses a folder shows that, and begins anew with every file written there.
screen() {
  # A dump that fails must not leave the one before it to be read. While something on it moves the tool has nothing to say, and
  # the connection has pauses of its own: then nothing is seen, and the caller looks again.
  local file=/data/local/tmp/ss2rs-ui.xml
  adb shell "rm -f ${file}; uiautomator dump ${file} > /dev/null 2>&1; cat ${file} 2>/dev/null" 2>/dev/null | tr -d '\r' || true
}
shows() { grep -qi "text=\"$1\"" <<< "$(screen)"; }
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
rm -f "${out}/logcat.txt"
# out_of_memory <log>: Android closed the app to get memory back while it lay in the background (a score above 0). One that takes
# too much while it is in front has the score 0: that is ours, and no excuse.
out_of_memory() { grep -qE "lowmemorykiller: Kill '${package}' \([0-9]+\), uid [0-9]+, oom_score_adj [1-9]" "$1" 2>/dev/null; }
# The image with pages of 16 KB loses its own system process now and then, each time in another place of it (T03-125), and every
# app with it. The one of API 35 runs out of memory now and then and closes what lies in the background, as Android may. That says
# nothing about ours: once more from the start, three times at most.
finish() {
  local code=$? now="" why=""
  trap - EXIT
  if [ "${code}" != 0 ] && [ -n "${system}" ]; then
    # The connection has pauses of its own: only an answer counts.
    if within 60 answers; then
      # A system that is only just coming up again has no such process yet.
      now=$(adb shell pidof system_server | tr -d '\r' || true)
      if [ "${now}" != "${system}" ]; then
        why="Android's own system process died"
      elif out_of_memory "${out}/logcat.txt"; then
        why="Android ran out of memory and closed the app in the background"
      fi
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

echo "== the screen is asked for 60 pictures a second"
# What a phone starts with (T03-129). The emulator's screen has no other rate, so this shows that Android takes the wish, no more.
within 30 logged "it is asked for Some(60" || fail "the screen was not asked for a rate that suits the game's"
adb logcat -d -s SS2RS:* | grep -oE "the screen has the refresh rates.*|no refresh rate was.*" | cut -c1-240 | tail -3
adb shell dumpsys window windows > "${out}/window-rate.txt"
grep -oE "preferredRefreshRate=[0-9.]+" "${out}/window-rate.txt" | sort -u || fail "Android does not know of our wish for a rate"

echo "== the phone's settings change while the app is open"
# Android closes an app and makes it anew for a change it does not say it takes care of, and ours cannot be made twice (T03-126).
opened=$(pid)
# changed <what> <command...>: the app outlives the change.
changed() {
  local what="$1"
  shift
  adb logcat -c || true
  adb shell "$@" > /dev/null 2>&1 || { echo "${what}: this Android cannot do it"; return; }
  sleep 5
  echo "${what}: $(adb logcat -d | grep -oE "onfig changes=[0-9a-f]+" | sort -u | tr '\n' ' ')"
  within 10 still_open || fail "the app closes at a change of: ${what}"
}
changed "bigger letters" settings put system font_scale 1.3
changed "everything bigger" wm density 360
changed "the dark theme" cmd uimode night yes
# Android 11 and older make every open app anew for this one, whatever it says; the image with pages of 16 KB may restart its system.
if [ "${api}" -ge 34 ] && [ "${kind}" = default ]; then
  changed "the system's look" cmd overlay enable com.android.internal.display.cutout.emulation.corner
fi
if [ "${api}" -ge 31 ]; then changed "bold text" settings put secure font_weight_adjustment 300; fi
if [ "${api}" -ge 33 ]; then changed "another language" cmd locale set-app-locales "${package}" --locales de-DE; fi
adb exec-out screencap -p > "${out}/settings.png"
if ! python3 "${here}/picture_has_colours.py" "${out}/settings.png" 12; then fail "the screen is empty after the settings changed"; fi
if [ "${api}" -ge 33 ]; then adb shell cmd locale set-app-locales "${package}" --locales en-US; fi
if [ "${api}" -ge 31 ]; then adb shell settings put secure font_weight_adjustment 0; fi
adb shell cmd overlay disable com.android.internal.display.cutout.emulation.corner > /dev/null 2>&1 || true
adb shell cmd uimode night no > /dev/null || true
adb shell wm density reset
adb shell settings put system font_scale 1.0
sleep 5
within 10 still_open || fail "the app closes when the settings change back"

echo "== away and back"
# The app gives its window back when it goes, and draws into another one when it returns (T03-008).
in_front() {
  adb shell dumpsys window > "${out}/window.txt"
  grep -qE "(mCurrentFocus|mFocusedApp).*${package}" "${out}/window.txt"
}
# back_from <where>: the same app is in front again and draws.
back_from() {
  within 20 in_front || fail "the app does not come back from: $1"
  sleep 5
  within 10 still_open || fail "the app closes on the way back from: $1"
  adb exec-out screencap -p > "${out}/back-$2.png"
  if ! python3 "${here}/picture_has_colours.py" "${out}/back-$2.png" 12; then fail "the screen is empty on the way back from: $1"; fi
}
for round in 1 2 3; do
  adb shell input keyevent KEYCODE_HOME
  sleep 4
  start
  back_from "the home screen" "home-${round}"
done
adb shell input keyevent KEYCODE_SLEEP
sleep 5
adb shell input keyevent KEYCODE_WAKEUP
adb shell wm dismiss-keyguard || true
back_from "a dark screen" dark
adb shell input keyevent KEYCODE_APP_SWITCH
sleep 4
start
back_from "the list of apps" list
# Upright, on the other side, upright again, and as it was.
for round in 1 2 3 4; do
  adb emu rotate > /dev/null
  sleep 3
  back_from "a turn of the phone" "turn-${round}"
done
adb logcat -d -s SS2RS:* | grep -E " [EW] " | grep -v "TODO" | cut -c1-200 | sort -u -k 8 | tail -12 || true

# Android has the tool for it from 12 on, and before 11 the page the pad opens is another one.
if [ "${api}" -ge 31 ]; then
  # shellcheck source=scripts/gamepad_in_an_emulator.sh
  . "${here}/gamepad_in_an_emulator.sh"
fi

echo "== a crash, and the start after it"
within 60 rooted || fail "the emulator gives no root"
# Android 10 and older show a dialog of their own over ours, and keep no record that could be read: there the app just goes.
if [ "${api}" -ge 30 ]; then signal=SEGV; else signal=KILL; fi
adb shell kill "-${signal}" "$(pid)"
gone() { ! running; }
within 30 gone || fail "the app outlived a crash"
if [ "${api}" -lt 30 ]; then
  # A crash report of ours says it.
  files="/data/data/${package}/files"
  crashes="${files}/state/SS2RS/logs/crashes"
  adb shell "mkdir -p ${crashes} && echo 'Panic: made by the test' > ${crashes}/crash-1.txt && chmod -R 777 ${crashes}"
  # The app may only read what carries its own mark.
  mark=$(adb shell ls -dZ "${files}" | tr -d '\r' | awk '{ print $1 }')
  adb shell chcon -R "${mark}" "${crashes}"
fi
sleep 3
adb logcat -c || true
start
within 60 offered || { screen > "${out}/screen.xml"; fail "nobody offers a report after the crash"; }
adb exec-out screencap -p > "${out}/offer.png"
screen | grep -oE 'text="[^"]+"' | head -8
within 20 tap "Send report" || fail "the button of the report is gone"
sleep 6
adb exec-out screencap -p > "${out}/share.png"
adb shell dumpsys activity permissions > "${out}/permissions.txt" || true
adb logcat -d > "${out}/share-logcat.txt" || true
running || fail "the app closed over the report"
if [ "${api}" -ge 29 ]; then
  adb shell "cat /sdcard/Download/SS2RS/ss2rs-report-*.txt" > "${out}/report.txt" || fail "the report was not saved"
  head -12 "${out}/report.txt"
  grep -q "^Phone: .*API ${api}" "${out}/report.txt" || fail "the report does not name the phone"
  grep -q "first-run" "${out}/report.txt" || fail "the report has no log"
fi
adb shell dumpsys activity activities | tr -d '\r' | grep -iE "chooser|resolver" | head -3 || fail "no list of apps to send it to"

echo "== and once more: nothing is asked twice"
# The list of apps to send it to belongs to our task: with it open, a start would only bring it to the front.
adb shell input keyevent KEYCODE_BACK
sleep 1
adb shell am force-stop "${package}"
sleep 2
adb logcat -c || true
start
within 60 logged "first-run" || fail "the first screen did not come up again"
sleep 5
if offered; then fail "the same crash is told twice"; fi
running || fail "the app closed by itself"
adb logcat -d > "${out}/logcat.txt"
# With Vulkan what the driver learned is kept from start to start (T05-008).
if logged "(Vulkan"; then
  adb logcat -d -s SS2RS:* | grep "pipeline cache" || true
  logged "pipeline cache: [0-9]* KB read" || fail "nothing was kept of what the graphics driver prepared"

  echo "== a graphics driver that crashes over what was kept, three times"
  # A driver that did would end the game at every start; after three times the game does without (T03-133).
  kept=$(adb shell "find /data/data/${package} -path '*/pipelines/*'" | tr -d '\r')
  echo "${kept}"
  if grep -q '\.failed$' <<< "${kept}"; then fail "leaving, turning and closing the app count as crashes of the graphics driver"; fi
  cache=$(grep '\.bin$' <<< "${kept}") || fail "the file of the graphics driver is not where it belongs"
  for round in 1 2 3; do
    adb shell am force-stop "${package}"
    sleep 2
    # The name it has as long as the driver works with it: what a crash leaves behind.
    adb shell "mv ${cache} ${cache%.bin}.trying" || fail "the start before kept nothing"
    adb logcat -c || true
    start
    within 60 logged "first-run" || fail "the first screen did not come up after crash ${round} of the driver"
    if [ "${round}" -lt 3 ]; then within 30 logged "pipeline cache: [0-9]* KB written" || fail "nothing new was kept after crash ${round}"; fi
  done
  # The first screen says that it is there before the graphics are.
  within 30 logged "this version goes without" || fail "the game goes on with what the driver crashes over"
  sleep 5
  running || fail "the app closed by itself"
  adb exec-out screencap -p > "${out}/without-cache.png"
  if ! python3 "${here}/picture_has_colours.py" "${out}/without-cache.png" 12; then fail "the screen is empty without the cache"; fi
fi
# Where the system says how the app ended (Android 11 and newer), only a crash counts, not the ends this script makes.
if [ "${api}" -ge 30 ]; then
  echo "== a graphics driver that crashes the game twice"
  # After two crashes with no minute of play between them the game tries OpenGL by itself (T03-167).
  adb shell "find /data/data/${package} -name graphics-start -delete"
  # For an app that crashes twice in a short time Android has a message of its own, which then lies over our question.
  adb shell settings put global hide_error_dialogs 1
  adb shell am force-stop "${package}"
  sleep 2
  adb logcat -c || true
  start
  for round in 1 2; do
    within 60 logged "GPU: " || fail "no picture before crash ${round} of the driver"
    sleep 5
    # The question about the crash before lies over the game, which is not in use then.
    if [ "${round}" -gt 1 ]; then
      within 60 offered || fail "nobody offers a report after crash 1 of the driver"
      within 20 tap "Not now" || fail "the question after the crash does not close"
      sleep 3
    fi
    if logged "trying OpenGL"; then fail "OpenGL is tried before crash ${round}"; fi
    adb shell kill -SEGV "$(pid)"
    within 30 gone || fail "the app outlived crash ${round} of the driver"
    sleep 3
    adb logcat -c || true
    start
  done
  within 60 logged "trying OpenGL" || fail "two crashes did not lead to OpenGL"
  within 60 logged "GPU: .*(Gl" || fail "the game does not start with OpenGL"
  sleep 5
  running || fail "the app closed by itself with OpenGL"
  adb logcat -d -s SS2RS:* | grep -E "trying OpenGL|GPU: " | cut -c1-200
fi
echo "== it starts on Android API ${api}"

# shellcheck source=scripts/import_in_an_emulator.sh
. "${here}/import_in_an_emulator.sh"

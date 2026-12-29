# Sourced by apk_in_an_emulator.sh, whose functions it uses, with the app open on its first page: an Xbox gamepad (T03-128).
# shellcheck shell=bash
# T03-145: the app's "gamepad <id>: <name> (...)" line carries the layout and the axes now; the grep below wants only "gamepad .*Xbox".

# Android's own tool makes a device of the kernel's, so everything between a real pad and the app is in it but the radio.
# The numbers are the kernel's: 1 is a key, 3 an axis, 0 the end of a message.
exec {pad}> >("${ANDROID_HOME}/platform-tools/adb" shell uinput - > "${out}/gamepad.txt" 2>&1)
pad_says() { printf '{"id":1,"command":"inject","events":[%s,0,0,0]}\n' "$1" >&"${pad}"; }
# push <event> <event back>: held as long as a thumb does.
push() {
  pad_says "$1"
  sleep 0.2
  pad_says "$2"
}
stick='"minimum":0,"maximum":65535,"fuzz":255,"flat":4095,"resolution":0'
trigger='"value":0,"minimum":0,"maximum":1023,"fuzz":3,"flat":63,"resolution":0'
cross='"value":0,"minimum":-1,"maximum":1,"fuzz":0,"flat":0,"resolution":0'
# As one that is connected by Bluetooth describes itself.
tr -d '\n' >&"${pad}" <<PAD
{"id":1,"command":"register","name":"Xbox Wireless Controller","vid":1118,"pid":2835,"bus":"bluetooth",
"configuration":[{"type":100,"data":[1,3]},{"type":101,"data":[304,305,307,308,310,311,314,315,316,317,318]},
{"type":103,"data":[0,1,2,5,9,10,16,17]}],
"abs_info":[{"code":0,"info":{"value":32768,${stick}}},{"code":1,"info":{"value":32768,${stick}}},
{"code":2,"info":{"value":32768,${stick}}},{"code":5,"info":{"value":32768,${stick}}},
{"code":9,"info":{${trigger}}},{"code":10,"info":{${trigger}}},{"code":16,"info":{${cross}}},{"code":17,"info":{${cross}}}]}
PAD
echo >&"${pad}"
# picture <name>: what the page looks like now, as a number.
picture() {
  sleep 1
  adb exec-out screencap -p > "${out}/pad-$1.png"
  cksum < "${out}/pad-$1.png"
}
no_pad() {
  cat "${out}/gamepad.txt"
  adb shell dumpsys input > "${out}/input.txt" || true
  grep -iA12 "xbox" "${out}/input.txt" | head -40 || true
  fail "$1"
}

# Android's hint about the full screen lies over the app and takes the pad's presses for itself, and a slow emulator misses the one
# tap at it (seen with 0.1.4): here it has to be gone. Its window is asked for, as what is on the screen can come back empty.
no_hint() {
  local windows
  windows=$(adb shell dumpsys window windows 2>/dev/null || true)
  [ -n "${windows}" ] || return 1
  case "${windows}" in *ImmersiveModeConfirmation*) ;; *) return 0 ;; esac
  tap "Got it" || true
  return 1
}

echo "== a gamepad"
within 60 no_hint || fail "Android's hint about the full screen does not go"
within 20 logged "gamepad .*Xbox" || no_pad "the app does not see the gamepad"
adb logcat -d -s SS2RS:* | grep "gamepad" | cut -c1-200
first=$(picture first)
push 3,17,1 3,17,0
[ "$(picture cross-down)" != "${first}" ] || no_pad "the pad's cross does nothing"
push 3,17,-1 3,17,0
[ "$(picture cross-up)" = "${first}" ] || no_pad "the pad's cross does not lead back"
# Shorter than a frame: both ends of it reach the app at once.
pad_says 3,17,1
pad_says 3,17,0
[ "$(picture tap-down)" != "${first}" ] || no_pad "a quick tap of the pad's cross is lost"
pad_says 3,17,-1
pad_says 3,17,0
[ "$(picture tap-up)" = "${first}" ] || no_pad "a quick tap of the pad's cross does not lead back"
push 3,1,65535 3,1,32768
[ "$(picture stick-down)" != "${first}" ] || no_pad "the pad's stick does nothing"
push 3,1,0 3,1,32768
[ "$(picture stick-up)" = "${first}" ] || no_pad "the pad's stick does not lead back"
# The first button is the one that opens Android's page for the permission.
push 1,304,1 1,304,0
elsewhere() { ! in_front; }
within 15 elsewhere || no_pad "the pad's A does nothing"
adb shell input keyevent KEYCODE_BACK
back_from "the page the pad opened" pad
exec {pad}>&-
sleep 3
running || fail "the app closes when the gamepad goes"

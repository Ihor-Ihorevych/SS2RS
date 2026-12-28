#!/usr/bin/env bash
# Builds the Android APK (roadmap T03-006, docs/ANDROID.md): the `ss2-android` crate packed by `cargo apk` into
# `target/android/apk/ss2rs.apk` (arm64-v8a and x86_64, NativeActivity, optimised by the `android` profile).
#
#   scripts/android-apk.sh            # build it
#   scripts/android-apk.sh --features x   # extra arguments go to `cargo apk build` (it does not know `--locked`)
#
# Needs: the Rust targets `aarch64-linux-android` (phones) and `x86_64-linux-android` (the emulator on a PC), an Android
# SDK (ANDROID_HOME) with a platform and build-tools and an NDK (ANDROID_NDK_ROOT or ANDROID_NDK_HOME), a JDK 11 or newer (`keytool`, and `javac` for the folder picker's Java
# helper that `crates/ss2-android/build.rs` compiles with the SDK's `d8`). The APK is signed with a *debug* key that
# is generated on this machine if it is missing (`~/.android/debug.keystore`): no key is ever kept in the repository.
set -euo pipefail

: "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK folder}"
export ANDROID_NDK_ROOT="${ANDROID_NDK_ROOT:-${ANDROID_NDK_HOME:-}}"
: "${ANDROID_NDK_ROOT:?set ANDROID_NDK_ROOT (or ANDROID_NDK_HOME) to an NDK folder}"

# cargo-apk packs the library into an APK; the version is pinned so that a build means the same thing everywhere.
if ! command -v cargo-apk >/dev/null 2>&1; then
  cargo install cargo-apk --version 0.10.0 --locked
fi

# The debug key: the same file and password as Android Studio's, created like `cargo apk` creates it for its own
# `dev` profile (our profile is `android`, so it has to be named here).
keystore="${HOME}/.android/debug.keystore"
if [ ! -f "${keystore}" ]; then
  mkdir -p "$(dirname "${keystore}")"
  keytool -genkeypair -v -keystore "${keystore}" -storepass android -alias androiddebugkey -keypass android \
    -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US" >/dev/null
fi
export CARGO_APK_ANDROID_KEYSTORE="${keystore}"
export CARGO_APK_ANDROID_KEYSTORE_PASSWORD=android

# `cargo apk` has no `--locked`: fail here instead when Cargo.lock is out of date.
cargo metadata --locked --format-version 1 >/dev/null
cargo apk build -p ss2-android --profile android "$@"
apk="${CARGO_TARGET_DIR:-target}/android/apk/ss2rs.apk"
ls -l "${apk}"
# One APK, two ABIs (T03-048): say so, and fail if one is missing (`unzip` is not on every machine; CI checks with aapt2).
if command -v unzip >/dev/null 2>&1; then
  for abi in arm64-v8a x86_64; do
    unzip -l "${apk}" | grep -q "lib/${abi}/libss2_android.so" || { echo "the APK has no ${abi} library" >&2; exit 1; }
  done
  echo "ABIs in the APK: arm64-v8a x86_64"
  # Laid out for memory pages of 16 KB, or a newer phone that has them does not load it (T03-124).
  readelf=$(find "${ANDROID_NDK_ROOT}/toolchains/llvm/prebuilt" -name 'llvm-readelf*' | head -1)
  library="$(mktemp)"
  for abi in arm64-v8a x86_64; do
    unzip -p "${apk}" "lib/${abi}/libss2_android.so" > "${library}"
    if "${readelf}" -lW "${library}" | awk '$1 == "LOAD" && $NF != "0x4000" { bad = 1 } END { exit !bad }'; then
      echo "the ${abi} library is not laid out for pages of 16 KB" >&2
      exit 1
    fi
  done
  rm -f "${library}"
  echo "both are laid out for pages of 16 KB"
fi

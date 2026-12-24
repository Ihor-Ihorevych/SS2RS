#!/usr/bin/env bash
# Signs an APK with the project's release key (roadmap T03-103, docs/ANDROID.md, "The release key"):
#
#   scripts/android-sign.sh in.apk out.apk
#
# The key comes from the environment, as the release workflow has it from the repository's secrets, and is never kept
# in the repository:
#   ANDROID_KEYSTORE            the keystore file (one key in it), base64
#   ANDROID_KEYSTORE_PASSWORD   its password
#   ANDROID_CERT_SHA256         optional: the SHA-256 fingerprint the certificate must have; another key is refused
# Needs ANDROID_HOME with build-tools, or APKSIGNER (a command).
set -euo pipefail

in="${1:?usage: android-sign.sh in.apk out.apk}"
out="${2:?usage: android-sign.sh in.apk out.apk}"
: "${ANDROID_KEYSTORE:?the release keystore (base64) is not set}"
: "${ANDROID_KEYSTORE_PASSWORD:?the password of the release keystore is not set}"
export ANDROID_KEYSTORE_PASSWORD

if [ -z "${APKSIGNER:-}" ]; then
  : "${ANDROID_HOME:?set ANDROID_HOME to the Android SDK folder}"
  tools=$(printf '%s\n' "${ANDROID_HOME}"/build-tools/* | sort -V | tail -n 1)
  APKSIGNER="${tools}/apksigner"
fi

# The key is on disk only while this script runs, readable by nobody else.
umask 077
folder=$(mktemp -d)
trap 'rm -rf "${folder}"' EXIT
# A secret set from a Windows shell may carry line ends that `base64 -d` refuses.
printf '%s' "${ANDROID_KEYSTORE}" | tr -cd 'A-Za-z0-9+/=' | base64 -d > "${folder}/release.keystore"

# ${APKSIGNER} is unquoted on purpose: it may be `java -jar apksigner.jar`.
${APKSIGNER} sign --ks "${folder}/release.keystore" --ks-pass env:ANDROID_KEYSTORE_PASSWORD --out "${out}" "${in}"
rm -f "${out}.idsig"

certs=$(${APKSIGNER} verify --print-certs "${out}")
printf '%s\n' "${certs}"
signers=$(printf '%s\n' "${certs}" | grep -c 'certificate SHA-256 digest:' || true)
[ "${signers}" = 1 ] || { echo "expected one signer, found ${signers}" >&2; exit 1; }
found=$(printf '%s\n' "${certs}" | sed -n 's/.*certificate SHA-256 digest: *\([0-9a-fA-F]*\).*/\1/p' | tr 'A-F' 'a-f')
if [ -n "${ANDROID_CERT_SHA256:-}" ]; then
  wanted=$(printf '%s' "${ANDROID_CERT_SHA256}" | tr -d ': ' | tr 'A-F' 'a-f')
  [ "${found}" = "${wanted}" ] || { echo "signed with another key: ${found}, not ${wanted}" >&2; exit 1; }
fi
case "${certs}" in *"Android Debug"*) echo "this is a debug key, not a release key" >&2; exit 1 ;; esac

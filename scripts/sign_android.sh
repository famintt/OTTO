#!/usr/bin/env bash
# Stable release identity only. No key generation and no debug-key fallback.
set -euo pipefail
set +x
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[[ $# == 2 ]] || { echo 'Usage: bash scripts/sign_android.sh input.apk output.apk' >&2; exit 1; }
: "${OTTO_ANDROID_KEYSTORE_BASE64:?Stable signing keystore secret is required}"
: "${OTTO_ANDROID_STORE_PASSWORD:?Signing store password secret is required}"
: "${OTTO_ANDROID_KEY_PASSWORD:?Signing key password secret is required}"
: "${OTTO_ANDROID_KEY_ALIAS:?Signing key alias is required}"
: "${OTTO_ANDROID_CERT_SHA256:?Approved upgrade certificate fingerprint is required}"
: "${ANDROID_HOME:?Set ANDROID_HOME}"
APKSIGNER="${APKSIGNER:-$ANDROID_HOME/build-tools/37.0.0/apksigner}"
ZIPALIGN="${ZIPALIGN:-$ANDROID_HOME/build-tools/37.0.0/zipalign}"
[[ -s "$1" && -x "$APKSIGNER" && -x "$ZIPALIGN" ]] || { echo 'Missing APK or Android signing tools.' >&2; exit 1; }
[[ ! -e "$2" ]] || { echo 'Output APK already exists; inspect it before signing.' >&2; exit 1; }
umask 077
TEMP_SIGN="$(mktemp -d)"
trap 'rm -rf -- "$TEMP_SIGN"' EXIT
printf '%s' "$OTTO_ANDROID_KEYSTORE_BASE64" | base64 --decode > "$TEMP_SIGN/otto.jks"
"$ZIPALIGN" -f -p 4 "$1" "$TEMP_SIGN/aligned.apk"
"$APKSIGNER" sign --ks "$TEMP_SIGN/otto.jks" --ks-key-alias "$OTTO_ANDROID_KEY_ALIAS" \
  --ks-pass env:OTTO_ANDROID_STORE_PASSWORD --key-pass env:OTTO_ANDROID_KEY_PASSWORD \
  --out "$TEMP_SIGN/signed.apk" "$TEMP_SIGN/aligned.apk"
"$APKSIGNER" verify --verbose --print-certs "$TEMP_SIGN/signed.apk" > "$TEMP_SIGN/certificate.txt"
python3 "$ROOT/scripts/release_tools.py" certificate "$TEMP_SIGN/certificate.txt"
# Copy only after signature integrity and upgrade identity have both passed.
cp -- "$TEMP_SIGN/signed.apk" "$2"
printf 'Signed APK verified against the approved upgrade identity.\n'

#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

: "${RMS_ANDROID_KEYSTORE:?Set RMS_ANDROID_KEYSTORE to a private keystore outside this repository}"
: "${RMS_ANDROID_KEY_ALIAS:?Set RMS_ANDROID_KEY_ALIAS}"
keystore="$(realpath -e -- "$RMS_ANDROID_KEYSTORE")"
case "$keystore" in
    "$PWD"/*)
        echo "Keep the release keystore outside the repository." >&2
        exit 1
        ;;
esac
RMS_ANDROID_KEYSTORE="$keystore"
export RMS_ANDROID_KEYSTORE RMS_ANDROID_KEY_ALIAS

if [[ -z "${RMS_ANDROID_STORE_PASSWORD:-}" ]]; then
    read -r -s -p "Keystore password: " RMS_ANDROID_STORE_PASSWORD < /dev/tty
    echo
fi
if [[ -z "${RMS_ANDROID_KEY_PASSWORD:-}" ]]; then
    read -r -s -p "Key password: " RMS_ANDROID_KEY_PASSWORD < /dev/tty
    echo
fi
if [[ -z "$RMS_ANDROID_STORE_PASSWORD" || -z "$RMS_ANDROID_KEY_PASSWORD" ]]; then
    echo "Signing passwords must not be empty." >&2
    exit 1
fi
export RMS_ANDROID_STORE_PASSWORD RMS_ANDROID_KEY_PASSWORD

(
    cd android
    ./gradlew --no-daemon assembleRelease
)

apk="android/app/build/outputs/apk/release/app-release.apk"
if command -v apksigner >/dev/null 2>&1; then
    verifier="$(command -v apksigner)"
else
    sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
    verifier=""
    if [[ -n "$sdk" && -d "$sdk/build-tools" ]]; then
        verifier="$(find "$sdk/build-tools" -mindepth 2 -maxdepth 2 -type f -name apksigner | sort -V | tail -n 1)"
    fi
fi
if [[ -z "$verifier" ]]; then
    echo "APK built, but apksigner is unavailable; verify the signature before distribution: $apk" >&2
    exit 1
fi
"$verifier" verify --verbose "$apk"
sha256sum "$apk"
echo "Signed APK: $apk"

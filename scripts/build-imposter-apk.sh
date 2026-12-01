#!/usr/bin/env bash
# Build the offline Imposter compatibility probe using a verified release fixture.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

if [ "$#" != 2 ] || [[ ! "$2" =~ ^[a-f0-9]{64}$ ]]; then
  echo "Usage: $0 <verified-release-directory> <expected-release-manifest-sha256>" >&2
  exit 2
fi
RELEASE=$(realpath "$1")
ABIS=${ANDROID_ABIS:-x86_64}
case "$ABIS" in
  x86_64|arm64-v8a|x86_64,arm64-v8a|arm64-v8a,x86_64) ;;
  *) echo "Use x86_64, arm64-v8a, or both separated by a comma." >&2; exit 2 ;;
esac
SDK=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
: "${SDK:?Set ANDROID_HOME to the Android SDK root}"
export ANDROID_HOME="$SDK"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$SDK/ndk/27.2.12479018}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}"
GRADLE=${GRADLE:-gradle}

python3 "$ROOT/scripts/verify-imposter-apk.py" --release "$RELEASE" --manifest-sha256 "$2"
test -x "$SDK/build-tools/35.0.0/zipalign"
test -f "$SDK/platforms/android-35/android.jar"
command -v "$GRADLE" >/dev/null

if [ ! -d vendor/wasmer-7.1.0 ] || ! grep -q '^imposter-legacy-grant =' vendor/holochain-0.7.1/Cargo.toml; then
  bash scripts/vendor-holochain.sh
fi

mkdir -p "$ROOT/target"
STAGE=$(mktemp -d "$ROOT/target/imposter-apk.XXXXXXXX")
trap 'rm -rf -- "$STAGE"' EXIT
mkdir -p "$STAGE/assets"
cp "$RELEASE/frontend/deployment.json" "$RELEASE/frontend/imposter-browser-poc.happ" "$STAGE/assets/"

IFS=',' read -ra BUILD_ABIS <<< "$ABIS"
for abi in "${BUILD_ABIS[@]}"; do
  source "$ROOT/scripts/android-abi-env.sh" "$abi"
  cargo build --locked --release --target "$RUST_TARGET" --lib -p imposter-android-native
  LIB="$ROOT/target/$RUST_TARGET/release/libimposter_android_native.so"
  verify_android_elf "$LIB"
  mkdir -p "$STAGE/jniLibs/$ABI"
  cp "$LIB" "$STAGE/jniLibs/$ABI/"
done

PROJECT="$ROOT/android/imposter-mobile"
"$GRADLE" --project-dir "$PROJECT" --no-daemon --max-workers=1 assembleDebug \
  -PandroidAbis="$ABIS" -PimposterStaging="$STAGE"
APK="$PROJECT/app/build/outputs/apk/debug/app-debug.apk"
python3 "$ROOT/scripts/verify-imposter-apk.py" --release "$RELEASE" \
  --manifest-sha256 "$2" --apk "$APK" --abis "$ABIS"
printf 'Debug probe APK %s\n' "$APK"

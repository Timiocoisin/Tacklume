#!/bin/bash
set -euo pipefail
platform="$(cd "$(dirname "$0")/.." && pwd)"
configuration=release
architectures=()
for argument in "$@"; do
    case "$argument" in
        --debug) configuration=debug ;;
        --universal) architectures=(--arch arm64 --arch x86_64) ;;
        *) echo "Usage: $0 [--debug] [--universal]" >&2; exit 2 ;;
    esac
done
[[ "$(uname -s)" == Darwin ]] || { echo 'Build on macOS with Swift 6 or later.' >&2; exit 1; }
xcrun swift build --package-path "$platform" --configuration "$configuration" ${architectures[@]+"${architectures[@]}"}
bin_path="$(xcrun swift build --package-path "$platform" --configuration "$configuration" ${architectures[@]+"${architectures[@]}"} --show-bin-path)"
app="$platform/dist/Tacklume.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin_path/Tacklume" "$app/Contents/MacOS/Tacklume"
cp "$platform/Resources/Info.plist" "$app/Contents/Info.plist"
iconset="$platform/.build/Tacklume.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$platform/../docs/images/logo.png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$platform/../docs/images/logo.png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Tacklume.icns"
codesign --force --sign - --identifier cn.tacklume.desktop "$app"
codesign --verify --strict "$app"
echo "Built $app"

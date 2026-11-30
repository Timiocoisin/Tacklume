#!/bin/bash
set -euo pipefail
platform="$(cd "$(dirname "$0")/.." && pwd)"
xcrun swift test --package-path "$platform" --disable-xctest "$@"

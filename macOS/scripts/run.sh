#!/bin/bash
set -euo pipefail
platform="$(cd "$(dirname "$0")/.." && pwd)"
"$platform/scripts/build.sh" --debug
open "$platform/dist/Tacklume.app" --args "$@"

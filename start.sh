#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

PROFILE_ARGS=()
MODE="debug"

for arg in "$@"; do
  case "$arg" in
    --release|-r)
      PROFILE_ARGS+=(--release)
      MODE="release"
      ;;
    --help|-h)
      echo "Usage: ./start.sh [--release]"
      echo "Builds (if needed) and launches the OmniView desktop app."
      exit 0
      ;;
    *)
      echo "Unknown option: $arg" >&2
      echo "Usage: ./start.sh [--release]" >&2
      exit 1
      ;;
  esac
done

echo "Starting OmniView ($MODE build)..."
exec cargo +stable run --bin omniview "${PROFILE_ARGS[@]}"

#!/usr/bin/env bash
set -euo pipefail

# Installs OmniView into ~/.local for the current user without modifying default apps.
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
APP_DIR="${PREFIX}/share/applications"
ICON_DIR="${PREFIX}/share/icons/hicolor"

RELEASE_BIN="${ROOT_DIR}/target/release/omniview"
if [[ ! -x "${RELEASE_BIN}" ]]; then
  echo "Release binary not found at ${RELEASE_BIN}." >&2
  echo "Run: cargo build --release --bin omniview" >&2
  exit 1
fi

mkdir -p "${BIN_DIR}" "${APP_DIR}"
install -m 755 "${RELEASE_BIN}" "${BIN_DIR}/omniview"

# Copy optional native PDFium library alongside binary if present.
if [[ -f "${ROOT_DIR}/vendor/pdfium/lib/libpdfium.so" ]]; then
  install -m 644 "${ROOT_DIR}/vendor/pdfium/lib/libpdfium.so" "${BIN_DIR}/libpdfium.so"
fi

# Copy optional isolated helper bridges alongside binary if built.
for bridge in wordcraft-bridge deckcraft-bridge; do
  BRIDGE_BIN="${ROOT_DIR}/tools/${bridge}/target/release/${bridge}"
  if [[ -x "${BRIDGE_BIN}" ]]; then
    install -m 755 "${BRIDGE_BIN}" "${BIN_DIR}/${bridge}"
  fi
done

# Install multi-size Freedesktop icons.
for s in 16 24 32 48 64 128 256 512; do
  src="${ROOT_DIR}/assets/icons/hicolor/${s}x${s}/apps/omniview.png"
  if [[ -f "${src}" ]]; then
    mkdir -p "${ICON_DIR}/${s}x${s}/apps"
    install -m 644 "${src}" "${ICON_DIR}/${s}x${s}/apps/omniview.png"
  fi
done

install -m 644 "${ROOT_DIR}/packaging/linux/io.omniview.OmniView.desktop" \
  "${APP_DIR}/io.omniview.OmniView.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICON_DIR}" >/dev/null 2>&1 || true
fi

echo "Installed OmniView into ${PREFIX}."
echo "Default file associations were NOT changed automatically."
echo "You can launch OmniView from your application menu or run: omniview"

#!/usr/bin/env sh
set -eu

# OmniView one-line Linux installer (no sudo required).
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/psdtech07-pixel/OmniView/main/packaging/linux/install.sh | sh

REPO="psdtech07-pixel/OmniView"
PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
LIB_DIR="${PREFIX}/lib/omniview"
APP_DIR="${PREFIX}/share/applications"
ICON_DIR="${PREFIX}/share/icons/hicolor"

ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) ARCH_LABEL="x86_64" ;;
  *)
    echo "Error: unsupported architecture '${ARCH}'. Currently only Linux x86_64 releases are published." >&2
    exit 1
    ;;
esac

for cmd in curl tar sha256sum; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Error: required tool '${cmd}' is not installed." >&2
    exit 1
  fi
done

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT INT TERM

echo "Fetching latest OmniView release metadata from github.com/${REPO}..."
RELEASE_JSON="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest")"
TARBALL_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE '"browser_download_url": *"[^"]+linux-x86_64\.tar\.gz"' | head -n1 | sed 's/.*"\(https:[^"]*\)"/\1/')"
SUMS_URL="$(printf '%s' "$RELEASE_JSON" | grep -oE '"browser_download_url": *"[^"]+SHA256SUMS"' | head -n1 | sed 's/.*"\(https:[^"]*\)"/\1/')"

if [ -z "$TARBALL_URL" ] || [ -z "$SUMS_URL" ]; then
  echo "Error: could not find linux-${ARCH_LABEL}.tar.gz or SHA256SUMS in the latest release." >&2
  exit 1
fi

TARBALL_NAME="$(basename "$TARBALL_URL")"
echo "Downloading ${TARBALL_NAME}..."
curl -fL "$TARBALL_URL" -o "${TMP_DIR}/${TARBALL_NAME}"
curl -fsSL "$SUMS_URL" -o "${TMP_DIR}/SHA256SUMS"

echo "Verifying SHA-256 checksum..."
EXPECTED_LINE="$(grep "  ${TARBALL_NAME}$" "${TMP_DIR}/SHA256SUMS" || true)"
if [ -z "$EXPECTED_LINE" ]; then
  echo "Error: checksum entry for ${TARBALL_NAME} not found in SHA256SUMS." >&2
  exit 1
fi
(cd "$TMP_DIR" && printf '%s\n' "$EXPECTED_LINE" | sha256sum -c -)

echo "Extracting to ${PREFIX}..."
tar -xzf "${TMP_DIR}/${TARBALL_NAME}" -C "$TMP_DIR"
PKG_DIR="${TMP_DIR}/${TARBALL_NAME%.tar.gz}"

mkdir -p "$BIN_DIR" "$LIB_DIR" "$APP_DIR"
install -m 755 "${PKG_DIR}/omniview" "${LIB_DIR}/omniview"
[ -f "${PKG_DIR}/libpdfium.so" ] && install -m 644 "${PKG_DIR}/libpdfium.so" "${LIB_DIR}/libpdfium.so"
for bridge in wordcraft-bridge deckcraft-bridge; do
  if [ -x "${PKG_DIR}/${bridge}" ]; then
    install -m 755 "${PKG_DIR}/${bridge}" "${LIB_DIR}/${bridge}"
  fi
done

cat > "${BIN_DIR}/omniview" <<EOF
#!/usr/bin/env sh
exec "${LIB_DIR}/omniview" "\$@"
EOF
chmod 755 "${BIN_DIR}/omniview"

if [ -d "${PKG_DIR}/assets/icons/hicolor" ]; then
  cp -r "${PKG_DIR}/assets/icons/hicolor/." "${ICON_DIR}/"
fi

if [ -f "${PKG_DIR}/packaging/linux/io.omniview.OmniView.desktop" ]; then
  install -m 644 "${PKG_DIR}/packaging/linux/io.omniview.OmniView.desktop" \
    "${APP_DIR}/io.omniview.OmniView.desktop"
fi

command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APP_DIR" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$ICON_DIR" >/dev/null 2>&1 || true

echo ""
echo "OmniView installed successfully!"
echo "  Binary:   ${BIN_DIR}/omniview"
echo "  Desktop:  ${APP_DIR}/io.omniview.OmniView.desktop"
echo "  Default file associations were NOT changed automatically."
case ":${PATH}:" in
  *":${BIN_DIR}:"*) echo "Run: omniview" ;;
  *) echo "Note: add ${BIN_DIR} to your PATH, or run: ${BIN_DIR}/omniview" ;;
esac

#!/usr/bin/env sh
set -eu

REPO="lessmost/redmark"
INSTALL_DIR="${REDMARK_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${REDMARK_VERSION:-}"

need() {
    command -v "$1" >/dev/null 2>&1 || {
        echo "error: required command '$1' not found" >&2
        exit 1
    }
}

need curl
need tar

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Darwin) os_part="apple-darwin" ;;
    Linux)  os_part="unknown-linux-gnu" ;;
    *)
        echo "error: unsupported OS: $OS" >&2
        exit 1
        ;;
esac

case "$ARCH" in
    arm64|aarch64) arch_part="aarch64" ;;
    x86_64|amd64)  arch_part="x86_64" ;;
    *)
        echo "error: unsupported architecture: $ARCH" >&2
        exit 1
        ;;
esac

TARGET="${arch_part}-${os_part}"

if [ -z "$VERSION" ]; then
    # Resolve latest release tag via GitHub redirect (avoids API rate limits).
    LATEST_URL="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest")"
    VERSION="${LATEST_URL##*/}"
    if [ -z "$VERSION" ] || [ "$VERSION" = "latest" ]; then
        echo "error: could not determine latest release version" >&2
        exit 1
    fi
fi

ARCHIVE="redmark-${VERSION}-${TARGET}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT INT TERM

echo "Downloading redmark ${VERSION} (${TARGET})..."
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMP}/${ARCHIVE}"
curl -fsSL "${BASE_URL}/SHA256SUMS.txt" -o "${TMP}/SHA256SUMS.txt"

# Verify SHA-256 checksum.
EXPECTED="$(awk -v f="$ARCHIVE" '$2 == f { print $1 }' "${TMP}/SHA256SUMS.txt")"
if [ -z "$EXPECTED" ]; then
    echo "error: checksum for ${ARCHIVE} not found in SHA256SUMS.txt" >&2
    exit 1
fi

if command -v shasum >/dev/null 2>&1; then
    ACTUAL="$(shasum -a 256 "${TMP}/${ARCHIVE}" | awk '{ print $1 }')"
elif command -v sha256sum >/dev/null 2>&1; then
    ACTUAL="$(sha256sum "${TMP}/${ARCHIVE}" | awk '{ print $1 }')"
else
    echo "warning: neither shasum nor sha256sum found; skipping checksum verification" >&2
    ACTUAL="$EXPECTED"
fi

if [ "$ACTUAL" != "$EXPECTED" ]; then
    echo "error: checksum mismatch for ${ARCHIVE}" >&2
    exit 1
fi

tar -xzf "${TMP}/${ARCHIVE}" -C "${TMP}"
mkdir -p "${INSTALL_DIR}"
install -m 755 "${TMP}/redmark-${VERSION}-${TARGET}/redmark" "${INSTALL_DIR}/redmark"

echo "Installed redmark ${VERSION} to ${INSTALL_DIR}/redmark"
case ":${PATH}:" in
    *":${INSTALL_DIR}:"*) ;;
    *)
        echo ""
        echo "Add ${INSTALL_DIR} to your PATH:"
        echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
        ;;
esac

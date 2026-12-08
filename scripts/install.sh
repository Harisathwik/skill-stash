#!/bin/sh
set -e

REPO="Harisathwik/skill-stash"
VERSION=$(curl -s "https://api.github.com/repos/$REPO/releases/latest" | grep '"tag_name"' | cut -d'"' -f4)

if [ -z "$VERSION" ]; then
    echo "Error: could not determine latest version"
    exit 1
fi

OS=$(uname -s | tr '[:upper:]' '[:lower:]')
ARCH=$(uname -m)

case "$ARCH" in
    x86_64|amd64) ARCH="x86_64" ;;
    aarch64|arm64) ARCH="aarch64" ;;
    *) echo "Unsupported architecture: $ARCH"; exit 1 ;;
esac

case "$OS" in
    linux) BINARY="skill-stash-${ARCH}-linux" ;;
    darwin) BINARY="skill-stash-${ARCH}-darwin" ;;
    *) echo "Unsupported OS: $OS (use install.ps1 for Windows)"; exit 1 ;;
esac

URL="https://github.com/$REPO/releases/download/$VERSION/$BINARY"
DEST="${INSTALL_DIR:-/usr/local/bin}/skill-stash"

echo "Installing skill-stash $VERSION for $OS/$ARCH..."
curl -fsSL "$URL" -o "$DEST"
chmod +x "$DEST"
echo "Installed skill-stash $VERSION to $DEST"
"$DEST" --version

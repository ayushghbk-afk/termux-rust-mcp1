#!/bin/sh
# Installs termux-rust-mcp1 on Linux: downloads the latest prebuilt binary from GitHub Releases.
set -e
REPO="ayushghbk-afk/termux-rust-mcp1"
DEST="$HOME/.termux-mcp-linux"
mkdir -p "$DEST"
URL="https://github.com/$REPO/releases/latest/download/termux-rust-mcp1-linux-x64"
curl -fsSL "$URL" -o "$DEST/termux-rust-mcp1"
chmod +x "$DEST/termux-rust-mcp1"
echo "Installed to $DEST. Run: $DEST/termux-rust-mcp1"

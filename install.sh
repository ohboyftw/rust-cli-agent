#!/usr/bin/env bash
set -euo pipefail

REPO="OWNER/rust-cli-agent"
BINARY_NAME="rca"
INSTALL_DIR="/usr/local/bin"

# Detect OS
OS="$(uname -s)"
case "$OS" in
  Linux)  OS_TARGET="unknown-linux-musl" ;;
  Darwin) OS_TARGET="apple-darwin" ;;
  *)
    echo "Error: Unsupported operating system: $OS"
    echo "This installer supports Linux and macOS only."
    exit 1
    ;;
esac

# Detect architecture
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64)  ARCH_TARGET="x86_64" ;;
  aarch64|arm64) ARCH_TARGET="aarch64" ;;
  *)
    echo "Error: Unsupported architecture: $ARCH"
    echo "This installer supports x86_64 and aarch64 only."
    exit 1
    ;;
esac

# aarch64 Linux is not in the release matrix
if [ "$ARCH_TARGET" = "aarch64" ] && [ "$OS" = "Linux" ]; then
  echo "Error: aarch64-unknown-linux-musl is not available in prebuilt releases."
  echo "Please build from source: cargo install --git https://github.com/$REPO"
  exit 1
fi

TARGET="${ARCH_TARGET}-${OS_TARGET}"
ARCHIVE="rca-${TARGET}.tar.gz"

echo "Detected platform: ${TARGET}"
echo "Fetching latest release from github.com/${REPO}..."

# Get the latest release download URL
DOWNLOAD_URL="https://github.com/${REPO}/releases/latest/download/${ARCHIVE}"

# Create a temporary directory
TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

echo "Downloading ${ARCHIVE}..."
if command -v curl &>/dev/null; then
  curl -fSL "$DOWNLOAD_URL" -o "${TMPDIR}/${ARCHIVE}"
elif command -v wget &>/dev/null; then
  wget -q "$DOWNLOAD_URL" -O "${TMPDIR}/${ARCHIVE}"
else
  echo "Error: Neither curl nor wget found. Please install one and retry."
  exit 1
fi

echo "Extracting..."
tar xzf "${TMPDIR}/${ARCHIVE}" -C "$TMPDIR"

echo "Installing ${BINARY_NAME} to ${INSTALL_DIR}..."
if [ -w "$INSTALL_DIR" ]; then
  mv "${TMPDIR}/${BINARY_NAME}" "${INSTALL_DIR}/${BINARY_NAME}"
else
  sudo mv "${TMPDIR}/${BINARY_NAME}" "${INSTALL_DIR}/${BINARY_NAME}"
fi

chmod +x "${INSTALL_DIR}/${BINARY_NAME}"

echo ""
echo "Successfully installed ${BINARY_NAME} to ${INSTALL_DIR}/${BINARY_NAME}"
echo "Run '${BINARY_NAME} --help' to get started."

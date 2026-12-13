#!/usr/bin/env bash
# Package the binaries in bin/ as intuicam-<version>-<platform> with licences
# and README-BINARY.txt. Usage: packaging/package.sh <platform>
# Writes the archive and its .sha256 to the current directory and, on GitHub
# Actions, `archive=<file>` to $GITHUB_OUTPUT.
set -euo pipefail
platform="$1"
if [[ "${GITHUB_REF:-}" == refs/tags/* ]]; then
  version="$GITHUB_REF_NAME"
else
  version="$(git rev-parse --short HEAD)"
fi
name="intuicam-${version}-${platform}"
ver_plain="${version#v}"
mkdir -p "dist/$name"
cp LICENSE THIRD_PARTY_NOTICES.md README.md packaging/README-BINARY.txt "dist/$name/"
# Licence texts and copyright notices of the bundled crates (issue #293); their
# MIT/Apache/BSD/... licences require them in every binary copy. Needs cargo-about.
cargo about generate --locked --workspace --fail -c about.toml packaging/about.hbs \
  -o "dist/$name/THIRD_PARTY_LICENSES.html"
grep -q 'MIT License' "dist/$name/THIRD_PARTY_LICENSES.html"

case "$platform" in
  linux-*)
    cp bin/intuicam-app bin/intuicam "dist/$name/"
    archive="$name.tar.gz"
    tar -C dist -czf "$archive" "$name"
    sha256sum "$archive" > "$archive.sha256"
    ;;
  windows-*)
    cp bin/intuicam-app.exe bin/intuicam.exe "dist/$name/"
    archive="$name.zip"
    (cd dist && 7z a -tzip "../$archive" "$name" >/dev/null)
    sha256sum "$archive" > "$archive.sha256"
    ;;
  macos-*)
    app="dist/$name/IntuiCAM.app"
    mkdir -p "$app/Contents/MacOS"
    cp bin/intuicam-app "$app/Contents/MacOS/intuicam-app"
    cp bin/intuicam "dist/$name/intuicam"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>intuicam-app</string>
  <key>CFBundleIdentifier</key><string>io.github.niklasdathe.intuicam</string>
  <key>CFBundleName</key><string>IntuiCAM</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${ver_plain}</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    archive="$name.zip"
    ditto -c -k --keepParent "dist/$name" "$archive"
    shasum -a 256 "$archive" > "$archive.sha256"
    ;;
  *) echo "unknown platform $platform" >&2; exit 1 ;;
esac
cat "$archive.sha256"
if [ -n "${GITHUB_OUTPUT:-}" ]; then echo "archive=$archive" >> "$GITHUB_OUTPUT"; fi

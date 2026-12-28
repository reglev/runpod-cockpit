#!/usr/bin/env bash
# Package a previously built release binary for the current platform.
#
#   tools/package.sh [TARGET]      # TARGET: Rust target triple, default: host
#
# Writes target/dist/vX.Y.Z/runpod-cockpit-vX.Y.Z-<target>.tar.gz (zip on
# Windows), on macOS additionally the app bundle runpod-cockpit-vX.Y.Z-<target>.app.zip,
# and appends every archive to SHA256SUMS in the same folder. The CI release
# workflow and the manual process in docs/RELEASES.md both use this script.
set -euo pipefail
export LC_ALL=C

cd "$(git rev-parse --show-toplevel)"
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
[ -n "$version" ] || { echo 'No version in Cargo.toml.' >&2; exit 1; }
grep -Fq "## [$version]" CHANGELOG.md || { echo "Missing changelog entry for $version." >&2; exit 1; }

target="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
case "$target" in
  *-windows-*) exe=".exe" ;;
  *) exe="" ;;
esac
binary="target/$target/release/runpod-cockpit$exe"
[ -f "$binary" ] || binary="target/release/runpod-cockpit$exe"
[ -f "$binary" ] || { echo "Build the release binary first: cargo build --release --locked --target $target" >&2; exit 1; }

# The Windows build uses the GUI subsystem and prints nothing to a console;
# a cross-compiled binary (target != host) cannot run here either.
host="$(rustc -vV | sed -n 's/^host: //p')"
if [ -z "$exe" ] && [ "$target" = "$host" ]; then
  [ "$("$binary" --version)" = "Runpod Cockpit $version" ] || {
    echo "Binary reports '$("$binary" --version)', expected 'Runpod Cockpit $version'." >&2
    exit 1
  }
fi

name="runpod-cockpit-v$version-$target"
out="target/dist/v$version"
mkdir -p "$out"
stage=$(mktemp -d "$out/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT

mkdir -p "$stage/$name"
cp "$binary" "$stage/$name/runpod-cockpit$exe"
cp README.md CHANGELOG.md "$stage/$name/"
[ -f LICENSE ] && cp LICENSE "$stage/$name/"

checksum() { # checksum <file in $out>
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$out" && sha256sum "$1" >> SHA256SUMS)
  else
    (cd "$out" && shasum -a 256 "$1" >> SHA256SUMS)
  fi
}

if [ -n "$exe" ]; then
  archive="$name.zip"
  rm -f "$out/$archive"
  if command -v 7z >/dev/null 2>&1; then
    (cd "$stage" && 7z a -tzip -bso0 -bsp0 "../$archive" "$name")
  else
    powershell -NoProfile -Command \
      "Compress-Archive -Path '$stage/$name' -DestinationPath '$out/$archive' -Force"
  fi
else
  strip "$stage/$name/runpod-cockpit" 2>/dev/null || true
  archive="$name.tar.gz"
  tar -czf "$out/$archive" -C "$stage" "$name"
fi
checksum "$archive"
echo "$out/$archive"

case "$target" in
  *-apple-darwin)
    # Minimal app bundle so the Cockpit can live in /Applications. Unsigned:
    # first start via right-click > Open, or remove the quarantine flag.
    app="$stage/Runpod Cockpit.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp "$stage/$name/runpod-cockpit" "$app/Contents/MacOS/runpod-cockpit"
    iconset="$stage/icon.iconset"
    mkdir -p "$iconset"
    for size in 16 32 64 128 256 512; do
      sips -z "$size" "$size" assets/runpod-icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
      double=$((size * 2))
      sips -z "$double" "$double" assets/runpod-icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$iconset" -o "$app/Contents/Resources/runpod-cockpit.icns"
    cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Runpod Cockpit</string>
  <key>CFBundleDisplayName</key><string>Runpod Cockpit</string>
  <key>CFBundleIdentifier</key><string>io.github.reglev.runpod-cockpit</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>runpod-cockpit</string>
  <key>CFBundleIconFile</key><string>runpod-cockpit</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    app_archive="$name.app.zip"
    rm -f "$out/$app_archive"
    (cd "$stage" && ditto -c -k --keepParent "Runpod Cockpit.app" "../$app_archive")
    checksum "$app_archive"
    echo "$out/$app_archive"
    ;;
esac

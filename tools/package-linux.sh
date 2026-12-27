#!/bin/sh
# Package a previously built release. Run from the repository root.
set -eu
export LC_ALL=C
version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
binary=target/release/runpod-cockpit
[ -n "$version" ] && [ "$("$binary" --version)" = "Runpod Cockpit $version" ] || {
    echo 'Build the matching release binary first.' >&2
    exit 1
}
grep -Fq "## [$version]" CHANGELOG.md || { echo 'Missing changelog entry.' >&2; exit 1; }
archive="runpod-cockpit-linux-$(uname -m).tar.gz"
out="target/dist/v$version"
mkdir -p "$out"
stage=$(mktemp -d "$out/stage.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
install -m 755 "$binary" "$stage/runpod-cockpit"
strip "$stage/runpod-cockpit"
tar -czf "$out/$archive" -C "$stage" runpod-cockpit
(cd "$out" && sha256sum "$archive" > SHA256SUMS)
echo "$out/$archive"

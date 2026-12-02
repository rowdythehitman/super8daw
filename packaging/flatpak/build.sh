#!/usr/bin/env bash
# Build SUPER8 as a Flatpak and export a single-file bundle to dist/.
#
# Needs (one-time):
#   flatpak install flathub org.flatpak.Builder \
#       org.freedesktop.Sdk//26.08 org.freedesktop.Sdk.Extension.rust-stable//26.08
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
APP=io.github.super8daw.Super8
VERSION="$(grep -m1 '^version' "$ROOT/Cargo.toml" | cut -d'"' -f2)"
BUNDLE="$ROOT/dist/super8-$VERSION-$(uname -m).flatpak"

if command -v flatpak-builder >/dev/null; then
    BUILDER=(flatpak-builder)
else
    BUILDER=(flatpak run --command=flatpak-builder org.flatpak.Builder)
fi

# make sure the SDK + Rust extension are there (done on the host: the sandboxed
# builder can't always reach your flatpak remotes)
for ref in org.freedesktop.Sdk//26.08 org.freedesktop.Sdk.Extension.rust-stable//26.08 org.freedesktop.Platform//26.08; do
    # system-wide: the sandboxed builder resolves SDK extensions from the system installation
    flatpak info --system "$ref" >/dev/null 2>&1 || flatpak install --system -y flathub "$ref"
done

cd "$HERE"
"${BUILDER[@]}" --user --force-clean --ccache --repo=repo build-dir "$APP.yml"
mkdir -p "$ROOT/dist"
flatpak build-bundle repo "$BUNDLE" "$APP" \
    --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo
echo
echo "Bundle: $BUNDLE"
echo "Install: flatpak install --user \"$BUNDLE\""
echo "Run:     flatpak run $APP"

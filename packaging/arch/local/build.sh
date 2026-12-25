#!/bin/sh
# packaging/arch/local/build.sh [makepkg arguments, e.g. -si]
# Runs makepkg from a scratch folder: it writes pkgver() back and builds beside the PKGBUILD.
# REPRISE_MAKEPKG_DIR moves the scratch.
# cargo's target/ stays there between runs, but cargo never deletes a unit: it goes when rustc or
# Cargo.lock changed since the last run.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
scratch=${REPRISE_MAKEPKG_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/reprise-makepkg}
mkdir -p "$scratch/start" "$scratch/build" "$scratch/pkg"
key=$({ RUSTUP_TOOLCHAIN=stable rustc -vV 2>/dev/null || true; cat "$repo/Cargo.lock"; } | sha256sum | cut -d' ' -f1)
if [ "$(cat "$scratch/target.key" 2>/dev/null)" != "$key" ]; then
    rm -rf "$scratch"/build/*/src/target
    echo "$key" >"$scratch/target.key"
fi
cp "$here/../PKGBUILD" "$scratch/start/PKGBUILD"
cp "$here/../reprise.install" "$scratch/start/reprise.install"
cd "$scratch/start"
REPRISE_REPO="$repo" BUILDDIR="$scratch/build" PKGDEST="$scratch/pkg" exec makepkg "$@"

#!/bin/sh
# Fails with the package names in the .deb's Recommends and Suggests that apt does not know.
# Usage: check-optional.sh PACKAGE.deb (run after apt-get update).
set -u
deb=$1
missing=
for field in Recommends Suggests; do
    for name in $(dpkg-deb -f "$deb" "$field" | tr ',|' '\n\n' | sed 's/(.*//; s/[[:space:]]//g'); do
        apt-get install -s -y --no-install-recommends "$name" >/dev/null 2>&1 || missing="$missing $field:$name"
    done
done
if [ -n "$missing" ]; then
    echo "::error::apt does not know:$missing"
    exit 1
fi

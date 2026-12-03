#!/usr/bin/env bash
# Install the shared desktop entry, icons and AppStream metadata under a staged prefix.
set -euo pipefail
if [[ $# != 1 || $1 != /* || $1 = / ]]; then
    printf 'Usage: %s /absolute/staging/prefix\n' "$0" >&2
    exit 2
fi

here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
root=$(cd -- "$here/../.." && pwd)
prefix=$1
app_id=io.github.k0zino.WriterCopilot

install -Dm644 "$root/LICENSE-MIT" "$prefix/share/licenses/$app_id/LICENSE-MIT"
install -Dm644 "$root/LICENSE-APACHE" "$prefix/share/licenses/$app_id/LICENSE-APACHE"
install -Dm644 "$here/$app_id.desktop" "$prefix/share/applications/$app_id.desktop"
install -Dm644 "$here/$app_id.svg" "$prefix/share/icons/hicolor/scalable/apps/$app_id.svg"
install -Dm644 "$here/$app_id-symbolic.svg" "$prefix/share/icons/hicolor/symbolic/apps/$app_id-symbolic.svg"
install -Dm644 "$here/$app_id.metainfo.xml" "$prefix/share/metainfo/$app_id.metainfo.xml"

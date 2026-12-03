#!/usr/bin/env bash
# Package native Debian/Ubuntu Linux x86_64 builds without installing them.
set -euo pipefail
export LC_ALL=C
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."

for tool in cargo rustc jq dpkg dpkg-deb dpkg-shlibdeps desktop-file-validate appstreamcli strip readelf tar gzip sha256sum; do
    command -v "$tool" >/dev/null || { printf 'Missing build tool: %s\n' "$tool" >&2; exit 1; }
done
host=$(rustc -vV | awk '$1 == "host:" { print $2 }')
if [[ $host != x86_64-unknown-linux-gnu || $(dpkg --print-architecture) != amd64 ]]; then
    printf '%s\n' 'This packaging script requires a native Debian/Ubuntu amd64 host.' >&2
    exit 1
fi

export CARGO_TARGET_DIR
CARGO_TARGET_DIR=$(realpath -m -- "${CARGO_TARGET_DIR:-target/dist-build}")
if [[ -z ${SOURCE_DATE_EPOCH:-} ]]; then
    if command -v git >/dev/null && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
        SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
    else
        SOURCE_DATE_EPOCH=$(date +%s)
    fi
fi
export SOURCE_DATE_EPOCH
version=$(cargo metadata --locked --no-deps --format-version=1 | jq -er '.packages[] | select(.name == "writercopilot") | .version')
notes="packaging/release-notes/v$version.md"
[[ -f $notes ]] || { printf 'Missing release notes: %s\n' "$notes" >&2; exit 1; }
maintainer=${WRITER_RELEASE_MAINTAINER:-'Writer Copilot <release@writercopilot.invalid>'}
if [[ $maintainer == *$'\n'* || $maintainer == *$'\r'* ]]; then
    printf '%s\n' 'WRITER_RELEASE_MAINTAINER must be a single line.' >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
out="dist/v$version"
app_id=io.github.k0zino.WriterCopilot
binary="$CARGO_TARGET_DIR/release/writercopilot"
pkg="$work/debian/writercopilot"
bundle="writercopilot-tui-$version-linux-x86_64"
deb="writercopilot_${version}_amd64.deb"

stage_docs() {
    local dest=$1 file
    shift
    install -Dm644 README.md "$dest/README.md"
    install -Dm644 "$notes" "$dest/RELEASE_NOTES.md"
    install -Dm644 "$notes" "$dest/$notes"
    install -Dm644 packaging/linux/copyright "$dest/copyright"
    install -Dm644 LICENSE-MIT "$dest/LICENSE-MIT"
    install -Dm644 LICENSE-APACHE "$dest/LICENSE-APACHE"
    # Ship only the bundled samples and docs, never a live project's data.
    for file in 'examples/改稿示例.md' examples/paper.tex examples/revision-sample.docx examples/ink.palette \
        docs/desktop-preview.png docs/palette-preview.png docs/markdown-preview.png docs/latex-preview.png; do
        install -Dm644 "$file" "$dest/$file"
    done

    cargo metadata --locked --format-version=1 --filter-platform "$host" "$@" >"$work/dependencies.json"
    jq -r '
        [.resolve.nodes[].id] as $ids
        | .packages | sort_by(.name, .version)[]
        | select(.source != null and (.id as $id | $ids | index($id)))
        | [.name, .version, (.license // "see license file"), (.license_file // ""), .manifest_path]
        | join("\u001f")
    ' "$work/dependencies.json" >"$work/licenses"
    printf '%s\n\n' 'Resolved Rust dependencies (may include build-time dependencies):' >"$dest/THIRD-PARTY.txt"
    local name ver license license_file manifest crate dir
    while IFS=$'\x1f' read -r name ver license license_file manifest; do
        crate=${manifest%/*}
        dir="$dest/THIRD-PARTY/$name-$ver"
        printf '%s %s — %s · https://crates.io/crates/%s/%s\n' "$name" "$ver" "$license" "$name" "$ver" >>"$dest/THIRD-PARTY.txt"
        while IFS= read -r -d '' file; do
            install -Dm644 "$crate/$file" "$dir/$file"
        done < <(cd -- "$crate" && find . -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' \
            -o -iname 'copyright*' -o -iname 'notice*' -o -iname 'unlicense*' -o -ipath '*/licenses/*' \) -printf '%P\0')
        if [[ -n $license_file ]]; then
            [[ $license_file = /* ]] || license_file="$crate/$license_file"
            install -Dm644 "$license_file" "$dir/${license_file##*/}"
        fi
        if [[ $license == *MPL-2.0* ]]; then
            mkdir -p "$dest/THIRD-PARTY-SOURCE"
            tar -czf "$dest/THIRD-PARTY-SOURCE/$name-$ver.tar.gz" --exclude=.cargo-ok -C "$crate" .
        fi
    done <"$work/licenses"

    local sysroot std_pkg
    sysroot=$(rustc --print sysroot)
    for file in "$sysroot"/share/doc/rust/{COPYRIGHT,LICENSE*}; do
        [[ ! -f $file ]] || install -Dm644 "$file" "$dest/THIRD-PARTY/rust-toolchain/${file##*/}"
    done
    if command -v dpkg-query >/dev/null; then
        for file in "$(rustc --print target-libdir)"/libstd-*.rlib; do
            [[ -f $file ]] || continue
            std_pkg=$(dpkg-query -S "$file" 2>/dev/null | awk -F': ' 'NR == 1 { sub(/:.*/, "", $1); print $1 }' || true)
            file="/usr/share/doc/$std_pkg/copyright"
            [[ -z $std_pkg || ! -f $file ]] || install -Dm644 "$file" "$dest/THIRD-PARTY/rust-toolchain/copyright"
        done
    fi
}

# The minimum GTK version also applies to CSS variables, which aren't ELF symbols.
desktop_depends() {
    local report spec name floor found result=()
    local -A floors=( [libgtk-4-1]=4.16 [libadwaita-1-0]=1.6 )
    local -a deps
    printf 'Source: writercopilot\n\nPackage: writercopilot\nArchitecture: any\nDescription: Manuscript revision workbench\n' >"$work/debian/control"
    report=$(cd -- "$work" && dpkg-shlibdeps -O --warnings=0 -edebian/writercopilot/usr/bin/writercopilot)
    [[ $report == shlibs:Depends=* ]] || { printf 'Unexpected dpkg-shlibdeps output: %s\n' "$report" >&2; return 1; }
    IFS=, read -r -a deps <<<"${report#shlibs:Depends=}"
    for spec in "${deps[@]}"; do
        spec=${spec#"${spec%%[![:space:]]*}"}
        name=${spec%% *}
        floor=${floors[$name]:-}
        if [[ -n $floor ]]; then
            found=${spec#"$name (>= "}
            if [[ $found == "$spec" ]] || ! dpkg --compare-versions "${found%)}" ge "$floor"; then
                spec="$name (>= $floor)"
            fi
            unset 'floors[$name]'
        fi
        result+=("$spec")
    done
    for name in "${!floors[@]}"; do result+=("$name (>= ${floors[$name]})"); done
    local joined
    joined=$(printf '%s, ' "${result[@]}")
    printf '%s\n' "${joined%, }"
}

cargo build --release --locked --no-default-features --features desktop
install -Dm755 "$binary" "$pkg/usr/bin/writercopilot"
strip --strip-unneeded "$pkg/usr/bin/writercopilot"
"$pkg/usr/bin/writercopilot" --version

bash packaging/linux/install-desktop-assets.sh "$pkg/usr"
desktop-file-validate "$pkg/usr/share/applications/$app_id.desktop"
appstreamcli validate --no-net --strict "$pkg/usr/share/metainfo/$app_id.metainfo.xml"
grep -q '<project_license>MIT OR Apache-2.0</project_license>' "$pkg/usr/share/metainfo/$app_id.metainfo.xml"
stage_docs "$pkg/usr/share/doc/writercopilot" --no-default-features --features desktop
mkdir -p "$pkg/usr/share/doc/writercopilot"
{
    printf 'writercopilot (%s) unstable; urgency=medium\n\n' "$version"
    printf '  * See RELEASE_NOTES.md for the changes in this build.\n\n'
    printf ' -- %s  %s\n' "$maintainer" "$(date -u -d "@$SOURCE_DATE_EPOCH" -R)"
} | gzip -9n >"$pkg/usr/share/doc/writercopilot/changelog.Debian.gz"
mkdir -p "$pkg/DEBIAN"
depends=$(desktop_depends)
size=$(du -sk -- "$pkg/usr" | awk '{ print $1 }')
{
    printf 'Package: writercopilot\nVersion: %s\nArchitecture: amd64\n' "$version"
    printf 'Maintainer: %s\nSection: editors\nPriority: optional\nInstalled-Size: %s\n' "$maintainer" "$size"
    printf 'Depends: %s\n' "$depends"
    printf 'Recommends: adwaita-icon-theme, poppler-utils, xdg-utils\n'
    printf 'Suggests: fonts-noto-cjk, texlive-latex-base, texlive-xetex, texlive-luatex\n'
    printf 'Homepage: https://github.com/k0zino/WriterCopilot\n'
    printf 'Description: manuscript revision workbench\n GTK and terminal interfaces for reviewing and revising Markdown,\n LaTeX, and DOCX manuscripts.\n'
} >"$pkg/DEBIAN/control"
dpkg-deb --root-owner-group -Zxz --build "$pkg" "$work/$deb"

cargo build --release --locked --no-default-features
install -Dm755 "$binary" "$work/$bundle/writercopilot"
strip --strip-unneeded "$work/$bundle/writercopilot"
"$work/$bundle/writercopilot" --version
shared=$(readelf -d "$work/$bundle/writercopilot")
if [[ $shared == *libgtk-4.so* || $shared == *libadwaita-1.so* ]]; then
    printf '%s\n' 'The TUI build must not link the desktop toolkit.' >&2
    exit 1
fi
stage_docs "$work/$bundle" --no-default-features
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" --clamp-mtime \
    -czf "$work/$bundle.tar.gz" -C "$work" "$bundle"

mkdir -p "$out"
install -m644 "$work/$deb" "$work/$bundle.tar.gz" "$out/"
install -m644 "$notes" "$out/RELEASE_NOTES.md"
(cd "$out" && sha256sum "$deb" "$bundle.tar.gz" > SHA256SUMS && sha256sum -c SHA256SUMS)
printf 'Artifacts ready in %s/%s/\n' "$PWD" "$out"

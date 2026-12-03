#!/usr/bin/env bash
# Run on the native GitHub-hosted runner after installing its toolchain.
set -euo pipefail

rustc -vV
cargo --version
host=$(rustc -vV | awk '$1 == "host:" {print $2}')
if [[ "$host" != "$RUST_TARGET" ]]; then
    printf 'Expected native Rust host %s, found %s\n' "$RUST_TARGET" "$host" >&2
    exit 1
fi
args=(--locked --release --no-default-features --target "$RUST_TARGET")
if [[ "$FRONTEND" == gtk-dev ]]; then
    pkg-config --atleast-version=4.16 gtk4
    pkg-config --atleast-version=1.6 libadwaita-1
    pkg-config --modversion gtk4 libadwaita-1
    args+=(--features desktop)
else
    cargo test "${args[@]}"
fi
cargo build "${args[@]}"
binary="$CARGO_TARGET_DIR/$RUST_TARGET/release/$EXECUTABLE"
"$binary" --version

stage="dist/ci/$BUNDLE"
mkdir -p "$stage/examples"
cp "$binary" "$stage/$EXECUTABLE"
cp LICENSE-MIT LICENSE-APACHE "$stage/"
cp 'examples/改稿示例.md' examples/{ink.palette,paper.tex,revision-sample.docx} "$stage/examples/"
{
    "$binary" --version
    printf 'Target: %s\nCommit: %s\n\n' "$RUST_TARGET" "$GITHUB_SHA"
    if [[ "$FRONTEND" == tui ]]; then
        printf '%s\n' 'TUI: run the executable with --tui from an interactive terminal.' \
            'You can pass a manuscript path after --tui. The examples folder has sample manuscripts.' \
            'This build does not link GTK.'
    else
        printf '%s\n' 'GTK development build: not a standalone app or installer.' \
            'Use matching GTK and libadwaita runtimes (Homebrew on macOS, MSYS2 UCRT64 on Windows).' \
            'CI checked compilation and --version, not the graphical editing workflow.'
        printf 'GTK: %s\nlibadwaita: %s\n' "$(pkg-config --modversion gtk4)" "$(pkg-config --modversion libadwaita-1)"
    fi
} > "$stage/BUILD.txt"

# Include attribution for bundled Rust code. These CI runners only unpack
# registry crates for the builds; system GTK and TeX tools are not bundled.
cargo_home=${CARGO_HOME:-$HOME/.cargo}
sysroot=$(rustc --print sysroot)
if [[ "$RUNNER_OS" == Windows ]]; then
    cargo_home=$(cygpath -u "$cargo_home")
    sysroot=$(cygpath -u "$sysroot")
fi
for crate in "$cargo_home"/registry/src/*/*; do
    [[ -f "$crate/Cargo.toml" ]] || continue
    name=${crate##*/}
    while IFS= read -r -d '' file; do
        dest="$stage/THIRD-PARTY/$name/${file#"$crate"/}"
        mkdir -p "${dest%/*}"
        cp "$file" "$dest"
    done < <(find "$crate" -type f \( -iname 'licen[sc]e*' -o -iname 'copying*' \
        -o -iname 'copyright*' -o -iname 'notice*' -o -iname 'unlicense*' -o -ipath '*/licenses/*' \) -print0)
    if [[ "$name" == option-ext-* ]]; then
        # Preserve corresponding source for the MPL-2.0 dependency.
        mkdir -p "$stage/THIRD-PARTY-SOURCE"
        tar -czf "$stage/THIRD-PARTY-SOURCE/$name.tar.gz" --exclude=.cargo-ok -C "$crate" .
    fi
done
for file in "$sysroot"/share/doc/rust/{COPYRIGHT,LICENSE*}; do
    [[ -f "$file" ]] || continue
    mkdir -p "$stage/THIRD-PARTY/rust-toolchain"
    cp "$file" "$stage/THIRD-PARTY/rust-toolchain/"
done

if [[ "$RUNNER_OS" == macOS ]]; then
    # Keep executable permissions when downloading the artifact.
    tar -czf "dist/ci/$BUNDLE.tar.gz" -C dist/ci "$BUNDLE"
fi

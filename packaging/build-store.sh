#!/usr/bin/env bash
# Build local preview bundles without publishing or copying the full checkout.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$root"
format=${1:-}
case "$format" in
    flatpak)
        [[ $# == 1 ]] || { printf 'Flatpak takes no extra arguments.\n' >&2; exit 2; }
        for tool in flatpak flatpak-builder cargo; do
            command -v "$tool" >/dev/null || {
                printf 'Missing Flatpak build tool: %s\n' "$tool" >&2
                exit 1
            }
        done ;;
    snap)
        for tool in lxd lxc snapcraft; do
            command -v "$tool" >/dev/null || {
                printf 'Missing Snap build tool: %s. See docs/linux-stores.md.\n' "$tool" >&2
                exit 1
            }
        done ;;
    *) printf 'Usage: %s flatpak | snap [snapcraft pack options]\n' "$0" >&2; exit 2 ;;
esac
shift

cache="$root/target/store-build"
out="$root/dist/stores"
mkdir -p -- "$cache" "$out"
work=$(mktemp -d "$cache/$format.XXXXXX")
trap 'if [[ $? == 0 ]]; then rm -rf -- "$work"; else printf "Build files kept in %s\n" "$work" >&2; fi' EXIT
source_dir="$work/source"
mkdir -p -- "$source_dir"

# Include working-tree edits to source/assets, but never target/, dist/, the Harmony
# packaging output, or anything from a live manuscript project.
while IFS= read -r -d '' file; do
    [[ -f $file && ! -L $file ]] || continue
    cp --parents --preserve=mode,timestamps -- "$file" "$source_dir/"
done < <(git ls-files -z --cached --others --exclude-standard -- \
    Cargo.toml Cargo.lock src harmony/native packaging/linux 'LICENSE*' 'COPYING*' \
    'examples/改稿示例.md' examples/revision-sample.docx)

if [[ $format == flatpak ]]; then
    app_id=io.github.k0zino.WriterCopilot
    cp -- "packaging/flatpak/$app_id.yaml" "$work/"
    mkdir -p -- "$source_dir/.cargo"
    (cd -- "$source_dir" && cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml)
    flatpak-builder --jobs=4 --default-branch=preview --state-dir="$cache/flatpak-state" \
        --repo="$cache/flatpak-repo" "$work/build" "$work/$app_id.yaml"
    bundle="$out/writercopilot-$(flatpak --default-arch).flatpak"
    flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
        "$cache/flatpak-repo" "$bundle" "$app_id" preview
    printf 'Flatpak preview: %s\n' "$bundle"
else
    install -Dm644 snap/snapcraft.yaml "$source_dir/snap/snapcraft.yaml"
    (cd -- "$source_dir" && snapcraft pack --use-lxd --output "$out" "$@")
fi

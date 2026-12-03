#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

if [[ $# != 2 ]]; then
    echo "usage: bash $0 OHOS_NATIVE_SDK WORK_DIRECTORY" >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
sdk=$(cd -- "$1" && pwd -P)
mkdir -p -- "$2"
work=$(cd -- "$2" && pwd -P)
if [[ $sdk == *[[:space:]]* || $work == *[[:space:]:\;]* ]]; then
    echo 'Build paths must not contain whitespace; TeX paths must not contain colons or semicolons.' >&2
    exit 2
fi
python3 - "$sdk/oh-uni-package.json" <<'PY'
import json, sys
with open(sys.argv[1]) as f:
    sdk = json.load(f)
if (sdk['platformVersion'], sdk['apiVersion'], sdk['releaseType']) != ('26.0.0', '26', 'Release'):
    sys.exit('This recipe requires the stable OHOS Native SDK 26.0.0 (API 26).')
print('Native SDK:', sdk['version'])
PY
for tool in tangle ctangle tie; do command -v "$tool" >/dev/null; done
if [[ -e $work/bundle ]]; then
    echo "Remove or move $work/bundle before rebuilding." >&2
    exit 2
fi

fetch() {
    local path=$1 digest=$2 url=$3
    if [[ ! -f $path ]]; then
        curl --fail --location --retry 2 --max-time 150 --output "$path.part" "$url"
        printf '%s  %s\n' "$digest" "$path.part" | sha256sum --check --status
        mv -- "$path.part" "$path"
    fi
    printf '%s  %s\n' "$digest" "$path" | sha256sum --check
}
source_name=texlive-20260301-source.tar.xz
fetch "$work/$source_name" 32ea827edd3fb80a682ffbdf95d7ba6139ff074516e660c8923260fc82f5e0f0 \
    "https://mirrors.ibiblio.org/CTAN/systems/texlive/Source/$source_name"
src=$work/upstream
if [[ ! -d $src ]]; then
    unpack=$(mktemp -d "$work/.upstream.XXXXXX")
    tar -xf "$work/$source_name" -C "$unpack" --strip-components=1
    mv -T -- "$unpack" "$src"
fi

mkdir -p "$work/debs"
ubuntu=https://archive.ubuntu.com/ubuntu/pool/universe/t/texlive-base
base=texlive-base_2025.20260124-1_all.deb
latex=texlive-latex-base_2025.20260124-1_all.deb
fetch "$work/debs/$base" 5971a8d995cb34d708355a62a40fb0bc8af45edff49680590cc803f4af7eb8a5 "$ubuntu/$base"
fetch "$work/debs/$latex" f18bdba64de8dd509c27561a46da2b3cf83b391f82ba12f47165d84cf15a2584 "$ubuntu/$latex"

# Top-level --disable-all-pkgs does not disable individual Web2c engines.
common=(--without-x --disable-shared --disable-all-pkgs --enable-web2c --enable-pdftex
    --disable-synctex --disable-xetex --disable-luatex --disable-luajittex
    --enable-missing --disable-web-progs --disable-ipc --disable-mktexfmt
    --disable-mktextfm --disable-mktexpk --disable-mktextex --with-editor=
    --disable-tex --disable-euptex --disable-aleph --disable-hitex --disable-luahbtex
    --disable-luajithbtex --disable-mp --disable-pmp --disable-texprof --disable-upmp
    --disable-mf --disable-mflua --disable-mfluajit --disable-native-texlive-build
    --disable-cxx-runtime-hack --without-system-zlib --without-system-libpng
    --without-system-kpathsea)
compiler=$sdk/llvm/bin
build_triplet=$("$src/build-aux/config.guess")
build_engine() (
    local arch=$1 dir=$work/only-$1 target=$1-unknown-linux-ohos
    local options=()
    if [[ $arch != host ]]; then
        options=(--host="$target" --build="$build_triplet"
            CC="$compiler/$target-clang" CXX="$compiler/$target-clang++"
            AR="$compiler/llvm-ar" RANLIB="$compiler/llvm-ranlib" STRIP="$compiler/llvm-strip"
            PKG_CONFIG=false LDFLAGS=-static-libstdc++)
    fi
    mkdir -p "$dir"
    cd "$dir"
    echo "Building $arch (logs: $dir)"
    if [[ ! -f config.status ]]; then
        "$src/configure" "${common[@]}" "${options[@]}" CFLAGS=-O2 CXXFLAGS=-O2 > configure.log 2>&1
    fi
    # Configure only the dependency modules used by this engine.
    {
        make -j"${JOBS:-4}" recurse CONF_SUBDIRS=texk/kpathsea
        make -j"${JOBS:-4}" -C libs recurse CONF_SUBDIRS='zlib libpng xpdf'
        make -j"${JOBS:-4}" -C texk recurse CONF_SUBDIRS=web2c
        make -j"${JOBS:-4}" -C texk/web2c pdftex
    } > pdftex.log 2>&1
)

build_engine host
for arch in aarch64 x86_64; do build_engine "$arch"; done

stage=$(mktemp -d "$work/.bundle.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
for arch in aarch64 x86_64; do
    abi=$arch
    machine='Advanced Micro Devices X86-64'
    if [[ $arch == aarch64 ]]; then
        abi=arm64-v8a
        machine=AArch64
    fi
    mkdir -p "$stage/libs/$abi"
    binary=$stage/libs/$abi/writer-pdftex.bin
    "$compiler/llvm-strip" --strip-debug -o "$binary" "$work/only-$arch/texk/web2c/pdftex"
    readelf -h "$binary" | grep -E "Machine: +$machine\$"
    readelf -h "$binary" | grep -E 'Type: +DYN .*Position-Independent Executable'
    readelf -l "$binary" | grep -F "[Requesting program interpreter: /lib/ld-musl-$arch.so.1]"
    dynamic=$(readelf -d "$binary")
    needed=$(sed -nE 's/.*\(NEEDED\).*\[([^]]+)\].*/\1/p' <<< "$dynamic")
    if [[ $needed != libc.so || $dynamic =~ \((RPATH|RUNPATH)\) ]]; then
        echo "Unexpected native dependencies for $abi: $needed" >&2
        exit 1
    fi
    printf '%s needs only %s\n' "$abi" "$needed"
done

mkdir "$stage/texmf" "$stage/notices" "$stage/init" "$stage/deb-data"
dpkg-deb -x "$work/debs/$base" "$stage/deb-data"
dpkg-deb -x "$work/debs/$latex" "$stage/deb-data"
tree=$stage/texmf
(
    cd "$stage/deb-data/usr/share/texlive/texmf-dist"
    cp -pR --parents tex/latex/{base,firstaid,l3backend,l3kernel,amsmath,tex-ini-files/pdflatex.ini} \
        tex/generic/{babel/hyphen.cfg,hyphen/hyphen.tex,pdftex/glyphtounicode.tex,tex-ini-files/pdftexconfig.tex,unicode-data} \
        fonts/tfm/public/{cm,amsfonts,latex-fonts} fonts/type1/public/amsfonts/{cm,cmextra,latxfont} "$tree/"
    mkdir -p "$tree/fonts/map/pdftex"
    cat fonts/map/dvips/amsfonts/{cm,cmextra,latxfont}.map > "$tree/fonts/map/pdftex/pdftex.map"
)
mkdir -p "$tree/web2c" "$tree/tex/generic/config"
cp "$here/writer-texmf.cnf" "$tree/web2c/texmf.cnf"
printf 'english hyphen.tex\n' > "$tree/tex/generic/config/language.dat"
(
    cd "$stage/init"
    # LaTeX records resolved names in the dump; use stable relative inputs.
    env -i PATH=/nonexistent LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=1772323200 FORCE_SOURCE_DATE=1 \
        WRITER_TEXMF=../texmf TEXMFCNF=../texmf/web2c "$work/only-host/texk/web2c/pdftex" \
        -ini -etex -progname=pdflatex -jobname=pdflatex -no-shell-escape \
        -interaction=nonstopmode -halt-on-error pdflatex.ini > "$work/format.log" 2>&1
    cp pdflatex.fmt "$tree/web2c/"
)
notices=$stage/notices
cp "$src/texk/web2c/pdftexdir/README" "$notices/pdftex-README"
cp "$src/texk/web2c/pdftexdir/COPYINGv2" "$notices/pdftex-GPL-2.0"
cp "$src/texk/web2c/pdftexdir/regex/COPYING.LIB" "$notices/pdftex-regex-COPYING.LIB"
cp "$src/texk/kpathsea/COPYING.LESSERv2" "$notices/kpathsea-LGPL"
cp "$src/libs/zlib/zlib-src/LICENSE" "$notices/zlib-LICENSE"
cp "$src/libs/libpng/libpng-src/LICENSE" "$notices/libpng-LICENSE"
cp "$src/libs/xpdf/xpdf-src/COPYING" "$notices/xpdf-COPYING"
cp "$src/libs/xpdf/xpdf-src/COPYING3" "$notices/xpdf-COPYING3"
cp "$sdk/NOTICE.txt" "$notices/OHOS-Native-SDK-NOTICE.txt"
for package in texlive-base texlive-latex-base; do
    data=$stage/deb-data/usr/share/doc/$package
    cp "$data/copyright" "$notices/$package-copyright"
    gzip -dc "$data/Licenses.gz" > "$notices/$package-Licenses"
done
gzip -dc "$stage/deb-data/usr/share/doc/texlive-doc/fonts/amsfonts/OFL.txt.gz" > "$notices/amsfonts-OFL.txt"
cp "$here/writer-runtime.md" "$notices/writer-runtime.md"
rm -rf -- "$stage/init" "$stage/deb-data"
mv -T -- "$stage" "$work/bundle"
echo "Candidate bundle: $work/bundle"

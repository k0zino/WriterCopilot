# Writer's minimal native pdfLaTeX candidate

This is the build-time recipe for the optional local HAP experiment, not a production runtime or distribution clearance. It cross-compiles the official TeX Live **2026-03-01** source with the stable HarmonyOS Native SDK **26.0.0** (API 26; tested toolchain version `26.0.0.105`). It does not claim compatibility with every API 24+ device. No Android/host runtime binaries, TeX package installer, package download, or formats from an installed TeX distribution are shipped.

## Build and verify on Linux

Prerequisites: the stable Huawei Native SDK; Bash, GNU make/binutils/coreutils, a host C/C++ compiler, Python 3, curl, tar/xz, dpkg-deb, and host TeX Live WEB generators (`tangle`, `ctangle`, `tie`). The host generators translate source during cross-build and are not shipped. For smoke tests, provide `pdfinfo` and `pdftotext`. The recipe pins hashes for the official TeX Live source tarball and the architecture-independent Ubuntu `texlive-base` and `texlive-latex-base` data archives. Existing downloads in the work directory are hash-checked too. Use a trusted, dedicated work directory; existing extracted sources and build objects are reused. Use a fresh directory to verify a clean rebuild or change SDK, source, or compiler. The initial build can take several minutes; `JOBS` controls make's parallelism.

```sh
sdk="$HOME/.cache/harmony-tools/command-line-tools/sdk/default/openharmony/native"
work="$HOME/.cache/writer-pdftex-26"
bash harmony/tex/writer-build-pdftex.sh "$sdk" "$work"
bash harmony/tex/writer-smoke-pdftex.sh "$work"
```

Outputs (not tracked):

- `bundle/libs/arm64-v8a/writer-pdftex.bin` and `bundle/libs/x86_64/writer-pdftex.bin`: OHOS PIE executables. The linker uses the target SDK's musl, static libc++/libc++abi, and static Kpathsea, zlib, libpng and xpdf. The script rejects unexpected dependencies/RPATH and checks the architecture and musl interpreter; expected `DT_NEEDED` is only system `libc.so`. Do not ship the SDK `libc.so` or its loader. No `libc++_shared.so` is needed by this executable; the enclosing app may independently require it.
- `bundle/texmf/`: one shared, relocatable data tree. The host **built from the same pdfTeX source** generates `web2c/pdflatex.fmt` with Web2c's default portable-dump support. Both target triples are little-endian 64-bit; actual target loading must still be verified per ABI. Never use an arbitrary host distribution's prebuilt `.fmt` as a substitute.
- `bundle/notices/`: notices and redistribution inventory, not the full corresponding source.

## Process and HAP integration

The repository takes this path when `WRITER_TEX_BUNDLE="$work/bundle" bash harmony/build.sh` is set. It creates a separate SDK 26.0.0 development project and archive-verifies its unsigned HAP, leaving the regular HAP unchanged. No installed runtime has been tested. See [Harmony PC build and validation](../README.md).

The packaging follows Huawei's [HAP executable binary instructions](https://developer.huawei.com/consumer/en/doc/harmonyos-guides/hap-bin): add `writer-pdftex.bin` to `libs/<abi>/`, reference the ABI-relative binary entries with the HAP `executableBinaryPaths` packaging configuration, and ensure `extractNativeLibs` and native collection (`collectAllLibs`) are configured as the SDK requires. Keep any app-specific own libraries intact. Inspect the resulting **signed** HAP for both packaged `.bin` entries and the executable-path configuration. The path passed to the launcher must be the installed native executable exposed by the official mechanism, not a resource copied and chmod'd in writable application data. Place `texmf/` in package data and materialize it under a known absolute, app-private path (retain relative paths, no path list delimiters like `:` or `;`). Do not extract data over a writable job directory. Include the notices with the distribution.

Launch the executable directly, without a shell, in a fresh, separate writable job directory. Supply the absolute tree path in `WRITER_TEXMF` and `<tree>/web2c` in `TEXMFCNF`. Use a clean child environment rather than inheriting arbitrary `TEX*`, `KPATHSEA*`, `MKTEX*` or loader variables. Suggested argv, one token per space below, with the staged input fixed to `main.tex`:

```text
-progname=pdflatex -fmt=pdflatex -no-shell-escape -interaction=nonstopmode -halt-on-error -file-line-error main.tex
```

Collect stdout/stderr and `main.log`. On successful exit, publish `main.pdf` only after validating it; do not reuse stale job output. Run a second pass in the same job directory for references/inline bibliography. Use time, output, and process limits. The tree supports the exercised article/Computer Modern/English document subset, including the `amsmath` fixture, not general TeX Live: no package installer, external bibliography/index tools, XeLaTeX, LuaLaTeX, system font discovery, TeX font generation, or arbitrary language/font/package coverage. Missing input dependencies diagnose as ordinary LaTeX errors rather than triggering downloads.

**Trust boundary:** stock TeX Live 2026 removed `openin_any` enforcement. `-no-shell-escape`, private job staging, and `openout_any=p` do not make TeX a sandbox. A document can still read files accessible to the process and consume resources. Restrict to trusted input, or gate untrusted compilation on a separately verified OS isolation boundary that cannot see app secrets or other jobs. App-private storage alone is not that boundary. Do not expose raw argv or allow document-provided invocation options.

The Linux smoke test deliberately clears the environment, relocates the tree, uses a nonexistent `PATH`, checks emitted PDF page counts and extracted text for `examples/paper.tex` and `writer-multipage.tex`, checks recorder paths and second-pass references, and verifies that a shell-escape sentinel was not created. It exercises native Linux pdfTeX from the same source, **not** an OHOS executable. ELF checks do not verify Huawei packaging, launch policy, sandbox behavior, loader symbol availability, process reaping, or format portability on an actual PC. Before enabling the feature, repeat clean/offline first and second passes for both fixtures on signed HAP installs on each supported ABI and verify artifact capture, timeout and failure reporting. Do not advertise local PDF support until device results exist.

## Redistribution checklist

- pdfTeX is GPL-2.0-or-later. The resulting executable also includes Kpathsea (LGPL with terms in `COPYING.LESSERv2`), pdfTeX's bundled regex implementation (see `COPYING.LIB`), xpdf (see its `COPYING`/`COPYING3`), zlib, libpng, and native SDK C++/compiler runtime components. Resolve all applicable licenses (including SDK terms) for the specific build. Preserve attribution/license texts. Distribute/offer the exact Complete Corresponding Source as required by the applicable licenses, including scripts, any downstream changes and required relink materials where applicable. The pinned official source archive and this build recipe are inputs to, not substitutes for, release compliance. The app talks to a distinct executable via argv/files, not by linking it into app code; this is not a license determination for the app.
- Data files have their own terms: LaTeX/kernel/backend/amsmath (LPPL), AMS Type 1 fonts and maps (OFL), Computer Modern metrics and original hyphenation (see TeX Live inventory), and Unicode data (preserve applicable data notices). The build copies unmodified data and produces a format and composite map. Retain the data notices, LPPL source/redistribution rights and any required work components, plus AMS copyright and OFL. The exact Ubuntu source package is `texlive-base_2025.20260124-1` in the same archive directory as the data `.deb`s; its `.dsc` identifies `texlive-base_2025.20260124.orig.tar.xz` and `texlive-base_2025.20260124-1.debian.tar.xz`. Archive these inputs and review the extracted/derived files before distribution; neither binary data `.deb`s nor the notice directory alone meet source obligations.
- Release review should also check the pinned engine/xpdf versions for security updates and repeat the checks when updating any source, data, or SDK input.

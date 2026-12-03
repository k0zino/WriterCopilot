#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
if [[ $# != 1 ]]; then
    echo "usage: bash $0 WORK_DIRECTORY" >&2
    exit 2
fi
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
work=$(cd -- "$1" && pwd -P)
engine=$work/only-host/texk/web2c/pdftex
testroot=$(mktemp -d "$work/host-smoke.XXXXXX")
# Verify the packaged tree can move after the host emits the format.
cp -R "$work/bundle/texmf" "$testroot/relocated-texmf"
tree=$testroot/relocated-texmf
mkdir "$testroot/job"
cd "$testroot/job"
cp "$here/../../examples/paper.tex" "$here/writer-multipage.tex" .
run_tex() {
    env -i PATH=/nonexistent LC_ALL=C WRITER_TEXMF="$tree" TEXMFCNF="$tree/web2c" \
        "$engine" -progname=pdflatex -fmt=pdflatex -no-shell-escape \
        -interaction=nonstopmode -halt-on-error -file-line-error -recorder "$1"
}
check_document() {
    local name=$1 pages=$2 expected=$3
    for pass in 1 2; do
        run_tex "$name.tex" > "$name-pass-$pass.stdout"
    done
    pdfinfo "$name.pdf" | grep -E "^Pages: +$pages\$"
    pdftotext "$name.pdf" "$name.txt"
    grep -F "$expected" "$name.txt"
    if grep -E 'undefined references|undefined citations|LaTeX Warning: (Citation|Reference).*undefined' "$name.log"; then
        return 1
    fi
    # All absolute recorder inputs must be from the relocated tree or the
    # expl3 platform probe. Relative paths may only refer to this job.
    while IFS= read -r line; do
        case $line in
            'INPUT /dev/null'|"INPUT $tree/"*) ;;
            'INPUT /'*|'INPUT ../'*|'INPUT '*'/../'*)
                echo "Unexpected recorder input: $line" >&2
                return 1 ;;
        esac
    done < "$name.fls"
}
check_document paper 1 'The estimates were stable'
check_document writer-multipage 2 'Section 1 and test citation [1]'
cat > shell-disabled.tex <<'TEX'
\documentclass{article}
\begin{document}
\immediate\write18{echo enabled > shell-marker}
Shell escape is disabled.
\end{document}
TEX
run_tex shell-disabled.tex > shell-disabled.stdout
test ! -e shell-marker
printf 'Host smoke passed (logs: %s). No OHOS binary was executed.\n' "$testroot/job"

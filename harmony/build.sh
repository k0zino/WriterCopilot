#!/usr/bin/env bash
# Build the native plug-in and an unsigned PC or tablet test HAP.
set -euo pipefail

usage() { printf 'Usage: bash harmony/build.sh [--tablet]\n'; }
variant=pc
if (( $# == 1 )) && [[ "$1" == --help ]]; then
  usage
  exit 0
elif (( $# == 1 )) && [[ "$1" == --tablet ]]; then
  variant=tablet
elif (( $# != 0 )); then
  usage >&2
  exit 2
fi
if [[ -n "${WRITER_TEX_BUNDLE:-}" ]]; then
  if [[ "$variant" == tablet ]]; then
    echo '平板调试包不包含 PC 专用的 LaTeX 可执行文件；请取消设置 WRITER_TEX_BUNDLE。' >&2
    exit 2
  fi
  variant=tex
fi

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
command -v python3 >/dev/null || { echo '请安装 Python 3（stage_hap.py 需要）。' >&2; exit 1; }
CLI="${HARMONY_CLI_HOME:-$HOME/.cache/harmony-tools/command-line-tools}"
if [[ ! -x "$CLI/bin/hvigorw" ]]; then
  echo '请设置 HARMONY_CLI_HOME 为 HarmonyOS 26.0.0 command-line-tools 根目录。' >&2
  exit 1
fi
CLI="$(cd -- "$CLI" && pwd)"
export DEVECO_SDK_HOME="${DEVECO_SDK_HOME:-$CLI/sdk}"
export OHOS_NDK_HOME="$DEVECO_SDK_HOME/default/openharmony"
export PATH="$CLI/bin:$CLI/tool/node/bin:$PATH"
if [[ -n "${JAVA_HOME:-}" ]]; then
  export PATH="$JAVA_HOME/bin:$PATH"
fi

# Use a fixed target directory so Cargo and HAP staging agree on the path.
export CARGO_TARGET_DIR="$(dirname -- "$ROOT")/target/harmony"
project="$ROOT"
if [[ "$variant" != pc ]]; then
  mkdir -p -- "$CARGO_TARGET_DIR"
  if [[ "$variant" == tablet ]]; then
    project=$(mktemp -d "$CARGO_TARGET_DIR/tablet-test.XXXXXX")
    python3 "$ROOT/stage_hap.py" stage-tablet "$ROOT" "$project"
  else
    project=$(mktemp -d "$CARGO_TARGET_DIR/experimental-tex.XXXXXX")
    python3 "$ROOT/stage_hap.py" stage-tex "$ROOT" "$project" "$WRITER_TEX_BUNDLE" "$OHOS_NDK_HOME/native/llvm/bin"
  fi
fi
for abi in arm64-v8a x86_64; do
  case "$abi" in
    arm64-v8a) arch=aarch64 ;;
    x86_64) arch=x86_64 ;;
  esac
  target="$arch-unknown-linux-ohos"
  linker="$OHOS_NDK_HOME/native/llvm/bin/$target-clang"
  if [[ ! -x "$linker" ]]; then
    echo "找不到鸿蒙 Native SDK 的编译器：$linker" >&2
    exit 1
  fi
  linker_var="CARGO_TARGET_$(printf '%s' "$target" | tr '[:lower:]-' '[:upper:]_')_LINKER"
  cc_target=${target//-/_}
  env "$linker_var=$linker" "CC_$cc_target=$linker" "AR_$cc_target=$OHOS_NDK_HOME/native/llvm/bin/llvm-ar" \
    cargo build --manifest-path "$ROOT/native/Cargo.toml" \
    --locked --release --target "$target"
  mkdir -p -- "$project/entry/libs/$abi"
  install -m 644 "$CARGO_TARGET_DIR/$target/release/libwriter_pc.so" "$project/entry/libs/$abi/libwriter_pc.so"
done

cd -- "$project"
ohpm install --all
hvigorw --mode module -p product=default -p buildMode=debug assembleHap --no-daemon
hap="$project/entry/build/default/outputs/default/entry-default-unsigned.hap"
if [[ "$variant" != pc ]]; then
  python3 "$ROOT/stage_hap.py" verify "$variant" "$hap"
  printf '\nLocal %s test project: %s\n' "$variant" "$project"
fi
printf '\nHAP: %s\n' "$hap"

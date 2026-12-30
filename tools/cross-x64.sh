#!/usr/bin/env bash
# 从 macOS / Linux 构建 x86-64 可执行文件。依赖 rustup 目标库和 Zig 0.14.1。
set -euo pipefail
cd "$(dirname "$0")/.."

case "${1:-}" in
    linux)   target=x86_64-unknown-linux-gnu; zig_target=x86_64-linux-gnu.2.28 ;;
    windows) target=x86_64-pc-windows-gnu;    zig_target=x86_64-windows-gnu ;;
    *) echo "Usage: $0 linux|windows [--tests]" >&2; exit 2 ;;
esac
case "${2:-}" in
    "")      action=(build --bin tomato) ;;
    --tests) action=(test --no-run) ;;
    *) echo "Usage: $0 linux|windows [--tests]" >&2; exit 2 ;;
esac

command -v zig >/dev/null || { echo "Put Zig 0.14.1 on PATH" >&2; exit 1; }
if ! rustup target list --installed | grep -Fxq "$target"; then
    echo "Missing target. Run rustup target add $target" >&2
    exit 1
fi

# Cargo、cc-rs 和 rustc 分别查找 linker、C 编译器、归档工具和 dlltool。
# 只在本次构建进程中设置路径，不改 .cargo/config 或用户的工具链。
tools="$PWD/target/cross/$target"
mkdir -p "$tools"
export PATH="$tools:$PATH"
export TOMATO_ZIG_TARGET="$zig_target"
cat >"$tools/cc-zig" <<'WRAPPER'
#!/usr/bin/env bash
set -eu
args=()
for arg in "$@"; do
    case "$arg" in
        --target=*|-Wl,-Bstatic|-Wl,-Bdynamic|-Wl,--as-needed) continue ;;
        # Zig 的 MinGW 驱动自行选择 CRT 和线程库。
        -Wl,--disable-auto-image-base|-lmsvcrt|-l:libpthread.a)
            if [[ "$TOMATO_ZIG_TARGET" == x86_64-windows-gnu ]]; then continue; fi ;;
    esac
    args+=("$arg")
done
exec zig cc -target "$TOMATO_ZIG_TARGET" "${args[@]}"
WRAPPER
printf '%s\n' '#!/usr/bin/env bash' 'exec zig ar "$@"' >"$tools/ar-zig"
printf '%s\n' '#!/usr/bin/env bash' 'exec zig dlltool "$@"' >"$tools/x86_64-w64-mingw32-dlltool"
chmod +x "$tools/cc-zig" "$tools/ar-zig" "$tools/x86_64-w64-mingw32-dlltool"
key=${target//-/_}
export "CC_$key=$tools/cc-zig" "AR_$key=$tools/ar-zig"
export "CARGO_TARGET_$(echo "$key" | tr a-z A-Z)_LINKER=$tools/cc-zig"
cargo "${action[@]}" --locked --release --target "$target"

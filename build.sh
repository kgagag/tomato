#!/bin/bash
# 使用 macOS 自带的 Bash 3.2，构建 Tomato 和 Java 8 运行库。
set -euo pipefail
cd "$(dirname "$0")"

fail() {
    printf '构建失败，%s\n' "$*" >&2
    exit 1
}

if [[ $# -gt 1 || ( $# -eq 1 && $1 != --pgo && $1 != --java-only ) ]]; then
    fail '用法为 ./build.sh [--pgo|--java-only]'
fi

for tool in cargo mvn java javac; do
    command -v "$tool" >/dev/null || fail "找不到 ${tool}，请检查安装和 PATH。"
done
for file in Cargo.toml jre/pom.xml jre/lib/rt.jar; do
    [[ -s "$file" && -r "$file" ]] || fail "缺少或无法读取 ${file}。"
done

target_dir="${CARGO_TARGET_DIR:-target}"

build_pgo() (
    local host profdata work exe
    command -v jar >/dev/null || fail 'PGO 需要 JDK 的 jar 命令。'
    host=$(rustc -vV | sed -n 's/^host: //p')
    profdata=${LLVM_PROFDATA:-"$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"}
    if [[ -z ${LLVM_PROFDATA:-} && ! -x "$profdata" ]]; then
        profdata=$(command -v llvm-profdata || xcrun --find llvm-profdata 2>/dev/null || true)
    fi
    [[ -f "$profdata" && -x "$profdata" ]] || fail '找不到 llvm-profdata，请运行 rustup component add llvm-tools 或设置 LLVM_PROFDATA。'

    # 每次构建单独收集数据，避免复用旧配置，或把插桩版当成普通 release 版。
    mkdir -p "$target_dir"
    work=$(mktemp -d "$(cd "$target_dir" && pwd)/pgo.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    mkdir "$work/raw"
    exe="$work/cargo/$host/release/tomato"
    local build=(cargo build --locked --release --bin tomato --target "$host" --target-dir "$work/cargo")
    # Cargo 用 0x1f 分隔参数，保证含空格的 profile 路径仍是一个参数。
    local flags="${RUSTFLAGS:-}"
    flags="${CARGO_ENCODED_RUSTFLAGS-${flags// /$'\x1f'}}"

    javac --release 8 -encoding UTF-8 -d "$work" jre/tools/PgoTraining.java
    jar cfe "$work/train.jar" PgoTraining -C "$work" PgoTraining.class
    java -Xint -Xmx64m -jar "$work/train.jar" > "$work/expected"

    echo 'PGO 1/3  编译插桩版'
    CARGO_ENCODED_RUSTFLAGS="${flags:+$flags$'\x1f'}-Cprofile-generate=$work/raw" "${build[@]}"
    echo 'PGO 2/3  运行训练程序，核对结果并合并数据'
    (cd "$stage" && LLVM_PROFILE_FILE="$work/raw/%p.profraw" "$exe" -Xmx64m -jar "$work/train.jar") > "$work/actual"
    cmp "$work/expected" "$work/actual" || fail '插桩版与 OpenJDK 的结果不一致。'
    "$profdata" merge -o "$work/merged.profdata" "$work/raw"

    echo 'PGO 3/3  编译优化版并复核结果'
    CARGO_ENCODED_RUSTFLAGS="${flags:+$flags$'\x1f'}-Cprofile-use=$work/merged.profdata" "${build[@]}"
    (cd "$stage" && "$exe" -Xmx64m -jar "$work/train.jar") > "$work/actual"
    cmp "$work/expected" "$work/actual" || fail '优化版与 OpenJDK 的结果不一致。'
    install -m 755 "$exe" "$stage/tomato"
)

mkdir -p bin
stage=$(mktemp -d "bin/.tomato-build.XXXXXXXX")
trap 'rm -f "$stage/tomato" "$stage/rt.jar" "$stage/tomato-tests.jar"; rmdir "$stage"' EXIT
install -m 644 jre/lib/rt.jar "$stage/"

if [[ ${1:-} == --java-only ]]; then
    echo '[1/3] 只更新 Java 测试包和运行库，保留 bin/tomato'
elif [[ ${1:-} == --pgo ]]; then
    echo '[1/3] 编译 Tomato (PGO)'
    build_pgo
else
    echo '[1/3] 编译 Tomato'
    cargo build --locked --bin tomato --target-dir "$target_dir"
    install -m 755 "$target_dir/debug/tomato" "$stage/tomato"
fi

echo '[2/3] 编译 Java 8 测试程序'
mvn -f jre/pom.xml clean package
[[ -s jre/target/tomato-tests.jar ]] || fail 'Maven 未生成 jre/target/tomato-tests.jar。'

echo '[3/3] 安装到 bin/'
javac -encoding UTF-8 -d jre/target jre/tools/RuntimeData.java
install -m 644 jre/target/tomato-tests.jar "$stage/"
java -cp jre/target RuntimeData bin/lib "$stage/tomato-tests.jar"
mv -f "$stage/rt.jar" "$stage/tomato-tests.jar" bin/
if [[ ${1:-} == --java-only ]]; then
    exit 0
fi
mv -f "$stage/tomato" bin/

printf '构建完成，产物位于 %s/bin/\n' "$PWD"
echo '在项目根目录运行 ./bin/tomato tomato/test/Test1 验证。'

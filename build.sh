#!/bin/bash
# 使用 macOS 自带的 Bash 3.2，构建 Tomato 和 Java 8 运行库。
set -euo pipefail
cd "$(dirname "$0")"

fail() {
    printf '构建失败，%s\n' "$*" >&2
    exit 1
}

for tool in cargo mvn java javac; do
    command -v "$tool" >/dev/null || fail "找不到 ${tool}，请检查安装和 PATH。"
done
for file in Cargo.toml jre/pom.xml jre/lib/rt.jar; do
    [[ -s "$file" && -r "$file" ]] || fail "缺少或无法读取 ${file}。"
done

echo '[1/3] 编译 Tomato'
target_dir="${CARGO_TARGET_DIR:-target}"
cargo build --locked --bin tomato --target-dir "$target_dir"
tomato="$target_dir/debug/tomato"
[[ -x "$tomato" ]] || fail "找不到可执行文件 ${tomato}。"

echo '[2/3] 编译 Java 8 测试程序'
mvn -f jre/pom.xml clean package
[[ -s jre/target/tomato-tests.jar ]] || fail 'Maven 未生成 jre/target/tomato-tests.jar。'

echo '[3/3] 安装到 bin/'
mkdir -p bin
javac -encoding UTF-8 -d jre/target jre/tools/RuntimeData.java
# 先完成所有复制，避免编译或复制失败时覆盖上次构建的文件。
stage=$(mktemp -d "bin/.tomato-build.XXXXXXXX")
trap 'rm -f "$stage/tomato" "$stage/rt.jar" "$stage/tomato-tests.jar"; rmdir "$stage"' EXIT
install -m 755 "$tomato" "$stage/tomato"
install -m 644 jre/lib/rt.jar jre/target/tomato-tests.jar "$stage/"
java -cp jre/target RuntimeData bin/lib "$stage/tomato-tests.jar"
mv -f "$stage/rt.jar" "$stage/tomato-tests.jar" "$stage/tomato" bin/

printf '构建完成，产物位于 %s/bin/\n' "$PWD"
echo '在项目根目录运行 ./bin/tomato tomato/test/Test1 验证。'

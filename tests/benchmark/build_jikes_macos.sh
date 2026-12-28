#!/bin/bash
# Apple Silicon + Rosetta 2，需 Xcode Command Line Tools、Homebrew gettext 和 Rust。
# 只准备两台 JVM，不对原生 ARM64 版本做改动。测试用 python3 tests/benchmark/jikes.py。
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ $(uname -sm) == "Darwin arm64" ]] && arch -x86_64 /usr/bin/true || {
    echo "需要 Apple Silicon Mac 和 Rosetta 2" >&2
    exit 1
}
if ! rustup target list --installed | grep -qx x86_64-apple-darwin; then
    rustup target add x86_64-apple-darwin
fi
cargo build --locked --release --target x86_64-apple-darwin --bin tomato

mkdir -p "${JIKES_BUILD_DIR:-target/jikes}"
cd "${JIKES_BUILD_DIR:-target/jikes}"
base="$PWD"
revision=5072f19761115d987b6ee162f49a03522d36c697
if [[ ! -d JikesRVM ]]; then
    git init -q JikesRVM
    git -C JikesRVM fetch --depth 1 https://github.com/JikesRVM/JikesRVM.git "$revision"
    git -C JikesRVM checkout -q --detach FETCH_HEAD
fi
if [[ $(git -C JikesRVM rev-parse HEAD) != "$revision" ]]; then
    echo "构建配置仅验证过 JikesRVM $revision，请检查 $base/JikesRVM" >&2
    exit 1
fi

fetch() {
    local file=$1 url=$2 hash=$3
    if [[ ! -f "$file" ]]; then
        curl -fLsS --retry 2 --connect-timeout 20 -o "$file.part" "$url"
        echo "$hash  $file.part" | shasum -a 256 -c -
        mv "$file.part" "$file"
    else
        echo "$hash  $file" | shasum -a 256 -c -
    fi
}
fetch corretto8.tar.gz https://corretto.aws/downloads/resources/8.514.01.1/amazon-corretto-8.514.01.1-macosx-aarch64.tar.gz 29e7f27d601f202410b4f421155206c1cd52adb0c94513785a70ddc942b251e1
export JAVA_HOME="$base/amazon-corretto-8.jdk/Contents/Home"
[[ -x "$JAVA_HOME/bin/javac" ]] || tar xzf corretto8.tar.gz
if [[ -x JikesRVM/dist/production_x86_64-osx/rvm && -f JikesRVM/dist/production_x86_64-osx/libjvm.dylib ]]; then
    echo "Jikes RVM 已构建"
    exit 0
fi

cd downloads
mvn=https://repo.maven.apache.org/maven2
archive=https://storage.googleapis.com/google-code-archive-downloads/v2/code.google.com
fetch ant-1.9.16.jar "$mvn/org/apache/ant/ant/1.9.16/ant-1.9.16.jar" ddce1db0711d6dbf70e012a9add4db26212bc43182a5bbdc71701c3ad7596fce
fetch ant-launcher-1.9.16.jar "$mvn/org/apache/ant/ant-launcher/1.9.16/ant-launcher-1.9.16.jar" b38fea498fbebb7174c587ab6d2ded3e0d32323ebc714b4e156a9d530049c52b
fetch ant-junit-1.9.16.jar "$mvn/org/apache/ant/ant-junit/1.9.16/ant-junit-1.9.16.jar" 8be7a6c569b8a952301b75d6287cdd710c07c1ece201ca60f2bf19ceb5d98299
fetch ant-junit4-1.9.16.jar "$mvn/org/apache/ant/ant-junit4/1.9.16/ant-junit4-1.9.16.jar" 1ccff8fbc2eb2bec9787eb5c4ef16358cadaa62edc805c317806689b6b0cf40e
fetch asm-3.0.jar "$mvn/asm/asm/3.0/asm-3.0.jar" bfcb35900ec1d5a1346fb0dc91dd9d772cf93e3165cb8701aec3ed277b5a53ba
fetch junit-4.12.jar "$mvn/junit/junit/4.12/junit-4.12.jar" 59721f0805e223d84b90677887d9ff567dc534d7c502ca903c0c2b17f05c116a
fetch hamcrest-all-1.3.0RC2.jar "$archive/hamcrest/hamcrest-all-1.3.0RC2.jar" 2f5c65019b5d7a6bfe87c1916d01a7e29efd32319dfe0b30e8964b7e01349969
fetch mockito1.9.5-rc1.jar "$archive/mockito/mockito-all-1.9.5-rc1.jar" 0b133761bbe7a50c3a8ff4b97c8d3fb05069f4d328bfd64a70d11f4326fa17f3
gnu=https://ftp.gnu.org/gnu
fetch classpath-0.99.tar.gz "$gnu/classpath/classpath-0.99.tar.gz" f929297f8ae9b613a1a167e231566861893260651d913ad9b6c11933895fecc8
fetch autoconf-2.69.tar.gz "$gnu/autoconf/autoconf-2.69.tar.gz" 954bd69b391edc12d6a4a51a2dd1476543da5c6bbf05a95b59dc0dd6fd4c2969
fetch automake-1.15.1.tar.gz "$gnu/automake/automake-1.15.1.tar.gz" 988e32527abe052307d21c8ca000aa238b914df363a617e38f4fb89f5abf6260
fetch libtool-2.4.7.tar.gz "$gnu/libtool/libtool-2.4.7.tar.gz" 04e96c2404ea70c590c546eba4202a4e12722c640016c12b9b2f1ce3d481e9a8
fetch pkg-config-0.29.2.tar.gz https://pkg-config.freedesktop.org/releases/pkg-config-0.29.2.tar.gz 6fc69c01688c9458a57eb9a1664c9aba372ccda420a02bf4429fe610e7e7d591

# GNU Classpath 0.99 需要旧版 autotools。全部装到项目的 target 里。
gettext=/opt/homebrew/opt/gettext
export LC_ALL=C M4=/usr/bin/m4 TMPDIR="$base/tmp" MACOSX_DEPLOYMENT_TARGET=11.0
export PATH="$base/tools/bin:$JAVA_HOME/bin:$gettext/bin:$PATH"
export ACLOCAL_PATH="$base/tools/share/aclocal"
SDKROOT=$(xcrun --show-sdk-path)
export SDKROOT
cd "$base/src"
for tool in autoconf-2.69 automake-1.15.1 libtool-2.4.7; do
    tar xzf "$base/downloads/$tool.tar.gz"
    (cd "$tool" && ./configure --prefix="$base/tools" --build=aarch64-apple-darwin &&
        make -j4 && make install) > "$base/$tool.log" 2>&1 || { tail -20 "$base/$tool.log"; exit 1; }
done
tar xzf "$base/downloads/pkg-config-0.29.2.tar.gz"
sed 's/@VERSION@/0.29.2/g' pkg-config-0.29.2/pkg.m4.in > "$ACLOCAL_PATH/pkg.m4"
cp "$gettext"/share/gettext/m4/*.m4 "$ACLOCAL_PATH/"

cd "$base/JikesRVM"
# 旧 macOS 模板给 64 位 MMTk 的虚拟地址范围过小，沿用同版本的 x86_64 Linux 布局。
grep '^target\..*address *=' build/targets/x86_64-linux.properties > "$base/addresses.properties"
# GNU Classpath 的 781-03 补丁末尾重复包含 781-04，BSD patch 会把它当作无文件名的补丁。
sed -i '' '/^@@ -185,7 +344,7 @@/,$d' build/components/patches/classpath-web.RVM-781-03.patch
export MAKEFLAGS=-j4
java -Xmx2200m -cp "$base/downloads/*:$JAVA_HOME/lib/tools.jar" org.apache.tools.ant.Main \
    -Dhost.name=x86_64-osx -Dtarget.name=x86_64-osx -Dconfig.name=production \
    -propertyfile "$base/addresses.properties" "-Dcomponents.cache.dir=$base/downloads" \
    "-Dautoconf.exe=$base/tools/bin/autoconf" \
    "-Dcp.libdirs= --build=x86_64-apple-darwin --host=x86_64-apple-darwin --disable-alsa --disable-qt-peer --disable-dssi --disable-gstreamer --disable-Werror" \
    "-Dc.args=-arch x86_64 -Dgreg_t=uintptr_t -Doff64_t=off_t -Dlseek64=lseek -fno-common -mstackrealign -m64 -Wl,-no_pie -O -DRVM_FOR_SSE2 -msse2 -Wno-error=implicit-function-declaration -Wno-error=incompatible-pointer-types -Wno-error=int-conversion -Wno-deprecated-declarations" runtime

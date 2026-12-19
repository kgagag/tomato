"""Prepare a local RuoYi 4.8.4 (springboot2) distribution for Tomato."""

import argparse
from collections import defaultdict
from io import BytesIO
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


def add_captcha(jar, resources):
    src = Path(__file__).with_name("ruoyi")
    with tempfile.TemporaryDirectory() as tmp:
        classes = Path(tmp)
        subprocess.run(["javac", "--release", "8", "-proc:none", "-encoding", "UTF-8",
                        "-cp", jar, "-d", classes, *sorted(src.glob("*.java"))], check=True)
        subprocess.run(["java", "-Djava.awt.headless=true", "-cp", classes,
                        "BuildGlyphs", resources / "tomato-glyphs.bin"], check=True)
        with ZipFile(jar, "a", ZIP_DEFLATED) as out:
            for file in (classes / "com").rglob("*.class"):
                name = file.relative_to(classes)
                out.write(file, name.as_posix())
                (resources / name).parent.mkdir(exist_ok=True, parents=True)
                (resources / name).write_bytes(file.read_bytes())


def prepare(source, dest):
    dest.mkdir(mode=0o700, parents=True, exist_ok=False)
    resources = dest / "expanded"
    factories = defaultdict(list)
    services = defaultdict(list)
    with ZipFile(source) as boot, ZipFile(dest / "ruoyi.jar", "w", ZIP_DEFLATED, compresslevel=1) as out:
        out.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\r\n"
                     "Main-Class: com.ruoyi.RuoYiApplication\r\nClass-Path: expanded/\r\n\r\n")

        def add(archive, prefix=""):
            for key in archive.namelist():
                if not key.startswith(prefix) or key.endswith("/"):
                    continue
                name = key[len(prefix):]
                # 旧索引指向合并前的依赖，不能用于查找新包里的资源。
                if name in ("META-INF/MANIFEST.MF", "META-INF/INDEX.LIST", "module-info.class"):
                    continue
                if name.startswith(("META-INF/versions/", "META-INF/maven/", "META-INF/native-image/")):
                    continue
                if name.startswith("META-INF/") and name.endswith((".SF", ".RSA", ".DSA", ".EC")):
                    continue
                data = archive.read(key)
                if name == "META-INF/spring.factories":
                    for line in data.decode().replace("\r", "").replace("\\\n", "").splitlines():
                        if not line.startswith("#") and "=" in line:
                            prop, value = line.split("=", 1)
                            factories[prop.strip()].append(value.strip())
                elif name.startswith("META-INF/services/") or name in (
                        "META-INF/spring.handlers", "META-INF/spring.schemas", "META-INF/spring.tooling"):
                    services[name].append(data)
                elif name.startswith("META-INF/"):
                    if name not in out.NameToInfo:
                        out.writestr(name, data)
                else:
                    # Tomato 从普通 JAR 加载类。Spring 和 MyBatis 在目录里扫描，避免反复遍历大包。
                    if name.endswith(".class") and name not in out.NameToInfo:
                        out.writestr(name, data)
                    if name.startswith("org/slf4j/impl/") and name.endswith(".class"):
                        continue
                    path = resources / name
                    if not path.resolve().is_relative_to(resources):
                        raise ValueError("Invalid entry: " + name)
                    if path.exists():
                        continue
                    if name == "ehcache/ehcache-shiro.xml":
                        data = data.replace(b'<diskStore path="java.io.tmpdir"/>', b'')
                        data = data.replace(b'overflowToDisk="true"', b'overflowToDisk="false"')
                    if name == "logback.xml":
                        data = data.replace(b"/home/ruoyi/logs", b"./logs")
                    path.parent.mkdir(exist_ok=True, parents=True)
                    path.write_bytes(data)

        add(boot, "BOOT-INF/classes/")
        for entry in boot.namelist():
            if entry.startswith("BOOT-INF/lib/") and entry.endswith(".jar"):
                with ZipFile(BytesIO(boot.read(entry))) as lib:
                    add(lib)
        out.writestr("META-INF/spring.factories",
                     "".join(k + "=" + ",".join(v) + "\n" for k, v in factories.items()))
        for name, parts in services.items():
            out.writestr(name, b"\n".join(parts))
    add_captcha(dest / "ruoyi.jar", resources)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path, help="ruoyi-admin/target/ruoyi-admin.jar")
    parser.add_argument("output", type=Path, help="new local directory")
    args = parser.parse_args()
    prepare(args.jar, args.output.resolve())

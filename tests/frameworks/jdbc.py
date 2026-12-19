"""Compare MySQL Connector/J and MyBatis on OpenJDK and Tomato."""
import argparse
import getpass
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from zipfile import ZipFile

from run import ROOT, HERE, compile_group, dependency

JARS = ["com.mysql:mysql-connector-j:8.3.0", "com.google.protobuf:protobuf-java:3.22.2",
        "org.mybatis:mybatis:3.5.16"]


def check(command, env, count):
    # Only report labels and exception types. Driver messages can contain connection details.
    proc = subprocess.run(command, cwd=ROOT, env=env, capture_output=True, text=True, timeout=180)
    lines = [s for s in proc.stdout.splitlines() if re.fullmatch(r"tomato/test/\w+ passed", s)]
    if proc.returncode or len(set(lines)) != count or len(lines) != count or lines[-1] != "tomato/test/JdbcClose passed":
        print(*lines, sep="\n")
        for line in proc.stderr.splitlines():
            error = re.match(r'(?:Exception in thread "main" |Caused by: )([\w.$]+)', line)
            if error:
                print(error.group(1))
        raise SystemExit(f"{Path(command[0]).name} failed (exit {proc.returncode})")
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tomato", type=Path, default=ROOT / "target/release/tomato")
    parser.add_argument("--download", action="store_true")
    parser.add_argument("--transactions", action="store_true", help="test writes on a session-local temporary table")
    args = parser.parse_args()
    binary = args.tomato.resolve(strict=True)
    urls = {"DB_URL": os.environ.pop("DB_URL", "")}
    if os.getenv("VIEW_DB_URL"):
        urls["VIEW_DB_URL"] = os.environ.pop("VIEW_DB_URL")
    username = os.environ.pop("DB_USERNAME", "")
    password = os.environ.pop("DB_PASSWORD", "")
    if not urls["DB_URL"] or not username:
        raise SystemExit("Set DB_URL and DB_USERNAME to run the MySQL tests.")
    if not password and sys.stdin.isatty():
        password = getpass.getpass("JDBC password: ")
    if not password:
        raise SystemExit("Missing DB_PASSWORD")
    for name in ("charsets.jar", "ext/bcprov.jar", "jsse.jar"):
        if not (ROOT / "bin/lib" / name).is_file():
            raise SystemExit("Missing bin/lib/" + name + ". See README for JDBC setup.")
    with tempfile.TemporaryDirectory(prefix="tomato-jdbc-") as folder:
        work = Path(folder)
        compile_group(work, "Jdbc", [dependency(j, args.download) for j in JARS])
        jar = work / "tomato-tests.jar"
        with ZipFile(jar, "a") as out:
            out.write(HERE / "ItemMapper.xml", "ItemMapper.xml")
        subprocess.run(["jar", "ufe", jar, "tomato.test.JdbcChecks"], check=True)
        for key, url in urls.items():
            print(key, flush=True)
            env = dict(os.environ, DB_URL=url, DB_USERNAME=username, DB_PASSWORD=password)
            options = ["-Xmx128m", "-jar", str(jar)]
            transactions = args.transactions and key == "DB_URL"
            if transactions:
                options.append("--transactions")
            count = 16 if transactions else 13
            expected = check(["java", *options], env, count)
            actual = check([binary, *options], env, count)
            if actual != expected:
                raise SystemExit("JDBC results differ")
            print(*actual, sep="\n")
            print(f"{len(actual)} checks matched", flush=True)


if __name__ == "__main__":
    main()

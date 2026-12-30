"""List Java 8 ACC_NATIVE declarations and their dispatch patterns, not semantic coverage."""

import argparse
from collections import Counter
import csv
import os
from pathlib import Path
import re
from struct import unpack_from
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]


def methods(data):
    # Read only the constant pool and member headers. Never initialize an rt.jar class.
    if data[:4] != b"\xca\xfe\xba\xbe":
        raise ValueError("not a class file")
    pos = 8

    def u2():
        nonlocal pos
        pos += 2
        return unpack_from(">H", data, pos - 2)[0]

    sizes = {3: 4, 4: 4, 5: 8, 6: 8, 7: 2, 8: 2, 9: 4, 10: 4, 11: 4,
             12: 4, 15: 3, 16: 2, 18: 4}
    count = u2()
    strings = {}
    i = 1
    while i < count:
        tag = data[pos]
        pos += 1
        if tag == 1:
            length = u2()
            strings[i] = data[pos:pos + length]
            pos += length
        else:
            pos += sizes[tag]
        i += 2 if tag in (5, 6) else 1
    pos += 6  # flags, this_class, super_class
    interfaces = u2()
    pos += 2 * interfaces
    for is_method in (False, True):
        for _ in range(u2()):
            flags, name, descriptor = u2(), u2(), u2()
            if is_method and flags & 0x0100:
                yield strings[name].decode(), strings[descriptor].decode()
            for _ in range(u2()):
                pos += 6 + unpack_from(">I", data, pos + 2)[0]


def dispatch(source):
    # Both leaf_native and invoke_native use (class, name, descriptor) tuples.
    # Keep descriptor wildcards separate from exact matches.
    source = re.sub(r'//[^\n]*', '', source)
    source = re.sub(r'\w+\s*@\s*\(([^()]+)\)', r'\1', source)
    if os.name != 'posix':
        source = re.sub(r'#\[cfg\(unix\)\].*?=>', '=>', source, flags=re.S)
    literal = r'"[^"]+"'
    choices = rf'{literal}(?:\s*\|\s*{literal})*'
    pattern = rf'\(\s*({choices})\s*,\s*({choices}|op)\s*,\s*({literal}|_|desc)\s*,?\s*\)'
    exact, wildcard = set(), set()
    for owner, name, desc in re.findall(pattern, source):
        for cls in re.findall(r'"([^"]+)"', owner):
            if name == "op":
                # java.lang.reflect.Array has a guarded get*/set* arm.
                if cls != "java/lang/reflect/Array":
                    raise ValueError(f"unknown dispatch guard on {cls}")
                wildcard.add((cls, "get*"))
                wildcard.add((cls, "set*"))
                continue
            for method in re.findall(r'"([^"]+)"', name):
                if desc in ("_", "desc"):
                    wildcard.add((cls, method))
                else:
                    exact.add((cls, method, desc.strip('"')))

    def match(owner, method, desc):
        if (owner, method, desc) in exact:
            return "exact"
        if (owner, method) in wildcard or (owner, method[:3] + '*') in wildcard:
            return "wildcard"
        return "missing"

    return match


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    default = ROOT / "bin/lib/rt.jar"
    parser.add_argument("--jar", type=Path, default=default if default.is_file() else ROOT / "jre/lib/rt.jar")
    parser.add_argument("--output", type=Path, default=ROOT / "target/native-inventory.csv")
    args = parser.parse_args()
    match = dispatch("\n".join(p.read_text(encoding="utf-8") for p in (ROOT / "src/native/native.rs", ROOT / "src/native/native/registry.rs")))
    rows = []
    with ZipFile(args.jar) as jar:
        for name in sorted(jar.namelist()):
            if name.endswith(".class"):
                owner = name[:-6]
                for method, desc in methods(jar.read(name)):
                    rows.append((owner, method, desc, match(owner, method, desc)))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("w", encoding="utf-8", newline="") as out:
        writer = csv.writer(out)
        writer.writerow(["class", "method", "descriptor", "dispatch"])
        writer.writerows(rows)
    print(args.jar, "->", args.output)
    for label, group in [("All", rows), ("Unsafe", [r for r in rows if r[0] == "sun/misc/Unsafe"])]:
        print(label, len(group), dict(Counter(row[3] for row in group)))
    for owner, method, desc, kind in rows:
        if owner == "sun/misc/Unsafe" and kind == "missing":
            print("  missing", method + desc)


if __name__ == "__main__":
    main()

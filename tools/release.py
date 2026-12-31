# py -3 tools/release.py [--no-build]
# Builds the program for other people and packs it: target/publish/Maksar_Windows.zip
#  - it runs without the Visual C++ runtime being installed
#  - no folder names of this PC are left inside of it
#  - the licences of the libraries inside of it come along
import json, os, pathlib, re, subprocess, sys, zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "publish"
EXE = OUT / "release" / "Maksar.exe"
HOME = pathlib.Path.home()
CARGO = pathlib.Path(os.environ.get("CARGO_HOME", HOME / ".cargo"))


def build():
    flags = ["-Ctarget-feature=+crt-static", f"--remap-path-prefix={CARGO}=cargo", f"--remap-path-prefix={ROOT}=maksar"]
    env = os.environ | {"CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}
    subprocess.run(["cargo", "build", "--release", "--offline", "--locked", "--target-dir", str(OUT)], cwd=ROOT, env=env, check=True)


def check():
    program = EXE.read_bytes()
    low = program.lower()
    for name in {HOME.name, str(HOME), str(ROOT)}:
        for form in (name.lower().encode(), name.lower().encode("utf-16le")):
            assert form not in low, f"{name!r} is still inside of the program"
    needs = {m.decode().lower() for m in re.findall(rb"(?i)\b(?:vcruntime|msvcp|ucrtbase|api-ms-win-crt)[\w-]*\.dll", program)}
    assert not needs, f"it needs {needs}"


def licences():
    """The licence of everything which ends up in the program, not of what only helps to build it"""
    meta = json.loads(subprocess.run(["cargo", "metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"],
                                     cwd=ROOT, check=True, capture_output=True).stdout)
    packages, nodes = {p["id"]: p for p in meta["packages"]}, {n["id"]: n for n in meta["resolve"]["nodes"]}
    own = meta["resolve"]["root"]
    seen, left = set(), [own]
    while left:
        package = left.pop()
        if package in seen or any("proc-macro" in t["kind"] for t in packages[package]["targets"]):
            continue
        seen.add(package)
        left += [d["pkg"] for d in nodes[package]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    parts = ["Maksar contains these libraries, and the standard library of Rust (https://www.rust-lang.org, MIT OR Apache-2.0).\n"
             "The source of each one is at https://crates.io/crates/<name>/<version>.\n"
             "Those under MPL-2.0 are used unchanged; that licence is at https://mozilla.org/MPL/2.0/.\n"]
    for p in sorted((packages[i] for i in seen - {own}), key=lambda p: p["name"]):
        folder = pathlib.Path(p["manifest_path"]).parent
        files = sorted(f for f in folder.iterdir() if f.is_file() and re.match(r"(?i)(licen[cs]e|copying|notice|unlicense)", f.name))
        # One of them is enough where it's up to the user, and MIT is the short one
        if "OR" in p["license"].replace("/", " OR ") and " AND " not in p["license"]:
            files = [f for f in files if "mit" in f.name.lower()] or files
        parts.append(f"{'=' * 100}\n{p['name']} {p['version']}: {p['license']}\n{p.get('repository') or ''}\n")
        parts += [f.read_text("utf-8", "replace").strip() + "\n" for f in files]
    return "\n".join(parts), len(seen) - 1


def pack():
    text, count = licences()
    target = OUT / "Maksar_Windows.zip"
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        z.write(EXE, "Maksar/Maksar.exe")
        z.write(ROOT / "NOTICE.md", "Maksar/NOTICE.md")
        z.writestr("Maksar/LICENSES.txt", text)
        z.writestr("Maksar/README.txt", (ROOT / "tools" / "readme.txt").read_text("utf-8").replace("\n", "\r\n").encode("utf-8-sig"))
    print(f"{target}: {target.stat().st_size / 1e6:.1f} MB, with the licences of {count} libraries")


if __name__ == "__main__":
    if "--no-build" not in sys.argv:
        build()
    check()
    pack()

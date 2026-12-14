"""Collects the licence texts of everything built into Honryuu and its setup: licenses/others.txt.
Run after changing dependencies:  python scripts/notices.py"""
import json, pathlib, subprocess

root = pathlib.Path(__file__).resolve().parent.parent
deps = pathlib.Path.home() / "Dev" / "honryuu-deps" / "src"
texts, missing = {}, []


def add(files, label):
    files = [f for f in files if f.is_file()]
    if not files:
        missing.append(label)
    for f in files:
        text = "\n".join(line.rstrip() for line in f.read_text("utf-8", "replace").strip().splitlines())
        texts.setdefault(text, []).append(label)


NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
for crate in (".", "app", "installer"):
    meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--offline", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"], cwd=root / crate))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo, used = [i for i, p in packages.items() if not p["source"]], set()
    while todo:
        at = todo.pop()
        if at not in used:
            used.add(at)
            todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    for p in sorted((packages[i] for i in used if packages[i]["source"]), key=lambda p: p["name"]):
        folder = pathlib.Path(p["manifest_path"]).parent
        add([f for f in sorted(folder.rglob("*")) if len(f.relative_to(folder).parts) <= 2 and f.name.upper().startswith(NAMES)], f'{p["name"]} {p["version"]} ({p["license"]})')


def one(pattern, name, label):
    folder = next(iter(sorted(deps.glob(pattern))), None)
    assert folder and (folder / name).is_file(), f"no {name} in {deps / pattern}"
    add([folder / name], label)


one("libtorrent/*", "LICENSE", "libtorrent 2.1.3, changed as described in engine/patches (BSD-3-Clause), https://libtorrent.org")
one("boost/*", "LICENSE_1_0.txt", "Boost 1.92.0, changed as described in engine/patches (BSL-1.0), https://boost.org")
one("openssl/*", "LICENSE.txt", "OpenSSL 3.5.10 (Apache-2.0), https://openssl.org")
add([root / "app/ui/fonts/OFL.txt"], "Zen Kaku Gothic New and Shippori Mincho (OFL-1.1)")

out = "Honryuu is built with the work of many people. Thank you.\n"
for text, labels in sorted(texts.items(), key=lambda t: t[1][0].lower()):
    out += "\n" + "=" * 80 + "\n" + "\n".join(dict.fromkeys(labels)) + "\n" + "-" * 80 + "\n" + text + "\n"
if missing:
    out += "\n" + "=" * 80 + "\nAlso used, under the licence named beside each:\n" + "\n".join(sorted(set(missing))) + "\n"
(root / "licenses").mkdir(exist_ok=True)
(root / "licenses/others.txt").write_text(out, "utf-8", newline="\n")
print(f"others.txt: {len(texts)} texts, {len(set(missing))} without a licence file")

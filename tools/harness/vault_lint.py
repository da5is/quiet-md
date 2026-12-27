"""Linting in an Obsidian vault (docs/design/obsidian-vault.md, 6.4), in made-up scratch vaults; every file
compared after each step.

- Typed in and left to the autosave, a note gets what was typed and nothing else; then Ctrl+S lints the lines
  typed in, the blank lines beside them, and no other; Ctrl+Z brings the file back to the byte.
- Where the vault has no Linter settings, or some that are cut short, Ctrl+S only saves.
- Ctrl+S in an empty topic leaves it at zero bytes.
- Lint This Note shows its changes and writes nothing until Apply; undone, the file is as it was.
- A list item that is only `![[file]]` shows the file's card; settings list the vault's rules.

Build with --features devtools (FDL_BIN, default target/quick/quiet_md); SHOTS_DIR keeps the screenshots.
Runs on Linux under a display (Xvfb) as well as on macOS.
"""
import datetime, json, os, struct, subprocess, sys, time, zlib
from pathlib import Path
from hlib import scratch_dir

repo = Path(__file__).resolve().parents[2]
binary = os.environ.get("FDL_BIN") or str(repo / "target/quick/quiet_md")
work = scratch_dir("quiet-vault-lint-")
mod = "cmd" if sys.platform == "darwin" else "ctrl"
chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 240, 90, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + b"\x70\x90\x60" * 240 for _ in range(90)))) + chunk(b"IEND", b"")
NOTE = """# Garden plan
What to do before the frost.\x20
## [[Alpha]]
* Order the seeds\x20\x20
* Mend the _south_ fence



See https://example.com/frost-dates for the days.
```sh
echo "* not a list"\x20
```
#### Tools
- a __sharp__ spade
- the barrow
"""
RULES = ["heading-blank-lines", "header-increment", "no-bare-urls", "unordered-list-style", "ordered-list-style", "emphasis-style", "strong-style", "consecutive-blank-lines", "empty-line-around-code-fences", "empty-line-around-tables",
         "empty-line-around-blockquotes", "empty-line-around-horizontal-rules", "trailing-spaces", "line-break-at-document-end", "file-name-heading"]


def vault(name, files):
    v = work / name / "vault"
    linter = json.dumps({"ruleConfigs": {r: {"enabled": True} for r in RULES}, "lintOnSave": True})
    files = {".obsidian/app.json": json.dumps({"attachmentFolderPath": "attachments", "newFileLocation": "folder", "newFileFolderPath": "topics"}), ".obsidian/plugins/obsidian-linter/data.json": linter, "topics/Alpha.md": "", **files}
    for r, t in files.items():
        p = v / r
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(t if isinstance(t, bytes) else t.encode())
    return v


def tree(v): return {str(p.relative_to(v)): p.read_bytes() for p in sorted(v.rglob("*")) if p.is_file()}


def run(v, script, look="light"):
    home = v.parent
    (home / "tmp").mkdir(exist_ok=True)
    # (a library in a vault keeps its settings in the app's data, for QUIET_MD_HOME in the temporary folder, once it was opened)
    kept = lambda: [d for d in (home / "tmp").glob("quiet-md-local/homes/*/vaults/*") if d.is_dir()]
    if script != "wait 100":
        if not kept(): run(v, "wait 100")
        for d in kept(): (d / "preferences.json").write_text(json.dumps({"appearance": look, "language": "en", "english": True, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    shots = [l.split()[1] for l in script.splitlines() if l.startswith("shot ")]
    screen = os.environ.get("SHOTS_DIR") if sys.platform != "darwin" else None
    # (Linux's renderer reads no frame back: the X screen is taken instead, when `frame` says the script is there)
    if sys.platform != "darwin": script = "\n".join("frame\nwait 1500" if l.startswith("shot ") else l for l in script.splitlines())
    (home / "s.txt").write_text("resize 1100 820\nplace 0 0\nwait 2500\n" + script + "\nquit\n")
    env = {**os.environ, "HOME": str(home / "home"), "TMPDIR": str(home / "tmp"), "QUIET_MD_HOME": str(v), "FDL_SCRIPT": str(home / "s.txt"), "FDL_SHOTS": os.environ.get("SHOTS_DIR", str(home)), "FDL_NOPARK": "1"}
    env.pop("XDG_DATA_HOME", None)
    with open(home / "log", "w") as log:
        app = subprocess.Popen([binary], env=env, cwd=home, stdout=log, stderr=subprocess.STDOUT)
        try:
            taken, end = 0, time.time() + 120
            while app.poll() is None and time.time() < end:
                if screen and taken < len(shots) and (home / "log").read_text().count("devtools: frame ") > taken:
                    time.sleep(.7)
                    subprocess.run(["scrot", "-o", f"{screen}/{shots[taken]}.png"], check=True)
                    taken += 1
                time.sleep(.05)
        finally:
            if app.poll() is None: app.kill()
        code = app.wait()
    if code: sys.exit(f"{v.parent.name}: exited with {code}\n" + (home / "log").read_text()[-2000:])
    return tree(v)


def changed(before, after): return sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k))


def check(name, got, want):
    if got != want: sys.exit(f"{name}:\n  got  {got!r}\n  want {want!r}")
    print(f"ok  {name}")


page = "pages/Garden plan.md"
open_it = "row pages\nwait 600\nrow Garden plan\nwait 1200\n"
typed = NOTE.replace("Mend the _south_ fence", "Mend the _south_ fence soon")
linted = typed.replace("\n\n\n\nSee", "\n\nSee")

v = vault("auto", {page: NOTE})
before = tree(v)
after = run(v, open_it + "clicktext Mend the\nwait 300\nkey end\ntype  soon\nwait 2500\nshot lint-autosave")
check("the autosave writes what was typed and lints nothing", (changed(before, after), after[page].decode()), ([page], typed))

v = vault("ctrl-s", {page: NOTE})
after = run(v, open_it + f"clicktext Mend the\nwait 300\nkey end\ntype  soon\nwait 200\nkey {mod}-s\nwait 1500\nshot lint-ctrl-s")
check("Ctrl+S lints the line typed in and the blank lines by it", (changed(before, after), after[page].decode()), ([page], linted))

for name, settings in [("no-linter", None), ("cut-short", b'{"ruleConfigs":{"trailing-spa')]:
    v = vault(name, {page: NOTE})
    data = v / ".obsidian/plugins/obsidian-linter/data.json"
    if settings is None: data.unlink()
    else: data.write_bytes(settings)
    after = run(v, open_it + f"clicktext Mend the\nwait 300\nkey end\ntype  soon\nwait 200\nkey {mod}-s\nwait 1500\nshot lint-{name}")
    check(f"Ctrl+S only saves: {name}", after[page].decode(), typed)

v = vault("undo", {page: NOTE})
after = run(v, open_it + f"clicktext Mend the\nwait 300\nkey end\ntype  soon\nwait 200\nkey {mod}-s\nwait 1500\nkey {mod}-z\nwait 1500")
check("undone, the file is as before the lint", after[page].decode(), typed)

v = vault("typed-on", {page: NOTE})
after = run(v, open_it + f"clicktext Mend the\nwait 300\nkey end\ntype  soon\nwait 200\nkey {mod}-s\nwait 900\ntype er\nkey {mod}-s\nwait 1500")
check("the caret is where it was: typing goes on there", after[page].decode(), linted.replace("soon", "sooner"))

v = vault("empty", {})
before = tree(v)
after = run(v, f"key {mod}-s\nwait 900\nclick 600 300\nkey {mod}-s\nwait 1500")
check("Ctrl+S in an empty topic changes nothing", (changed(before, after), after["topics/Alpha.md"]), ([], b""))

ask = "clicktext Mend the\nwait 300\nanchor doc-more\nwait 700\nrow Lint This Note\nwait 1500\n"
for look in ("light", "dark"):
    v = vault(f"ask-{look}", {page: NOTE})
    before = tree(v)
    after = run(v, open_it + ask + f"shot lint-diff-{look}\nanchor lint-levels\nwait 500\nshot lint-diff-levels-{look}\nkey escape\nwait 800", look)
    check(f"the preview writes nothing ({look})", changed(before, after), [])
v = vault("apply", {page: NOTE})
after = run(v, open_it + ask + "anchor lint-yes\nwait 1500\nshot lint-applied")
want = """# Garden plan

What to do before the frost.

## [[Alpha]]

- Order the seeds
- Mend the *south* fence

See <https://example.com/frost-dates> for the days.

```sh
echo "* not a list"\x20
```

#### Tools

- a **sharp** spade
- the barrow
"""
check("applied", after[page].decode(), want.replace("*south*", "_south_").replace("**sharp**", "__sharp__"))

today = datetime.date.today()
day = lambda n: f"daily/{today - datetime.timedelta(days=n)}.md"
v = vault("day", {".obsidian/daily-notes.json": json.dumps({"folder": "daily", "format": "YYYY-MM-DD"}), day(0): f"# {today}\n\nToday. \n", day(1): "# Yesterday\nLine one. \n* two \n"})
before = tree(v)
after = run(v, f"anchor sb-today\nwait 1500\nclicktext Line one\nwait 900\nkey end\ntype Added.\nwait 300\nkey {mod}-s\nwait 1800")
check("Ctrl+S in an older day under today's lints that day", (changed(before, after), after[day(1)].decode()), ([day(1)], "# Yesterday\n\nLine one.Added.\n* two \n"))

files = {"attachments/2026-01-05-Plan.docx": b"made up " * 3000, "attachments/fence.png": png, page: "# Garden plan\n\n- ![[2026-01-05-Plan.docx]]\n- Words of its own\n    - ![[2026-01-05-Plan.docx]]\n- [ ] ![[2026-01-05-Plan.docx]]\n    - what is under it\n1. ![[fence.png]]\n2. ![[Alpha]]\n3. Words with ![[2026-01-05-Plan.docx]] in them\n"}
v = vault("card", files)
before = tree(v)
after = run(v, open_it + "shot list-item-card\nclicktext Words of its own\nkey end\ntype !\nwait 2000")
check("an edit beside a card in a list changes that line only", (changed(before, after), after[page]), ([page], before[page].replace(b"its own", b"its own!")))
v = vault("settings", {page: NOTE})
run(v, "row Settings\nwait 900\nrow Editing\nwait 900\nwheel 700 500 1300\nwait 700\nshot lint-settings")
print("all good")

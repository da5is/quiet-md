"""A topic's cards edited in an Obsidian vault (docs/design/obsidian-vault.md, 5.2, 6.2, 6.4), in made-up scratch
vaults; every file compared after each run.

- Typed in, a card changes its line in its note and nothing else, also when another program changes the note meanwhile.
- The section deleted outside while a card of it is typed in stays deleted.
- Ctrl+S in a card lints the lines typed in, in its section only; Ctrl+Z after it puts the file back to the byte.
- A daily note edited in the day stream, then as a card of a topic, has both.
- A file dropped on a card, or on an older day, without the caret in it: linked there, named after that note.

Build with --features devtools (FDL_BIN, default target/quick/quiet_md); SHOTS_DIR keeps the screenshots.
Runs on Linux under a display (Xvfb) as well as on macOS (without the screenshots there).
"""
import datetime, json, os, subprocess, sys, time
from pathlib import Path
from hlib import scratch_dir

repo = Path(__file__).resolve().parents[2]
binary = os.environ.get("FDL_BIN") or str(repo / "target/quick/quiet_md")
work = scratch_dir("quiet-vault-cards-")
mod = "cmd" if sys.platform == "darwin" else "ctrl"
page = "pages/Garden plan.md"
today = datetime.date.today()
day = lambda n: f"daily/{today - datetime.timedelta(days=n)}.md"
NOTE = """# Garden plan
What to do before the frost.\x20
## [[Alpha]]
* Order the seeds\x20\x20
* Mend the _south_ fence



See the almanac.
## Other things
* a barrow\x20\x20
"""


def vault(name, files):
    v = work / name / "vault"
    files = {".obsidian/app.json": json.dumps({"newFileLocation": "folder", "newFileFolderPath": "topics", "showInlineTitle": False}),
             ".obsidian/daily-notes.json": json.dumps({"folder": "daily", "format": "YYYY-MM-DD"}), "topics/Alpha.md": "",
             ".obsidian/plugins/obsidian-linter/data.json": json.dumps({"ruleConfigs": {r: {"enabled": True} for r in ["heading-blank-lines", "consecutive-blank-lines", "trailing-spaces", "emphasis-style"]}}), **files}
    for r, t in files.items():
        p = v / r
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(t, newline="")
    return v


def tree(v): return {str(p.relative_to(v)): p.read_bytes() for p in sorted(v.rglob("*")) if p.is_file()}


def run(v, script, outside=()):
    """`mark` in the script: the next of `outside` is done there; `shot NAME`: a picture of the screen."""
    home = v.parent
    for d in ("home", "tmp"): (home / d).mkdir(exist_ok=True)
    marks = [l for l in script.splitlines() if l.startswith(("mark", "shot "))]
    (home / "s.txt").write_text("resize 1100 820\nwait 2500\n" + "\n".join("frame\nwait 1800" if l in marks else l for l in script.splitlines()) + "\nquit\n")
    env = {**os.environ, "HOME": str(home / "home"), "TMPDIR": str(home / "tmp"), "QUIET_MD_HOME": str(v), "FDL_SCRIPT": str(home / "s.txt"), "FDL_NOPARK": "1"}
    env.pop("XDG_DATA_HOME", None)
    outside, done, end = iter(outside), 0, time.time() + 120
    with open(home / "log", "w") as log:
        app = subprocess.Popen([binary], env=env, cwd=home, stdout=log, stderr=subprocess.STDOUT)
        try:
            while app.poll() is None and time.time() < end:
                if done < len(marks) and (home / "log").read_text().count("devtools: frame ") > done:
                    if marks[done].startswith("mark"): next(outside)()
                    elif os.environ.get("SHOTS_DIR") and sys.platform != "darwin":
                        time.sleep(.7)
                        subprocess.run(["scrot", "-o", f"{os.environ['SHOTS_DIR']}/{marks[done].split()[1]}.png"], check=True)
                    done += 1
                time.sleep(.05)
        finally:
            if app.poll() is None: app.kill()
        code = app.wait()
    if code: sys.exit(f"{home.name}: exited with {code}\n" + (home / "log").read_text()[-2000:])
    return tree(v)


def changed(before, after): return sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k))


def check(name, got, want):
    if got != want: sys.exit(f"{name}:\n  got  {got!r}\n  want {want!r}")
    print(f"ok  {name}")


# (the first page of a vault without a daily note, its folder open)
topic = "row Alpha\nwait 1500\n"
card = topic + "clicktext Mend the\nwait 900\nkey end\n"
typed = NOTE.replace("fence", "fence soon")

v = vault("typed", {page: NOTE})
before = tree(v)
after = run(v, card + "type  soon\nwait 2000\nshot card-typed")
check("typed in a card: its line, and nothing else", (changed(before, after), after[page].decode()), ([page], typed))

v = vault("outside", {page: NOTE})
p = v / page
after = run(v, card + "type  soon\nmark\ntype er\nmark\nshot card-merged\nwait 1500",
            [lambda: p.write_text(p.read_text().replace("almanac", "new almanac").replace("a barrow", "two barrows")), lambda: p.write_text("Written above.\n" + p.read_text())])
check("another program's changes, in the section and beside it, are merged with it", after[page].decode(),
      "Written above.\n" + typed.replace("soon", "sooner").replace("almanac", "new almanac").replace("a barrow", "two barrows"))

v = vault("deleted", {page: NOTE})
p = v / page
gone = NOTE[:NOTE.index("## [[Alpha]]")] + NOTE[NOTE.index("## Other"):]
after = run(v, card + "type  soon\nwait 1500\nmark\ntype er\nwait 1500\nshot card-lost", [lambda: p.write_text(gone)])
check("a section deleted outside stays deleted", after[page].decode(), gone)

linted = typed.replace("\n\n\n\nSee", "\n\nSee")
v = vault("lint", {page: NOTE})
after = run(v, card + f"type  soon\nwait 200\nkey {mod}-s\nwait 1800\nshot card-linted")
check("Ctrl+S in a card lints what was typed there, in its section", (changed(before, after), after[page].decode()), ([page], linted))

v = vault("lint-undo", {page: NOTE})
after = run(v, card + f"type  soon\nwait 200\nkey {mod}-s\nwait 1800\nkey {mod}-z\nwait 1800")
check("undone in the card, the file is as before the lint", after[page].decode(), typed)

YESTERDAY = "Rain all day.\n## [[Alpha]] talk\n* said _this_ once\n\n\n## Later\n* tea\n"
v = vault("day", {day(0): f"# {today}\n\nToday.\n", day(1): YESTERDAY})
before = tree(v)
after = run(v, "anchor sb-today\nwait 1500\nclicktext Rain all\nwait 900\nkey end\ntype Cold too.\nshot day-stream\n" + topic + "clicktext said\nwait 900\nkey end\ntype  more\nwait 1800\nshot day-card\nanchor sb-today\nwait 1500\nclicktext Rain all\nwait 900\nkey end\ntype Dark.\nwait 1800\nshot day-again")
check("a day edited in the stream, as a card, and in the stream again", (changed(before, after), after[day(1)].decode()),
      ([day(1)], YESTERDAY.replace("all day.", "all day.Cold too.Dark.").replace("once", "once more")))
given = work / "given"
given.mkdir()
(given / "Plan.docx").write_bytes(b"made up docx")
v = vault("dropped", {page: NOTE, day(0): f"# {today}\n\nToday.\n", day(1): YESTERDAY})
before = tree(v)
# (on the card's last item, then under the older day's first line; on the tabs over the cards nothing is taken)
drop = lambda words: f"droptext {given}/Plan.docx {words}\nwait 2500\n"
nowhere = f"filedrag 600 228 {given}/Plan.docx\nwait 300\nfiledrop 600 228\nwait 1500\n"
after = run(v, topic + nowhere + drop("Mend the") + "shot card-dropped\nanchor sb-today\nwait 1500\n" + drop("Rain all") + "shot day-dropped")
name = day(1).split("/")[1][:-3]
check("files dropped on a card and on an older day are linked where they land, named after that note", (changed(before, after), after[page].decode(), after[day(1)].decode()),
      (sorted([f"{name}-Plan.docx", "Garden plan-Plan.docx", page, day(1)]), NOTE.replace("fence\n", "fence\n    ![[Garden plan-Plan.docx]]\n"), YESTERDAY.replace("all day.\n", f"all day.\n![[{name}-Plan.docx]]\n")))
print("all good")

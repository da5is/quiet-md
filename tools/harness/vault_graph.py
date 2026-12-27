"""The command palette, the graph, attachments in the lists, comments and highlights and the export of a
topic page, in a made-up Obsidian vault of a few hundred linked notes; every file compared afterwards
(docs/design/obsidian-vault.md, 6.7 to 6.10).

- Ctrl+P lists what applies, a command typed and Enter runs it; Esc leaves the page as it was.
- A place that names a topic without a link is listed, linked after its preview, and Undo puts the note back.
- The graph opens, is searched, dragged, zoomed, narrowed to a note, and a click opens a note.
- After all the rest no file of the vault has changed.

Build with --features devtools (FDL_BIN, default target/quick/quiet_md); SHOTS_DIR keeps the screenshots.
`CASES` picks some (`speed` only when named); `NOTES` how many notes. Runs on Linux under a display (Xvfb) as well as on macOS.
"""
import datetime, json, os, random, subprocess, sys, time
from pathlib import Path
from hlib import scratch_dir

repo = Path(__file__).resolve().parents[2]
binary = os.environ.get("FDL_BIN") or str(repo / "target/quick/quiet_md")
work = scratch_dir("quiet-vault-graph-")
mod = "cmd" if sys.platform == "darwin" else "ctrl"
FIRST = "Alder Birch Cedar Dune Ember Fern Garnet Harbor Iris Juniper Kelp Larch Maple Nettle Onyx Poppy Quartz Reed Sage Thistle Umber Violet Willow Yarrow Zephyr".split()
SECOND = "plan review budget workshop migration survey handbook archive roadmap interview launch audit".split()


def notes(count, seed=7):
    """`count` notes: topics in a few areas, pages about them, and a daily note a day that sends sections to topics."""
    r = random.Random(seed)
    names = [f"{a} {b}" for b in SECOND for a in FIRST]
    r.shuffle(names)
    n = max(6, count // 8)
    topics = [names.pop() for _ in range(n)] if n < 200 else [f"{names[i % len(names)]} {i}" for i in range(n)]
    # most links stay within an area, a few topics in each get most of them, as in a real vault
    areas = [topics[i::max(2, n // 7)] for i in range(max(2, n // 7))]
    def pick(area, k):
        out = []
        for _ in range(k):
            t = areas[area] if r.random() < .88 else r.choice(areas)
            out += r.choices(t, [1 / (i + 1) for i in range(len(t))])
        return list(dict.fromkeys(out))
    files = {f"topics/{t}.md": "" for t in topics}
    pages = [f"Note {i:04} on {r.choice(SECOND)}" for i in range(count // 2 - n // 2)]
    for i, p in enumerate(pages):
        area = i % len(areas)
        links = " and ".join(f"[[{t}]]" for t in pick(area, r.choice([1, 1, 2]))) if i % 11 else "nothing in particular"
        near = f"\n\nSee also [[{pages[i - len(areas)]}]]." if r.random() < .25 and i >= len(areas) else ""
        files[f"pages/{p}.md"] = f"# {p}\n\nAbout {links}.{near}\n"
    today = datetime.date.today()
    for i in range(count - n - len(pages)):
        d = today - datetime.timedelta(days=i)
        area = (i // 5) % len(areas)
        body = "".join(f"## [[{t}]]\n\n- Talked it over\n- Next: [[{r.choice(areas[area])}]]\n\n" for t in pick(area, r.choice([1, 1, 2])))
        if r.random() < .12: body += f"- Ask about [[{r.choice(FIRST)} to be written]]\n"
        files[f"dailynotes/{d:%Y-%m}/{d}.md"] = f"# {d}\n\n{body}"
    return files

def vault(name, files):
    v = work / name / "vault"
    base = {".obsidian/app.json": json.dumps({"attachmentFolderPath": "attachments", "newFileLocation": "folder", "newFileFolderPath": "topics", "showInlineTitle": False, "openBehavior": "daily"}),
            ".obsidian/daily-notes.json": json.dumps({"folder": "dailynotes", "format": "YYYY-MM/YYYY-MM-DD"})}
    for r, t in {**base, **files}.items():
        p = v / r
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(t if isinstance(t, bytes) else t.encode())
    return v


def tree(v): return {str(p.relative_to(v)): p.read_bytes() for p in sorted(v.rglob("*")) if p.is_file()}


# the app's time on the processor, as it ran last: (when, seconds)
cpu = []


def run(v, script, look="light", size=(1180, 820)):
    home = v.parent
    (home / "tmp").mkdir(exist_ok=True)
    kept = lambda: [d for d in (home / "tmp").glob("quiet-md-local/homes/*/vaults/*") if d.is_dir()]
    if script != "wait 100":
        if not kept(): run(v, "wait 100")
        for d in kept(): (d / "preferences.json").write_text(json.dumps({"appearance": look, "language": "en", "english": True, "seen_version": "9.9.9", "auto_update": False, "quick_hotkey": False}))
    shots = [l.split()[1] for l in script.splitlines() if l.startswith("shot ")]
    screen = os.environ.get("SHOTS_DIR") if sys.platform != "darwin" else None
    # (Linux's renderer reads no frame back: the X screen is taken instead, when `frame` says the script is there)
    if sys.platform != "darwin": script = "\n".join("frame\nwait 1500" if l.startswith("shot ") else l for l in script.splitlines())
    (home / "s.txt").write_text(f"resize {size[0]} {size[1]}\nplace 0 0\nwait 2500\n{script}\nquit\n")
    env = {**os.environ, "HOME": str(home / "home"), "TMPDIR": str(home / "tmp"), "QUIET_MD_HOME": str(v), "FDL_SCRIPT": str(home / "s.txt"), "FDL_SHOTS": os.environ.get("SHOTS_DIR", str(home)), "FDL_NOPARK": "1", "FDL_NOBLINK": "1"}
    env.pop("XDG_DATA_HOME", None)
    with open(home / "log", "w") as log:
        cpu.clear()
        app = subprocess.Popen([binary], env=env, cwd=home, stdout=log, stderr=subprocess.STDOUT)
        try:
            taken, end = 0, time.time() + 180
            while app.poll() is None and time.time() < end:
                if screen and taken < len(shots) and (home / "log").read_text(errors="replace").count("devtools: frame ") > taken:
                    time.sleep(.7)
                    subprocess.run(["scrot", "-o", f"{screen}/{shots[taken]}.png"], check=True)
                    taken += 1
                try: cpu.append((time.time(), sum(map(int, Path(f"/proc/{app.pid}/stat").read_text().rsplit(")", 1)[1].split()[11:13])) / os.sysconf("SC_CLK_TCK")))
                except OSError: pass
                time.sleep(.05)
        finally:
            if app.poll() is None: app.kill()
        code = app.wait()
    if code: sys.exit(f"{v.parent.name}: exited with {code}\n" + (home / "log").read_text(errors="replace")[-2000:])
    return tree(v)


def changed(before, after): return sorted(k for k in before.keys() | after.keys() if before.get(k) != after.get(k))


def check(name, got, want):
    if got != want: sys.exit(f"{name}:\n  got  {got!r}\n  want {want!r}")
    print(f"ok  {name}", flush=True)


cases = [c for c in os.environ.get("CASES", "").split(",") if c]
# a page by the search: the sidebar may still be unfolding
go = lambda title: f"key {mod}-j\nwait 600\ntype {title}\nwait 600\nkey enter\nwait 1400\n"
def case(name): return name in cases if cases else name != "speed"
COUNT = int(os.environ.get("NOTES", "320"))

if case("palette"):
    for look in ("light", "dark"):
        v = vault(f"palette-{look}", notes(24))
        before = tree(v)
        page = next(k for k in before if k.startswith("pages/"))[6:-3]
        after = run(v, go(page) + f"key {mod}-p\nwait 700\nshot palette-{look}\ntype tab\nwait 500\nshot palette-typed-{look}\nkey escape\nwait 400\n"
                    f"key {mod}-p\nwait 500\ntype dark\nwait 300\nkey enter\nwait 900\nshot palette-ran-{look}\nkey {mod}-p\nwait 600\nshot palette-recent-{look}\nkey escape\nwait 300", look)
        check(f"the palette changes no file ({look})", changed(before, after), [])
if case("graph"):
    for look in ("light", "dark"):
        # (the newest file is the first row of its folder)
        v = vault(f"graph-{look}", notes(COUNT))
        before = tree(v)
        topic = max((k for k in before if k.startswith("topics/")), key=lambda k: sum(k[7:-3].encode() in t for t in before.values()))[7:-3]
        os.utime(v / f"topics/{topic}.md")
        after = run(v, f"key {mod}-g\nwait 2600\nshot graph-{look}\nmove 730 440\nwait 500\nwheel 730 440 -300\nwait 300\nwheel 730 440 -300\nwait 500\nshot graph-near-{look}\n"
                    f"anchor graph-fit\nwait 400\nclick 400 118\nwait 200\ntype review\nwait 500\nshot graph-search-{look}\nkey enter\nwait 600\nshot graph-found-{look}\nkey escape\nwait 300\nanchor graph-fit\nwait 400\nmove 1100 200\nwait 200\n"
                    f"move 730 440\nwait 200\n" + go(topic) + f"key {mod}-p\nwait 400\ntype graph of this\nwait 300\nkey enter\nwait 1600\nshot graph-local-{look}", look)
        check(f"the graph changes no file ({look})", changed(before, after), [])
MARKED = """# Garden plan

The seeds are ==ordered from the usual place== and should be here by Friday. %%ask about the invoice%%
Mending the fence can wait. ^fence-1

%%
Not for the others:

- the price they gave us
%%

## Beds

- Turn the soil in the ==north bed== first
- Leave the ferns alone ^ferns

See [[Garden plan#^ferns|the ferns]] and `==not this==`, a == b.
"""

if case("marks"):
    # (a page to start on, so that the sidebar is open to it)
    today = {f"dailynotes/{datetime.date.today():%Y-%m/%Y-%m-%d}.md": f"# {datetime.date.today()}\n"}
    long = MARKED + "".join(f"\nParagraph {i} of what was said about the garden that day.\n" for i in range(60)) + "\nThe very last word on it. ^last\n"
    for look in ("light", "dark"):
        v = vault(f"marks-{look}", {**today, "pages/Garden plan.md": long, "pages/Links.md": "# Links\n\n[[Garden plan#^last]] is where it ends.\n"})
        before = tree(v)
        after = run(v, go("Garden plan") + f"shot marks-{look}\n" + go("Links") + f"clicktext Garden plan#^last\nwait 1500\nshot marks-block-{look}", look)
        check(f"drawing the marks and following a block's link changes no file ({look})", changed(before, after), [])
    v = vault("marks-typed", {**today, "pages/Garden plan.md": MARKED})
    after = run(v, go("Garden plan") + "clicktext Not for the others\nwait 300\nkey end\ntype  Paid.\nwait 2500")
    check("a marked line is edited as plain text", after["pages/Garden plan.md"].decode(), MARKED.replace("the others:", "the others: Paid."))

if case("files"):
    office = {f"attachments/{n}": b"made up " * k for n, k in [("2026-01-05-Plan.docx", 3000), ("2026-01-05-Costs.xlsx", 900), ("2026-01-06-Kick-off.pptx", 52000), ("2026-01-07-Survey.pdf", 14000), ("2026-01-08-Letter.docx", 700)]}
    for look in ("light", "dark"):
        v = vault(f"files-{look}", {**notes(24), **office, "pages/Outline.docx": b"made up"})
        before = tree(v)
        after = run(v, f"row attachments\nwait 1500\nshot files-{look}\nmove 600 180\nwait 200\nclick 600 180\nwait 500\nrow pages\nwait 1500\nshot files-under-{look}\nclick 360 800\nwait 600\nshot files-open-{look}", look)
        check(f"listing and opening the other files changes none ({look})", changed(before, after), [])
        check("one was opened in its own app", "open outside: " in (v.parent / "log").read_text(errors="replace"), True)
if case("speed"):
    # `NOTES=2000 CASES=speed`: the frames of a drag and of the pointer crossing nodes, then 4 s with nothing done
    v = vault("speed", notes(COUNT))
    before = tree(v)
    after = run(v, f"key {mod}-g\nwait {4000 + COUNT}\nshot graph-{COUNT}\ndown 340 700\nbench 40 dragby 4 -2\nup 500 620\nwait 300\nbench 40 move 700 400 ; move 760 460 ; move 800 500\nbench 20 wheel 730 440 -30\nshot graph-{COUNT}-near\nmove 1100 60\nwait 6000")
    print("\n".join(l for l in (v.parent / "log").read_text(errors="replace").splitlines() if "bench" in l))
    if cpu: print(f"idle: {min(b[1] - a[1] for a in cpu for b in cpu if 3.9 < b[0] - a[0] < 4.2):.2f} s of processor in 4 s")
    check("nor does all that change a file", changed(before, after), [])
if case("loose"):
    # Where a topic is named without a link: listed when asked for, one place linked after it was shown.
    note = "# Allotment\n\nThe garden plan can wait: garden plan or not, it rains.\n\n## About the garden plan\n\nDig the south bed first.\n\n- Ask Kim for the garden plan\n    - before the frost\n"
    files = {"topics/Garden plan.md": "", "pages/Allotment.md": note, "pages/Shed.md": "# Shed\n\nPaint it, says the Garden Plan.\n",
             **{f"dailynotes/2026-01/2026-01-{d:02}.md": t for d, t in [(5, "# 2026-01-05\n\n## [[Garden plan]]\n\nSeeds are here.\n"), (6, "# 2026-01-06\n\nWalked by with the garden plan in hand.\n"), (7, "# 2026-01-07\n\nSee [[Garden plan]] for the rest.\n")]}}
    for look in ("light", "dark"):
        v = vault(f"loose-{look}", files)
        before = tree(v)
        opened = go("Garden plan") + "anchor topic-loose\nwait 1500\n"
        ask = "anchor topic-link Allotment 5\nwait 900\n"
        check(f"places named without a link are listed, and one asked about: nothing changed ({look})",
              changed(before, run(v, opened + f"shot unlinked-{look}\n{ask}shot unlinked-preview-{look}\nkey escape\nwait 500", look)), [])
        after = run(v, opened + ask + f"anchor link-yes\nwait 1500\nshot unlinked-linked-{look}", look)
        check(f"one linked: its line and no other ({look})", (changed(before, after), after["pages/Allotment.md"].decode()), (["pages/Allotment.md"], note.replace("the garden plan\n\nDig", "the [[Garden plan|garden plan]]\n\nDig")))
        (v / "pages/Allotment.md").write_text(note)
        # (the button of the message at the bottom right)
        check(f"and taken back with Undo ({look})", changed(before, run(v, opened + ask + "anchor link-yes\nwait 1200\nclick 1115 768\nwait 1500", look)), [])
print("all good")

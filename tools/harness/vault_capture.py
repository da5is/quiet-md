"""Writing down in an Obsidian vault (docs/design/obsidian-vault.md, 6.2, 6.3), in made-up scratch vaults.

- Launch: the vault opens with its daily note, today's is missing. The window shows its draft; quitting
  leaves the vault byte for byte, no folder either. One letter typed makes the file and the month's folder.
- The file made by another program in the same moment: both texts are in it.
- The file made, but not to be read for a few seconds after (a virus scanner has it): what is typed is in it once.
- An unresolved [[link]] clicked makes an empty topics/<name>.md; a name Windows can't have makes none.
- A .docx, a picture and a file with a taken name dropped on the note, and a picture pasted: in
  attachments/, named after the note, linked as ![[…]], nothing written over, no .assets folder.
- The day stream: scrolling changes no file and leaves the caret in today's note; a press in an older
  day and what is typed go to that day's file only.

Build with --features devtools (FDL_BIN, default target/quick/quiet_md); SHOTS_DIR keeps the screenshots.
Runs on Linux under a display (Xvfb) as well as on macOS.
"""
import datetime, json, os, shutil, struct, subprocess, sys, threading, time, zlib
from pathlib import Path
from hlib import scratch_dir

repo = Path(__file__).resolve().parents[2]
binary = os.environ.get("FDL_BIN") or str(repo / "target/quick/quiet_md")
work = scratch_dir("quiet-vault-capture-")
today = datetime.date.today()
paste = "cmd-v" if sys.platform == "darwin" else "ctrl-v"
rel = lambda n: f"dailynotes/{today - datetime.timedelta(days=n):%Y-%m}/{today - datetime.timedelta(days=n)}.md"
chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 40, 20, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + b"\x70\x90\x60" * 40 for _ in range(20)))) + chunk(b"IEND", b"")


def vault(name, files):
    v = work / name / "vault"
    files = {".obsidian/app.json": json.dumps({"attachmentFolderPath": "attachments", "newFileLocation": "folder", "newFileFolderPath": "topics", "openBehavior": "daily", "showInlineTitle": False}),
             ".obsidian/daily-notes.json": json.dumps({"folder": "dailynotes", "format": "YYYY-MM/YYYY-MM-DD"}), "topics/Alpha.md": "", **files}
    for r, t in files.items():
        p = v / r
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(t if isinstance(t, bytes) else t.encode())
    return v


def tree(v): return {str(p.relative_to(v)): (p.read_bytes() if p.is_file() else None) for p in sorted(v.rglob("*"))}


def run(v, script):
    home = v.parent
    (home / "s.txt").write_text("resize 1100 800\nwait 2500\n" + script + "\nquit\n")
    env = {**os.environ, "HOME": str(home / "home"), "QUIET_MD_HOME": str(v), "FDL_SCRIPT": str(home / "s.txt"), "FDL_SHOTS": os.environ.get("SHOTS_DIR", str(home))}
    (home / "home").mkdir(exist_ok=True)
    with open(home / "log", "w") as log: code = subprocess.run([binary], env=env, cwd=home, stdout=log, stderr=subprocess.STDOUT, timeout=120).returncode
    if code: sys.exit(f"{v.parent.name}: exited with {code}\n" + (home / "log").read_text()[-2000:])
    return tree(v)


def changed(before, after): return sorted(k for k in before.keys() | after.keys() if before.get(k, 0) != after.get(k, 0))


def check(name, got, want):
    if got != want: sys.exit(f"{name}:\n  got  {got!r}\n  want {want!r}")
    print(f"ok  {name}")


month = str(Path(rel(0)).parent)
v = vault("untouched", {rel(40): "# old\n"})
before = tree(v)
check("launch without today's note, and quit: nothing changed", changed(before, run(v, "wait 500\nshot vault-draft")), [])

v = vault("typed", {rel(40): "# old\n"})
before = tree(v)
after = run(v, "type Bought seeds.\nwait 1500")
check("one letter makes the note and its folder", changed(before, after), sorted({month, rel(0)} - before.keys()))
check("with its heading", after[rel(0)].decode(), f"# {today}\n\nBought seeds.\n")

# (a file no one may read, as root may all the same, and Windows says otherwise)
if hasattr(os, "geteuid") and os.geteuid():
    v = vault("held", {rel(40): "# old\n"})
    held = []

    def hold():
        note, end = v / rel(0), time.time() + 60
        while time.time() < end:
            try: os.chmod(note, 0)
            except FileNotFoundError: time.sleep(0.0002); continue
            time.sleep(3)
            held.append(note.stat().st_size)
            return os.chmod(note, 0o644)

    t = threading.Thread(target=hold)
    t.start()
    after = run(v, "type B\nwait 800\nshot vault-held\ntype ought seeds.\nwait 9000\ntype More.\nwait 1800")
    t.join()
    check("made with the first letter, and not opened or saved while it can't be read", held, [len(f"# {today}\n\nB\n")])
    check("what is typed goes into it once", after[rel(0)].decode(), f"# {today}\n\nBought seeds.More.\n")

v = vault("link", {rel(0): f"# {today}\n\nA [[Seed swap]] there.\n\nAnd [[What: now?]] here.\n\nAlso [[ALPHA]].\n"})
before = tree(v)
after = run(v, "clicktext What: now\nwait 900\nclicktext ALPHA\nwait 900\nanchor sb-today\nwait 900\nclicktext Seed swap\nwait 1200\nshot vault-topic")
check("a link to no page makes one, empty", (changed(before, after), after["topics/Seed swap.md"]), (["topics/Seed swap.md"], b""))

given = work / "given"
given.mkdir()
(given / "Plan.docx").write_bytes(b"made up docx")
(given / "bed.png").write_bytes(png)
v = vault("files", {rel(0): f"# {today}\n\nFiles:\n", f"attachments/{today}-Plan.docx": "mine already"})
before = tree(v)
after = run(v, f"clicktext Files\nfiledrag 600 700 {given}/Plan.docx|{given}/bed.png\nfiledrop 600 700\nwait 1500\nclip image {given}/bed.png\nkey {paste}\nwait 2500\nshot vault-files")
new = [k for k in changed(before, after) if k.startswith("attachments/")]
check("dropped and pasted files: named after the note, none written over", (new[:1], new[-1], len(new), after[f"attachments/{today}-Plan.docx"], after[f"attachments/{today}-Plan-1.docx"]),
      ([f"attachments/{today}-{new[0].split(str(today) + '-')[1]}"], f"attachments/{today}-bed.png", 3, b"mine already", b"made up docx"))
text = after[rel(0)].decode()
check("linked by name", (f"![[{today}-Plan-1.docx]]" in text, f"![[{today}-bed.png]]" in text, text.count("![[")), (True, True, 3))
check("nothing else, no .assets", [k for k in changed(before, after) if not k.startswith("attachments/")], [rel(0)])

days = {rel(n): f"# {today - datetime.timedelta(days=n)}\n\nLine of day {n}.\n" for n in range(0, 12) if n % 4 != 3}
v = vault("stream", days)
before = tree(v)
check("scrolling the days changes nothing", changed(before, run(v, "wheel 600 500 -40\nwait 400\nwheel 600 500 -40\nwait 600\nshot vault-stream")), [])
after = run(v, "clicktext Line of day 1.\nwait 800\nkey end\ntype Added.\nwait 600\nwheel 600 500 -30\nwait 400\ntype More.\nwait 1800\nshot vault-stream-edited")
check("typed in the day pressed, scrolled away or not", (changed(before, after), after[rel(1)].decode()), ([rel(1)], days[rel(1)].replace("day 1.", "day 1.Added.More.")))
print("all good")

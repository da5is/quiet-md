# Using Quiet with an Obsidian vault

For the owner of the vault. The design, with every rule and its reasons, is in [design/obsidian-vault.md](design/obsidian-vault.md).

**Before the first real use:** make a full backup of the vault, and try Quiet on a copy outside OneDrive. Quiet has no version history. None of this has run on Windows with a real vault yet; the [checklist](#checks-by-hand-on-windows-and-onedrive) is for that.

## Opening the vault

Click Add Folder (the folder with a plus, at the top of the sidebar) and choose the vault's folder, the one with `.obsidian` in it. Quiet edits the files where they are; Obsidian can stay in use. Quiet reads `.obsidian` for the daily note's folder and format, where new notes and attachments go, the link style and the Linter's rules, and never writes there.

## What there is

| | What it does | Keys |
|---|---|---|
| Topic page | Under a page's own text: every section whose heading links to it, and every list item that does. Newest daily note first. The topic's own file is not touched | F6 into the list, arrows, Enter edits, Space opens the note |
| Edit in place | Click in a card and type. Only that section is written, in its own note. The heading is locked | Esc leaves the card; Ctrl+Z undoes in it |
| Mentions | Other links to the page. Click opens the note there | |
| Unlinked mentions | Where the page's name stands without a link. "Link…" shows the line before and after, and says when a whole section would come along. One at a time; Undo is in the message that follows | Enter on a row |
| Today | Today's daily note; the file is made with the first letter. Older days go on below and can be written in | Ctrl+Shift+Y; Alt+PageUp and Alt+PageDown for the days around it |
| New topic | Click a `[[link]]` that has no page: an empty file in the vault's folder for new notes | Ctrl+N makes a note there too |
| Attachments | Paste, or drop files on a note, a card or an older day. Copied to the vault's attachment folder as `<note>-<file>`, linked as `![[…]]`. A click opens the file in its own app | |
| Lint | Saves, then tidies the lines you edited, by the Linter plugin's rules. Settings › Editing turns it off. "Lint This Note" in the ⋯ menu does the whole note, after showing the changes | Ctrl+S |
| Graph | All notes, or the ones near this note (Go › Graph of This Note) | Ctrl+G |
| Command palette | Any command by name | Ctrl+P |
| PDF with Backlinks | The page and every section sent to it, from the ⋯ menu's export choices | |

What you type is saved by itself a moment later.

## Where Quiet keeps its own files

All under `%LOCALAPPDATA%\quiet-md\` (paste that in Explorer's address bar), never in the vault. With the portable version they are in `data\quiet-md\` beside the program.

| Folder | Holds |
|---|---|
| `vaults\<id>\` | Pins, order, topic filters and Quiet's Trash for one vault; `vault.json` in it says which. A note deleted in Quiet goes here, not to the vault's `.trash` |
| `recovery\<id>\copies\` | Recovery copies |
| `roots\<id>\conflicts\` | The other version of each conflict not settled yet |
| `last-seen\` | What was last seen of each note, to notice one cut short while Quiet was closed |
| `settings\` | Settings and shortcuts |

The one thing that does appear in the vault: while a note is saved, a file `<note>.md.<letters>.tmp` stands beside it for a moment. It is gone when the save is done. One left by a crash becomes a recovery copy when the vault is next opened, once it is ten minutes old.

This data stays on this computer. Another computer with the same vault has its own pins and Trash.

## When a bar appears

- **"… changed this part too".** You and another program changed the same lines. The page shows yours. *Keep mine* keeps it, *Use …'s* takes the other, *Keep both* puts one after the other. Until you choose, nothing is lost: both are kept.
- **"The file became empty or lost most of its contents elsewhere".** Often a sync halfway through. The page still shows the full text and does not save over the file. Wait a moment: if OneDrive finishes, the bar goes by itself. *Keep mine* writes the full text back. *Use the file* accepts the short one, and the full text goes to a recovery copy first.
- **"This section is no longer in its note"**, on a card. The section was deleted or renamed elsewhere while you typed. Nothing was written. *Copy text* takes what you typed, *Open in its note* shows what is there now, *Dismiss* leaves a recovery copy.
- **"Not saved yet"**, on a card, or "Could not save" at the top of a page. The text is still in the window and the reason is beside it. A card tries again every few seconds, a page with the next letter, Ctrl+S or when you leave it.

## Getting text back

Quiet copies a note's earlier text before a change from outside, a pick on a bar or a command removes some of it. A message says so and shows the copy. All of them: Settings › General › Recovery copies › Open folder. They are plain `.md` files, a long number (the time) before the note's name: sort by date, open one and copy what you need. They go after 90 days, or oldest first over 256 MB, though the newest 50 always stay.

A recovery copy is not made of what you delete yourself: that is what Ctrl+Z is for, while the note is open. After that only OneDrive's own version history has it.

## Known limits

- A section's heading, and the link in a list item, can only be changed in the note itself.
- Quiet reads headings written with `#`. A title underlined with `===` or `---` starts no section.
- A page with text of its own that nothing links to shows no list, so no unlinked mentions either. `quiet mentions "Page"` in a terminal finds them.
- Embedded notes (`![[Note]]`) show as text. The daily note's template is not used.
- When two views of one section both had a save refused and are saved later, a few lines can end up in the file twice, with a conflict bar over them. It is rare; nothing is missing.
- **Updates are the original Quiet's.** Installing one from Settings › About, or going back to the previous version in Settings › Changelog, replaces this copy: the vault features go, and the original keeps its own files and version history inside the vault. Leave automatic updates off (they are off at first).
- Anonymous usage counts and crash reports go to the makers of the original Quiet, without any text or names of yours. Settings › Network & Privacy turns both off.

## Checks by hand on Windows and OneDrive

Use a copy of the vault in OneDrive until all of these pass. `quiet.exe` is in the install folder, `%LOCALAPPDATA%\Programs\quiet.md`.

1. **Before and after everything:** `quiet vault check "C:\path\to\vault"`. It only reads, and lists conflict copies, ambiguous links and notes it could not write back unchanged.
2. **Backlinks agree:** for ten topics, compare `quiet --library "C:\path\to\vault" routes "topics/Name.md"` with Obsidian's backlinks for the same page. Quiet lists sections, items, mentions and embeds apart; together they should name the same notes.
3. **Online-only files stay online:** choose Free up space on a folder of notes, start Quiet, open the vault and scroll. The cloud icons in Explorer must stay. A topic then says how many notes are not downloaded. Opening one downloads that one.
4. **Saving with OneDrive running:** edit a note a few times over some minutes. The text must be right in Obsidian, and right-click › Version history in Explorer must still list the note's older versions.
5. **No `.tmp` files synced:** during that, watch the vault's folder on onedrive.com. No `….tmp` file may appear there, and none may be left in the local folder.
6. **A locked file:** open a note in a program that locks it (or in PowerShell: `$f = [IO.File]::Open("C:\…\Note.md","Open","ReadWrite","None")`), and type in Quiet. It must say it could not save and keep the text. After `$f.Close()`, one more letter saves it.
7. **Obsidian open on the same note:** type in one, then in the other, in different paragraphs, then in the same one. Both edits must be there, or a bar must show.
8. **A rename that only changes case** (`garden` to `Garden`): the file has the new name, links to it follow, and Obsidian and OneDrive show one note, not two.
9. **Drop a `.docx` from Explorer** on a note, on a card nobody is typing in, and on an older day. A line shows where it goes. The file must be in the attachment folder under that note's name.
10. **PDF with Backlinks** of a topic with pictures and tables: every section must be in it.
11. **Quit while typing in a card:** the text must be in the note afterwards.

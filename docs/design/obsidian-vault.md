# Obsidian vault mode: routed sections, topic pages, in-place backlinks

Status: phases 0 to 6 are built. Phase 0: the fixture vault, `VaultProfile`, F2 to F5 and F9 to F11 (section 3.2 says how), and version history removed (3.1). Phase 1: the routing index (section 4), `quiet routes` and `quiet vault check` (6.5); it has not been compared with Obsidian on a copy of the real vault yet (8.3, step 1). Phase 2: topic pages (5.1). Phase 3: their sections edited in place (5.2); not tried on Windows, nor on a copy of the real vault (8.3, step 2). Phase 4: the daily note, new topics, attachments and the day stream (6.2, 6.3); not tried on Windows either. Phase 5: lint (6.4), but for Ctrl+S in a topic card, which still only saves. Phase 6: the graph, the command palette, other files in the list, comments and highlights, unlinked mentions, a topic on paper (6.3, 6.6 to 6.11). The findings come from reading the code at `a57143ce`; those marked **test first** started as a failing test. What Windows alone does (the OneDrive attributes, `ReplaceFileW`) is type-checked and its logic tested on Linux, but has not run on Windows yet.

How to use it, and the checks by hand on Windows: [OBSIDIAN_VAULT.md](../OBSIDIAN_VAULT.md).

All names below are made up. This repository is public: never put real vault content, note titles or attachment names in fixtures, tests, screenshots or commit messages.

## 1. Goal

Open an existing Obsidian vault in place and work the way its owner does: dated notes whose linked headings send each section to a topic, and empty topic files that show those sections. Aggregation is computed. It is never written into a note.

**Out of scope:** version history, which this fork removed (section 3.1), and all theme work: Border, Style Settings, card layouts, folder colours. Quiet keeps its current look.

## 2. How the editor works today

| Part | Where | What it does |
|---|---|---|
| File model | `store.rs`, `shown.rs`, `doc_kind.rs` (core) | A top-level folder is a `Store`. Notes are real files, titled by file name. Metadata and trash go in `<folder>/.quiet/` (a vault's: 3.2) |
| Parser | `paste.rs` `markdown_to_blocks_with_lines`, `markdown.rs` `parse_file` | Text to a block tree, plus the source lines of each **top-level** block. Fenced code is a block, so `#` inside it is never a heading. `[[x]]` becomes a link mark `quiet-wiki:x` |
| Writer | `markdown.rs` `write_file_with`, `preserve` | Untouched blocks keep their exact source lines; only edited blocks are written again. `compat_obsidian.rs` tests this byte for byte |
| Link resolution | `markdown.rs:1370` `resolve_wiki`, `:1462` `link_files` | Looks up by file name across the vault, shortest path first. A click on an ambiguous name already asks (`Confirm::ChooseLink`) |
| Link index | `model.rs` `Document::doc_links`, cached in `Store::parsed` | One entry per (target, block). **`@` mentions only** |
| Backlinks | `app.rs:2368` `sync_links`, `editor/links.rs:418` `refs_list` | A list of linking lines at the end of the page. A click opens the source; no editing there. A vault's pages have 5.1 instead |
| Editing another page in place | `editor/linked.rs`, `editor/embed.rs` | A whole second `Editor` on the same live document, mirrored to every window showing it |
| Save | `app.rs:1940` `schedule_save`, `store/save_job.rs`, `store.rs:3771` `save_editor_since` | 500 ms after an edit: read the file again, three-way merge if it changed, write a temporary file, rename it over the original; a text that would be lost is copied first (3.1) |
| Outside changes | `disk_watch.rs`, `disk_poll.rs` | The Windows folder watcher says when to look again |

Most of the hard parts exist: in-place saves that keep untouched lines, merging with outside changes, link rewriting on rename, and shared live documents. Missing are the routing index, a view of one section, and vault settings.

## 3. Findings to fix before a real vault is opened

| # | Finding | Effect on the vault | Fix |
|---|---|---|---|
| F1 | `Document::doc_links` (`model.rs:1325`) skips every block without an inline object, so `[[links]]` are not in the backlink index | Every topic page would look empty | The new index, section 4 |
| F2 | Opening a folder creates `.quiet/` in it: metadata, trash and version history. Its `.gitignore` does not stop OneDrive | Quiet's files, including copies of notes, are synced | Remove history (3.1); keep metadata and trash in local app data in vault mode (D1) |
| F3 | `linked.rs:68` saves through `save_editor`, which counts as non-interactive. On a conflict with another program, `store.rs:3810` clears the conflict regions | An in-place edit that conflicts with Obsidian or OneDrive wins silently; the other text is only in history, and with history gone it would be lost. **Test first** | Save through `save_editor_since`, always write a conflict record, and show the conflict bar |
| F4 | `vfs.rs:201` `is_dataless` is always false on Windows | Listing the vault reads, and so downloads, every online-only OneDrive file | Check `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`; index such files after they are downloaded |
| F5 | `scan_names` looks in hidden folders when the visible ones have no match, and `INTERNAL_FOLDERS` (`markdown.rs:1453`) lacks `.github` | An unresolved `[[SKILL]]` could open a file in `.github`. **Test first** | Exclude `.github` in both passes |
| F6 | `editor/file.rs:1000` `import_files` returns at once in a Markdown page | Dropping a docx, xlsx or pptx does nothing | Attachment import, section 6.3 |
| F7 | New pictures go beside their page by default (`doc_assets.rs` `assets_dir_for`); the vault's folder is used only for files staged in `.assets/` | Pasted images land in `<note>.assets/`, not `attachments/`. **Test first** | Vault mode always uses `attachmentFolderPath` |
| F8 | A click on an unresolved `[[link]]` shows an error (`local_files.rs`) | No new topic is made | Create it in the configured folder, section 6.2 |
| F9 | `save_editor_since` reads the file again, but another program can still write between that read and the rename | A small window for a lost update | Compare the file once more just before the swap; if it changed, merge again. On Windows, swap with `ReplaceFileW` and a backup name, then compare the backup with what was expected: a late write is caught and becomes a conflict record. The backup is deleted after the check. Its name ends in `.tmp`, which OneDrive is documented not to sync (check on Windows) |
| F10 | `Store::refresh_external` refuses an emptied file for every kind but Markdown, and takes in a cut-short one. Its comment names version history as the protection | A `.md` caught half-synced replaces what the editor shows, and the next save keeps it that way. With history gone nothing brings the text back. **Test first** | The shrink guard below |
| F11 | `Store::write_doc` turns any read error into "no file" (`read_to_string(…).ok()`), and `front_matter_of` turns one into empty text | When a save has no loaded text to compare with, a locked or unavailable file could be written whole, losing its original spelling or front matter. **Test first** | Only "not found" counts as absent; any other error stops the write |

**Shrink guard (F10).** An outside change that empties a note, or removes more than 75% of a note of 20 blocks or more, is not taken in at once. The editor keeps its text and looks again shortly. If the file stays that way, a bar offers "Use the file" or "Keep mine", and the previous text goes to a recovery copy first. The same check runs before a merge. The thresholds are outl's; they are a starting point.

`docs/compat/obsidian.md` lists the smaller syntax gaps.

### 3.1 Removing version history

Done, for every library, not only vaults.

**Gone:** the history drawer and in-page preview, change highlighting, the folder history page, their menu items and settings; the `quiet` commands `history`, `restore`, `log`, `show`, `diff`, `blame`, `revert`, `sync history` and `sync restore`, with their operations in `run`, `batch`, `call` and MCP (they answer with the error `removed`); every write of a snapshot or history object, and in core `versions.rs`, `objects.rs`, `history_ops.rs`, `file_diff.rs` and `changes.rs`.

This section first said the last three would stay because cloud sync is built on them. It isn't: sync keeps its own objects through `object_model.rs` and `remote/cloud/`, and used `objects.rs` only to put aside the text it was about to replace. With that moved to recovery copies nothing used them, so they were deleted rather than left switched off.

**Stays:** `object_model.rs`, `git_export.rs`, `mirror.rs` and `remote/cloud/history.rs`: `quiet export --git` and the Git mirror work from the commits the cloud keeps. The service still keeps older versions of synced files; Cloud storage shows their size and clears them, and can bring back a deleted file. Undo in the editor, undo of file operations (rename, move, delete), the trash, and conflict records are not version history and stay too.

An existing `.quiet/history/`, `.quiet/history-trash/` or `.quiet/objects/` is never read, added to, changed or deleted. Old settings files still load; `history_limit` and `local_history` are ignored. The search for unused pictures no longer counts what only an old snapshot shows as in use; it does count recovery copies.

History was the safety net in a few places. Each has a replacement:

| Relied on history for | Replacement |
|---|---|
| The other side of a conflict (F3) | A conflict record in local app data (`conflict_record.rs`, already separate from history), kept until it is settled. It stays when the save that made it fails, unless the file is seen to hold that text still, and it follows its page when the page is renamed or moved |
| What a pick on a conflict replaces | A recovery copy of the file's text ("Use theirs", "Keep both"), or of the other side ("Keep mine", which drops the record). The pick is written only over what was read; if the file changed meanwhile, nothing is written and the record stays |
| A write landing during a save (F9) | One look at the file for the merge and the write, then the `ReplaceFileW` backup check. A backup left by a crash becomes a recovery copy when the vault is next opened, also when its note is gone by then (once the file is ten minutes old: a sync's write may be on its way) |
| A note emptied or cut short by a sync (F10) | The shrink guard and a recovery copy |
| A smaller loss: a section or a few paragraphs gone outside | Taken in or merged as before, with a recovery copy of the text that lost them. In a run of outside edits (3.2) the first copy stands for the small losses that follow |
| An older version put back by a sync over Quiet's last save | A recovery copy of that save, made only when it is replaced, whether the note is open, being edited or closed |
| Edits given up with "reload from disk" (`keep_unsaved`) | A recovery copy in local app data, in the existing `recovery/` folder |
| Leaving a page (`forget_loaded`) | What was last saved of it is in `last-seen/`, and becomes a recovery copy if something older is there at the next opening, which then says so. Whiteboards are kept the same way, and data tables as they are left: another page opened, the tab or window closed, the app quit (`table_left`, called by `forget_loaded`; `table_opened`) |
| A save by the command line or an agent | A recovery copy of the text when any of it is taken out; the command prints where |
| Links rewritten by a move, a page back from the trash, a title typed in the sidebar | Only the links or the title change, and only over what was read; undo of the move writes them back |
| Properties written from a folder's table | Only those lines change; the table's own undo |
| Converting to Markdown or back | The old file goes to the trash. A write by another program meanwhile is converted too, or a recovery copy; a file it makes under the old name stays |
| A page edited inside another when the app quits or the window or tab closes | Saved at once, not after its 800 ms. Refused, it is a recovery copy; if that fails too, the app or window stays open and says why |
| A cloud sync that takes text away with no conflict | A recovery copy of what was here, also when it was saved a moment ago and never synced, and when the other device removed the file (unless its text is elsewhere in the library: moved, or in the trash). A file is written over or removed only as it was read: saved while the other version was on its way, it is looked at again and merged. One that cannot be read is left, with what it was last synced as, for the next round (`State::left`), and named |
| Both sides of a cloud conflict | A conflict record, always. "The later write wins" is gone: it relied on history for the side that lost |
| Taking back a lint or a link rewrite | Diff first, then one undo step. After the app closes, only OneDrive's own version history can bring the old text back |

### 3.2 What phase 0 built

- **Quiet's own files (F2, D1).** `library_paths::quiet_dir` is the one place that says where they are: `<library>/.quiet/`, or for a library in a vault `<app data>/quiet-md/vaults/<id>/`, the pictures waiting in `.assets/` with them. `place`, `source_in` and `name_in` take a path as a page writes it there and back. The folder is found again when the vault is renamed, by Quiet or by hand (`vault.json`: its path, and which folder on the disk). A folder is taken only when `vault.json` names this path, by any spelling or through a link, and the folder on the disk is not seen to be another one; so a new vault where a renamed one was gets a folder of its own. A vault folder deleted and made again at the same path counts as new too: what Quiet knew of the old one stays on the disk but is not shown. A `.quiet/` the vault already has is copied once, on the first opening, without its history, and never read, changed or removed afterwards. What a folder is gets decided when it is opened, so one that becomes a vault while it is open changes over the next time. A page goes to the trash and back between two disks (`store/across.rs`, `move_entry`): copied, put in place whole, then removed.
- **Conflicts (F3).** Every save that meets a change to the same blocks writes a conflict record, whoever changed the file and whoever saves; before, a change by a program Quiet does not know was dropped when the save did not say it was a window's. The record is written before the file is: no record, no write. A page edited inside another one shows the bars and settles them there.
- **Online-only files (F4).** `vfs::is_dataless` reads the attributes from the folder's listing, not from the file.
- **A write during a save (F9).** `disk::write_over` replaces a file only when it still is what was read; the save is merged again otherwise. On Windows the replaced file is kept by `ReplaceFileW` and compared; if it differs it becomes a conflict record of the whole file, and only then does the backup go. All three paths are given as `\\?\…`, as the backup's name is 41 characters longer than the note's and OneDrive's folders are deep; where the system still finds one too long the file is renamed over. Of its failures the one that has moved the note away (1177) is put right by moving it back, tried for a second; if that fails too, the error names the backup (`vfs::put_back`). Elsewhere the moment between the last look and the rename is left. Link rewrites, property edits, conversions and every write of a cloud or GitHub sync go the same way (`Folder::write_over`); what a sync finds it replaced in that moment is a conflict record, or for GitHub a conflict copy beside the file.
- **The shrink guard (F10).** `store/guard.rs`. A file held back is looked at for 3 seconds before the bar comes up. The app also keeps what it last saw of each page (one copy a page, up to 16 MB, the 2,000 pages seen last) and whether that was Quiet's own save, so a page cut down while it was closed opens as it was, with the bar. The command line does not hold back what it reads, only what it would merge; reading leaves what was last seen as it was, and a write over a file that changed unseen copies it first. Taking in an emptied file once is for that text over that page only: the guard asks again after any other text. "Keep mine" copies pasted pictures into the vault with the text.
- **What the guard lets through.** `Store::keep_replaced_text` compares line by line: a line that is gone, not moved or reworded, makes a recovery copy of the whole earlier text. The same text is not copied twice within a day. A page open here and typed in elsewhere loses a few characters with every autosave: after a copy, losses of up to 5 lines and 200 characters in the next five minutes make no other. A larger loss always does, and so does Quiet's own last save; the run ends when the page is closed, and a tool's runs are not counted.
- **A page that cannot follow its file.** A file that stays unreadable for 6 seconds (locked, no permission) is said once; the page goes on showing what it held and looks again (`disk_poll::Unfollowed`).
- **Unreadable is not absent (F11).** `disk::text_if_there`, for a page's save, its front matter, its comments, the metadata files, and the library's marker (an unreadable one was taken for a new library's).
- **Recovery copies** are in `<app data>/quiet-md/recovery/<folder key>/copies/`, named by time and note, and go after 90 days, or oldest first when a folder's take more than 256 MB; the newest 50 stay whatever their size (`recovery.rs`). The folder key is remembered by the library's own id (`<app data>/quiet-md/folder-keys/`), so a folder removed from the sidebar and added again, or moved in between, has its copies, conflict records and last-seen pages; a copy of the folder is another one. Pictures only a copy or a conflict record shows count as in use. Settings › General › Recovery copies opens the folder, and a toast names each copy made of a text that was lost or replaced by a pick, or of Quiet's own last save when another version took its place, with a button that shows it: after an opening (big pages and embedded ones too), a save or an outside change. Copies nothing told of before the app quit are told of the next time (`untold.json`). A page that could not be saved on quitting is left there too for a vault, dated when it is found, and said once: elsewhere it comes back as a new page, which in a vault would be a file nobody made.

Corrections to the findings: F5's second pass was the only one that went into `.github/` (the first skips every hidden folder), and `.trash/` was excluded already. In F3 the loss was not limited to `linked.rs`: any `save_editor` without a time did it.

## 4. Routing index

### 4.1 Rules

1. A **scope** starts at a top-level heading and ends at the next top-level heading of the same or a higher level, or at the end of the file. A deeper heading does not end it. Headings inside quotes, callouts and code do not count.
2. Every link in a heading routes that heading's whole scope to its own target. `## [[A]] - [[B]]` gives two independent routes with no parent or child.
3. A linked H1 follows the same rule. It therefore covers the whole page unless a second H1 ends it.
4. A link in a list item's own text routes the item and its nested children.
5. Any other link is a **mention**, including links in body text, table cells and front matter. Mentions are listed separately and never bring in a section.
6. `![[file]]` is an embed and does not route. Links inside code, `%% comments %%` and HTML comments are ignored.
7. The target is what comes before `#` and `|`. The alias is display only. `#Heading` and `#^id` are kept so a click can scroll there.
8. Within one source, a scope already inside another scope routed to the same target is dropped, so nothing shows twice. Mentions inside it are dropped too.
9. A page's links to itself are ignored.

### 4.1.1 How the rough edges are read

Routes come from the page as Quiet's parser reads it, so the index and the editor cannot disagree. Where Obsidian reads a line differently, that is said here.

| Case | What it does | Why |
|---|---|---|
| A linked heading in a quote or callout | Mention | Rule 1. A list item in a quote still routes itself |
| A linked heading written as an item (`- # [[A]]`) | Routes the item | It is the item's own text (rule 4), and no top-level heading |
| A linked heading indented under an item | Mention | It is not top-level |
| Setext headings (`Title` over `===` or `---`) | Mention; ends no section | Quiet reads them as a paragraph. Obsidian reads a heading, so such a note should use `#` |
| Two headings with the same text | Two scopes | `ScopeKey` tells them apart by number and content |
| A link in a paragraph under a list item, or on the item's next line | Mention | The item's own text is its first line. Obsidian joins the next line to it, but the parser keeps lines apart, as everywhere in Quiet |
| Numbered items and tasks, open or done | Route as any item | They are list items |
| `[[A\|alias]]` | Target `A`; the alias is kept for display | Rule 7 |
| `[[A#Heading]]`, `[[A#^block]]` | Routes to the page `A`; the anchor is kept | Rule 7 |
| `[[#Heading]]`, `[[This page]]` | Ignored | Rule 9 |
| `[text](Note.md)` | As `[[Note]]`: a path from the page's folder first, then as Obsidian finds it. Without an extension or a folder it is not read as a link to a file, as on a click | Obsidian's backlinks count them |
| `![[A]]` | Listed apart, as "shown in"; routes nothing and is no mention | Rule 6. Obsidian counts it as a backlink |
| `![](picture.png)` | Not listed | A picture, not a link |
| Front matter | Every `[[…]]` in a value is a mention; lines that are YAML comments are not read. Obsidian counts only a value that is a link and nothing else | Rule 5, and showing is safer |
| Table cells | One mention per row | Rule 5 |
| `%% comment %%` | One that starts a paragraph runs to the next `%%`, over blank lines, headings and lists. One further in a line, and `<!--`, runs over the lines right under it. A heading inside a comment starts and ends no section | As Obsidian hides them |
| A comment that never closes | Hides nothing | `5%% more` must not hide the rest of a note |
| Code, inline or fenced, closed or not | Never routes, never opens or closes a comment, never ends a section | Mermaid's own comments start with `%%` |

### 4.2 Data

```rust
// crates/core/src/sections.rs: formats layer, a pure function of the parsed page
pub enum Role { Heading { level: u8 }, Item, Mention, Embed }
pub enum Part { Section, Item, Block, Props }
/// Finds a scope again after the page changed.
pub struct ScopeKey { part: Part, text: String, nth: u32, of: u32, crumbs: Vec<String>, hash: u64 }
/// Where the scope is in the page as it was read; `blocks(doc)` gives them.
pub struct Place { up: Vec<u32>, from: u32, to: u32 }
pub struct Route { target: String, anchor: String, alias: Option<String>, path: bool, role: Role, scope: ScopeKey, at: Place, lines: (u32, u32) }
pub enum Found { One(Place), Missing, NotUnique }
pub fn routes(doc: &Document) -> Vec<Route>;
pub fn find(doc: &Document, key: &ScopeKey) -> Found;

// crates/core/src/link_index.rs: library layer
pub enum Resolved { One(String), Ambiguous(Vec<String>), Missing }
pub struct Card { source: String, date: Option<Day>, route: Route, ambiguous: Vec<String>, chosen: Vec<String>, with: Vec<String> }
pub struct Topic { routed: Vec<Card>, mentions: Vec<Card>, embeds: Vec<Card> }

// crates/core/src/store/vault_links.rs: what the app and the CLI ask
pub struct PageLinks { vault: PathBuf, path: String, day: Option<Day>, topic: Topic, out: Vec<(Route, Resolved)>, ids: HashMap<String, String>, unread: usize, whole: bool }
impl Store {
    pub fn topic(&mut self, id: &str) -> Option<PageLinks>;       // None: no page of a vault
    pub fn links_out(&mut self, id: &str) -> Vec<(Route, Resolved)>;
    pub fn links_job(&self, id: &str) -> Option<LinksJob>;        // `topic`, to run on another thread
}

// crates/core/src/store/topics.rs: a topic page's own data, and its sections
impl Store {
    pub fn topic_view(&self, id: &str) -> View;                   // and set_topic_view
    pub fn choose_link(&self, source: &str, target: &str, to: Option<&str>) -> Result<()>;
    pub fn sections_job(&self, wants: Vec<Want>) -> SectionsJob;  // pages read, sections cut out
}

// crates/core/src/topic_list.rs: order, groups, filters, the year shown, folds; pure functions
pub fn layout(cards: &[Card], view: &View, …) -> Layout;
pub fn keeps(filters: &[Filter], card: &Card, text: &str) -> bool;
pub fn fold(blocks: &mut Vec<Block>, opened: &HashSet<u64>) -> Vec<More>;
```

- `Store::parsed` keeps each page's routes with its existing time and size stamp, for pages in a vault only (`PARSED_CACHE` 15). Only changed files are read again. The index itself is made from them in memory, when first asked.
- `topic` is as of the last `list`, but takes in what this library saved, renamed or removed since. The vault's file names are looked at by `list`, off the window's thread.
- **Asked on another thread.** `links_job` takes what the library has read (1 ms for 5,000 notes) and shares the index, which stays with the library. A job made before the state the index is at answers from the newer one and never puts it back.
- **Finding a scope again.** The same words under the same headings, once then and once now, are that scope whatever it holds. Among several, it is the one whose content did not change; if several are the same in that too, the one with its number, when none came or went. Under other headings it is accepted only with its content unchanged. Anything else is `Missing` or `NotUnique`.
- Resolution is a separate step (`settle`), because adding or renaming a file can change what an unchanged link means. Only links asking for a name that came or went are looked at again. A fuzz test compares every table with an index made afresh.
- **What a name means** agrees with a click. A bare name means every file of that name, one beside the page too. With a folder in it, every file whose path ends so; of several, the one that is that path from the vault's top, unless another lies beside the page. A name only a folder starting with `.` has is taken from there. A page's front matter `aliases` are not names: Obsidian does not follow `[[alias]]` either, though a click in Quiet does. `quiet vault check` lists such a link as having no file.
- **An ambiguous link is not routed by a guess.** It appears under each candidate, marked ambiguous, until one is chosen. The choice holds for that name in that page, is kept in app data by the pages' ids (`topics.json`, beside Quiet's other files about the vault), and gives way when the page chosen no longer has the name. Every reader of the index follows it, `quiet routes` too. Writing the longer path into the note is a separate, previewed edit. An ambiguous scope never hides a sure one inside it.
- `with` holds the other pages linked from inside the same scope, for grouping. Not the topics of headings above it: `crumbs` has those.
- The order is newest daily note first, then other pages by path, each page's scopes in its own order.
- A note still online only is a file links can mean, but what it says is unknown until it is downloaded. `unread` counts them.
- The vault is the nearest folder with `.obsidian/`. `.obsidian/`, `.github/` and `.trash/` are never indexed, searched or resolved into. Only the notes the library lists are sources: with just a folder of the vault open, only that folder's.

### 4.3 Conflict copies

OneDrive names a conflict copy `Note-COMPUTER.md`. It is flagged and left out of topic pages and the day stream, so its sections do not appear twice. It stays in the file list, and a link to it by name still works. What is left out is said: over the note it is a copy of, and over that day in the stream, a line names the copy with a button that opens it (`PageLinks::copies`, `LinksJob::copies`), and a topic that something in a copy links to ends with the same (`Topic::left_out`). Under today's draft, which has no file yet, the days say it too.

The name alone proves nothing: `Plan-B.md` and `Setup-LAPTOP.md` are ordinary names. A note is a **candidate** when the note before the `-` is in the same folder and what follows is this computer's name, or 3 to 15 capitals, digits and hyphens with a letter among them; OneDrive's own number (`-2`) may follow. A candidate is a copy when one of these holds:

1. The name is one Windows makes up: `DESKTOP-` or `LAPTOP-` and seven letters or digits.
2. The other is a daily note, and at least half of the candidate's lines are in it.
3. The computer is this one, or one that 1 or 2 found elsewhere in the vault, and at least half of the lines are in the other.
4. All of its lines, five or more, are in the other, so leaving it out hides nothing.

Any other candidate is shown as an ordinary note, and `quiet vault check` lists it as "maybe a copy". What this misses: a copy from a computer with an unusual name (lower case, spaces) that is not this one, and a copy whose text has drifted far. Both are shown twice rather than hidden.

### 4.4 Cost

5,000 made-up notes, 4,600 of them with 20 links each, `quick` profile, on a two-core Linux machine: reading them all 0.9 s, once; making the index 0.18 s, once a launch; asking for a topic 5 ms, also after one note was saved. (`five_thousand_notes_are_indexed` prints these.)

## 5. Topic pages and in-place editing

### 5.1 The pane

It replaces the linking-lines list, for vault pages only (`src/editor/topic.rs`). It is made of rows of the page's own list that come after the page's text (`render::Item::Topic`), so it scrolls with the page and only what is near the view is read and drawn. It is no part of the document and cannot be saved into it: an empty topic file stays at zero bytes.

- **Tabs.** Backlinks (what is sent here), Links (the page's own `[[links]]`, from the index; a name several notes have asks which on a click), and Subdocuments where there are any. The first one with something in it shows. The pane folds to this line, which keeps the counts; the fold is remembered.
- **Cards.** One per (source, scope). Those of one source stay together in document order, under its name and day, and fold with a count. The day comes from the daily-note path pattern, never from the file's modified time.
- **Order.** Newest day first, then pages with no day by path; or by strength: headings before list items, then by how many other topics the section names, then the newest. A source goes by its best card. (Roam Backlinks' own formula has not been read.)
- **Groups.** By note, or by another topic the sections name: at most 8 headings, the last one for the rest. A card that names several goes under the one most sections name, so it still shows once.
- **A year.** Cards more than 12 months old wait behind "Show 40 older", placed where they will come in. When nothing is within a year of today, the year ends with the newest card.
- **Breadcrumbs.** The headings above a card, as text. A click opens the source at that place. Neighbouring cards under the same headings show them once, and a heading that only repeats the note's name is left out.
- **Filters** by page or topic, daily note, or words of the section, its headings and its note's name; each "only" or "not". `topic_list::keeps` answers all of them, so a card is always on exactly one side. Several filters all have to hold. The header says "12 of 312", older ones counted. Filters, order and groups are remembered per topic in app data, never in the note.
- **Folds.** A list item shows 6 of the items under it and a section its first 40 blocks, with what is left out counted. What the source keeps folded shows unfolded here.
- **Mentions** sit in a second, collapsed group with their line; embeds of the page are among them, marked. Filters apply to them, by words only as far as that line.
- **Ambiguous links** are marked on the card, with a menu of the notes they may mean. Choosing another page sends the card there, and a toast says where, with Undo.
- **An empty topic** starts with an empty line to write in, the pane right under it. With nothing sent to it, one quiet line says so. A page with text of its own, or a daily note, says nothing.
- **Live.** The index is asked again when the library moved since the last time: a save or rename here, or a listing after an outside change, in whichever window. One question at a time; an answer is dropped when the library has moved past it. The row at the top of the view stays where it is, and folds, the row the keys are on and the text selected in a card stay with their cards, which are known by note, heading and number rather than by content.
- **Keys.** See docs/design/FOCUS.md.

**How a card is drawn.** A section is read and cut out of its page on another thread (`Store::sections_job`), and shown by an `Editor` of its own holding just those blocks, read-only until it is edited (5.2) and drawn at its whole height (`topic::Flow`). It is the page's renderer, not a second one, so code, tables, lists, pictures and links look and work as in the source. This differs from the first plan, which made an editor only on a click: a read-only one costs little (a frame that makes one stays under 8 ms) and the renderer needs one anyway. The editors of the last 24 cards and the sections of the last 160 are kept, besides those in view.

An embedded page inside a card shows as a card, as it does inside any embedded page. Exporting and printing leave the pane out for now.

**Cost.** 330 cards with lists, tables and code, `quick` profile, a two-core Linux machine with software rendering: a frame while scrolling takes 1.8 ms at the median, 2.4 ms at the 99th percentile and 7.9 ms at most. Reading all of them for a filter's words takes about 30 ms, off the window's thread. (`three_hundred_cards` prints the like.)

### 5.2 Editing the source, never a copy

A card pressed becomes an editor of that section (`linked::open_scope`, `src/editor/topic/edit.rs`), drawn in the place of the read-only one and the same way (`Editor::flow`), the caret where the press was.

**The scope.** It is enforced in core, not in the view (`editor/scope.rs`, `Core::within`). The `Core` has the whole page, shared with the other cards of it, but its `doc` holds only the scope's blocks. The caret, Select All, find, drag and drop, block selection, Vim and every edit work on `doc`, so a neighbour can't be joined with, moved or deleted: it isn't there. The page's title isn't there either. `Core::whole` puts the blocks back in their place in the page, which is what other views and the save get. This is stronger than the first plan, a filter over the whole document that each operation would have to respect.

**The file.** Blocks that did not change were already written back as they are, but not in every case: where the result would not read back, more of the file was written anew. A save from a card (`Store::save_scopes`) does not write the editor's page. It reads the file, finds each section typed in, puts that section's blocks in their place in the file's own page, and writes only the lines of what changed (`markdown::write_narrow`). So nothing the editor has wrong about the rest of the page, whatever the reason, can reach the file. The result is then compared with the file: a byte changed outside the sections' lines, and it is not written. This holds for a merge too. The blank lines between a heading and its text belong to the scope, those after its last line do not. What is typed in a tab showing the same page is left to the tab's own save, with one exception: when the file changed outside, what the tab has more than the cards is merged with it in the card's save (the tab could not take the change otherwise), and the lines compared are then those of the sections and of whatever else that merge changed. The tab's own save is that of any page, and may write lines beside a change anew.

**Which section it is** is remembered as the file last had it (`sections/filed.rs`: its key, the heading after it, its blocks), from the moment the two were in step. One split by a heading is found again only with the same headings in it. It is never looked up by what is half typed: with two headings of the same words that may be the other one's.

**A section ends where the next one starts.** A `%%` typed in a card makes a comment with a later `%%` and hides the headings between, which by 4.1 would make the section longer. The scope still ends at the heading that followed it (`place_in`), and a save that would hide or show anything outside it is refused with the reason (`NotWithin::Comment`): close the comment in the card, and it is saved.

**What can be typed.**

| Where | Rule |
|---|---|
| A section's heading | Locked whole, words too: they are what finds the section again, and what `[[Note#Heading]]` elsewhere names. A small lock stands beside it while the card is edited. A press on it says why, with a button that opens the note there |
| A list item's own line | Its words can be changed. Its links can't, nor how they show, nor can another be added; it stays an item of its kind (a bullet can become a task). An edit that would do any of this is taken back whole, and the card says why |
| Under an item | Anything. Enter at the end of the item's own line starts a line under it. What would put something beside the item, or take a line out from under it, does nothing |
| What a card leaves out ("Show 21 more") | Not edited, so Select All and Delete never touch text that isn't shown. "Show more" adds it |
| An empty line at the scope's end | Where the caret waits, not text: it is not written |

**A heading typed** that ends the section splits it. The card keeps showing both parts until the caret leaves, then each is listed by the rules.

**The list stays put.** While the caret is in a card, that card keeps its place, name and filters, even when an edit removed the reason it is there. The other cards go on following the library. When the caret leaves, the card is saved and listed anew. Its editor and its undo history stay for the last 8 cards left.

**One live document.** Cards of one page, the page in a tab and other windows follow each other letter by letter (`linked::mirror`, `Core::follow`). A card that is lost or refused (below) is out of this: its page is never given to another view (`Core::in_step`). A note of 4 MB or more, open in a tab that has only its first part yet, is read to its end before a card or an embed takes its page (`linked::peer`). A change outside the scope leaves the card's caret, menus and history alone.

**Undo** in a card goes back to where the card was opened and only ever changes the scope: a step holds nothing else. It stops earlier when a step back would have a block twice or lose one, because another view moved it into or out of the section, a split was settled, or another program rewrote every block of it. A tab showing the page has the card's edits as steps of its own.

**Saving.** 800 ms after the last letter, at most 5 seconds after the first; at once with Ctrl+S, when the caret leaves, and for a task ticked in a card nobody edits. A change outside is merged as in any save, with the conflict and shrink bars in the card. Quitting, or closing the tab or window, saves every card, those scrolled away too. What can't be saved is a recovery copy (3.1); if that fails as well, the app or window stays open.

**When the section can't be found.** Before anything is written the scope is looked for in the file as it is now, by `sections::find`. Missing or not unique: the card is **lost**. Nothing is written from it, it turns read-only, whether anything was typed or not, and what was typed is taken out of the page the other views have, so that no save of another card or of a tab brings a deleted section back. Text typed in a tab in the part of the section the card leaves out stays in the page where the card is only refused; where the section is gone it goes to a recovery copy. With text of its own the card keeps that and says so, with "Copy text", "Open in its note" and "Dismiss". Dismissing it, or quitting, leaves a recovery copy. When the section is there again as it was, the card can be typed in again and is saved.

**When it can't be written.** A card whose text would change other lines, or with an open `%%`, is **set apart**: it stays editable and says why, what is typed in it is taken out of the others' page, and the other cards are saved without it, in the same save. The same text over the same file is not tried twice; the next edit in it, or a change of the file, tries again, merged with what the section has become (an edit of what the file had when it was refused). The way out without that: "Copy text", "Open in its note", or "Dismiss", which leaves a recovery copy and shows the section as the file has it. A save refused for another reason (a locked file, one cut short) keeps every card editable, says why, and is tried again every few seconds.

**Closing.** The library forgets what a page was read from only when no window, tab behind, card or embed shows it (`linked::let_go`). Forgotten earlier, a tab would not hear of outside changes and would save over them.

**Keys.** Enter on a card edits it, Space opens its note, Esc in a card goes back to the card. Ctrl+F in a card searches that section. PageUp and PageDown go to its first and last line. The page scrolls to keep the caret in view; a card scrolled away keeps the keyboard, and typing brings it back.

**Known limits.**

- A card's embedded pages show as cards, and comments can't be seen there (as in 5.1).
- Undo doesn't cross a card that was let go of (more than 8 cards back, or the page left).
- A few combinations can't be written without touching the lines beside them, for example a paragraph that would run into a numbered list outside. Of random edits 0.1% of the saves were refused for that. The text then stays in the card with the reason, and the next edit usually resolves it.
- A section typed in and split by a heading, whose following heading is renamed outside in that moment, is lost rather than guessed.
- When a tab, not a card, is the first to save after the section of a card was deleted outside, a list item edited in a card of its own inside that section is lost with it, even if it was moved elsewhere. Its text is kept as above.
- A card lost while a card around it saved part of its section may take the lines typed there last out of the page again: the card, and its recovery copy, have them. The same when a `%%` opened further up, in another view, hides the card's heading while a tab's save is on its way (seed 4004475).
- A refused card of one of several sections or items with the same words is lost, with the reason, when its file and the other views disagree about which one it is. Saved before, it landed in another one than the views showed, and what was typed there could go (`Core::same_of_twins`).
- Two views of one section, both refused, a heading typed in one of them and both saved after: what stood under the heading as it was can be in the file twice, once in each part, with a conflict bar over it (the merge keeps a changed stretch whole). Seen once in 2,500 random runs. Nothing is missing. Until the final step the views also lost the part under the heading, so that a tab's next save would have taken it out of the file; that is fixed (`Core::take_saved`, `runs_that_failed_once`).
- A tab's own save, or a day's (6.2), writes its page as any page of a vault is written: only the lines of what changed (6.4), but the result is not compared with the file byte by byte as a card's is. A page that can't be written line by line is written anew.

**A copy that is not made.** No recovery copy is made of what the file has already. That is only safe while no view is older than the file: with two cards of one list item and a tab, one card closed while the tab's save was on its way, the words of the closed card were saved with the other's, taken out of the tab's page all the same, and written over by the tab's next save. They were in the file, a view, a copy or a record no more (seed 301134 of the fuzz test). This page said that no text was gone in that run, wrongly: the test had stopped at its byte check and never looked. So now:

- What is in the file is not taken out of the other views' page: a closed card whose words another one saved, or whose page is the file's (`write_sections`, `is_filed`), and a card whose record of the file is older than what the file was last read as (`before_saving`; seed 201330, where the tab took out words saved before).
- The copy is skipped only when every view in step has all those words too (`linked::keep`).
- The fuzz test notes what it finds wrong and goes on, and looks for every word at each quiet moment and at the end of every run. It prints how many runs had that look.

Run that way it found more, each about once in some thousands of runs, all fixed and kept in `runs_that_failed_once`:

- A `%%` left open in a card hides the headings after it. When what followed the section was called otherwise by then, all the sections after it were taken for a part of it, and the card's save took them out of the file, or its page out of the other views (`own_end`; seeds 300206 and 902262). The card is lost now where it is not to be told. The same where a card with such a comment was lost and went out of the page with all it held (`Next::cut`; 5005493 and 6006255).
- An item was said to be saved with the section around it, which held an older one of it (704710).
- A card closed while a tab's save was on its way, the tab closed too: its text was written over what another program had written since, instead of being merged with it (1005301).
- With "Show more" not pressed, what a refused card doesn't show was counted from the section's end, though another view had put a line there: a line of the section went out of the page (`rest_from`; 1007201).
- What is under a heading typed in a card was no one's to save once another card of that section was typed in (1009980).
- Two refused cards of one section, both saved: the file had more than the views' page, which a tab would have saved over it. The page takes the file's then (`linked::level`; 1101134).
- A heading typed under a list item that then stopped being one is written set in and read as a section of its own. Each save put it there once more; its words were never gone (`Filed::place`; 1104992).

What is left, about one run in five thousand, loses no word. A tab's or a day's page that can't be written line by line is written anew, so the list marks, escapes and blank lines of other parts may change, never their words (1102720, 1106626, 3005618, 4003526, 4010539; the last of the known limits above). 4004475 is the limit about lost cards above. And a card can lose its heading to an edit in another one while something typed in it stays in the page the views show, though not in the file, until that is read again: the card has it, and its recovery copy (6003774).

**Cost.** In a page of a million characters: a letter and its frame in a card 0.7 ms, 2 ms with a second card of the page following; opening the card 65 ms; the first save up to 300 ms, later ones about 100 ms (60 ms for a page shown whole inside another). `quick` profile, a two-core Linux machine (`a_card_of_a_long_page` prints them).

## 6. Other behaviour

### 6.1 Vault settings (read-only)

A `VaultProfile` reads `.obsidian/app.json` and `daily-notes.json` and never writes there. A missing setting uses Obsidian's default, and overrides are kept in Quiet's own settings. With no `.obsidian/`, or with every adapter off, editing works as it does today.

| Obsidian setting | Quiet today | Work |
|---|---|---|
| Open today's note, `YYYY-MM/YYYY-MM-DD` | Today's note, or its draft | Done, 6.2 |
| New notes in `topics/` | Unresolved links and Ctrl+N | Done, 6.2 |
| Attachments folder, shortest links | Every way in | Done, 6.3 |
| Always update links on rename | Done, `[[…]]` and `![[…]]` | Fixture tests; undo exists |
| No delete prompt | Done for a single note; it can be undone | None |
| Inline title hidden | Hidden when `showInlineTitle` is off | Done |
| Show docx, xlsx, pptx | Under a folder's page | Done, 6.3; not in the sidebar's tree |
| Search, tags, file list | Done | Apply the exclusions |
| Outgoing links | Read from the index (5.1) | Done |
| Graph, command palette | Ctrl+G, Ctrl+P | Done, 6.8 and 6.7 |
| Properties and outline, when off in `core-plugins.json` | Hidden | Done, 6.11 |
| Slash commands and other plugins that are off | Available | None: each would need a switch of its own |

### 6.2 Daily note and new topics

**Where a day is.** `DayFormat::path_of` writes the vault's format for a day and is only used when `day_of` reads the same day back. It knows Moment.js's words for years, months, days, weekdays, weeks and quarters, in English, and `[…]`. A format that names no single day, asks for the hour or gives a name Windows can't have has no daily note. The day ends at local midnight; the offset is asked again each hour, on Windows from the system (it was +08:00 there without a `date` program).

**On launch** (`Workspace::start_daily`), when `openBehavior` is `daily`: the tabs come back as they were, with today's note in front, in the tab that has it, in place of a daily note, or in one of its own. A file or link the app was started with is opened after that and wins.

**The draft.** With no file for the day the page is a draft (`Editor::draft`): the heading `# YYYY-MM-DD` and an empty line, nothing on disk. The header says so. The first change makes the file, and the month's folder, with create-new (`Store::make_page`); from then on it is a page like any other. Folding or moving the caret is no change.

- A file that appears while nothing is written in the draft is opened in its place.
- One that appears in the moment of the first letter keeps its text; what was typed goes after it, with the heading once (`merge_draft`), and a message says so.
- One only online counts as there, and is downloaded to be opened. So does one that can't be looked at.
- If the file can't be made, the text stays in the draft, the header says why, and it is tried again every few seconds. Quitting then asks, as for any page not saved. A file that was made but could not be opened then is remembered as the draft's own (`Draft::made`): tried again, it is opened and what was typed since is saved over it, merged with what another program wrote there, not put after it as a second note would be.

**Today** is a row above the folders in the sidebar, with the days before and after at its end; Go › Today's Note, Ctrl+Shift+Y; Alt+PageUp and Alt+PageDown for the day before and after, of those that have a note. A day opened from a day takes its place instead of another tab. An open note never changes under the caret at midnight: the next launch, or Today, has the new day.

**A link to no page** (`Workspace::make_linked_page`, `page_for_link`), clicked in the text or in the Links tab, makes a zero-byte file and opens it, with Undo in the message while it is still empty. One at a time; there is no command for several.

| Link | What it does |
|---|---|
| `[[Name]]`, `[[Name#Heading]]` | `<new-note folder>/Name.md`, or beside the page when the vault says so |
| `[[Folder/Name]]`, `[[../Name]]` | That path from the vault's top, or from the page; the folders are made too |
| A name some file has in other case | That file is opened |
| A name Windows can't have, one that starts with a dot, a path out of the vault | Nothing is made; the message says why |
| `Name-DESKTOP-AB12CD3` with a `Name` there | Nothing is made: it would be taken for a conflict copy and never listed (4.3) |
| A name several files have | Asks, as before |
| `[[Plan.docx]]` with no such file | Said to be missing |

Ctrl+N in a vault makes its note in the new-note folder too. "+" on a folder still makes it in that folder.

**Day stream** (`src/editor/days.rs`). The older daily notes are rows of the page's list after its text and its backlinks, newest first; days without a file are left out. It is under today's page and its draft, not under an older day opened by itself, and stays under a page left open past midnight.

- A day near the view is read on another thread (`Store::days_job`) and drawn by a read-only editor at its whole height, as a card is. One only online is not fetched: a button does that. Showing days writes nothing.
- A press puts the caret in that day: an editor of the note itself (`linked::open_beside`), one document with its tab or window, and with the cards of it in a topic. That is the one day written in. A press or a key in another changes it, scrolling never does.
- Its name is always on screen: today's in the window's header, an older one's in a line at the page's top, with its backlinks and the way back. The backlinks open in the day's own page.
- Alt+PageUp and Alt+PageDown go from day to day here; Esc goes back to today's text.
- Undo and saving are per day. A day is saved 800 ms after the last letter, and at once when the caret leaves. Changes made outside are merged, with the bars in the day.
- A task's box ticks it in its note without moving the caret.
- Settings › General turns the stream off.

**Known limits.**

- The daily note's `template` is not used.
- A day is drawn whole, so a very long one costs more to scroll past than the same page opened.

### 6.3 Attachments

Everything put in a Markdown page of a vault goes one way (`src/editor/attach.rs`, `Attachments` in core): pasted, dropped or picked, of any kind.

- The copy goes in `attachmentFolderPath` as `{noteName}-{srcName}`: `2026-01-05-Plan.docx`. A pasted picture has no name and gets the time: `2026-01-05-20260105090700.png`. In a card or a day of the stream the name is that note's.
- A taken name gets a number, `…-Plan-1.docx`, in any case of letters. Copies are made with create-new, so nothing is written over; one that fails halfway is removed.
- What Windows or a link can't hold in a name (`: ? # [ ]` and the like) becomes `-`.
- A file already in the vault is linked where it is.
- The link is `![[name.ext]]`, with the path when another file has the name, or as `newLinkFormat` and `useMarkdownLinks` say. A page is `[[Name]]`.
- Dropped from outside, files go where they are let go of, with a line showing it first: in the page's text, or in the card or older day there, whether the caret was in it or not, saved to that note (`Editor::drop_under`). On a card's heading they go to the start of its section, on a card's list item under it, on the space round its text to the nearer end. On what is between the cards nothing is taken and a message says so: a topic's own text is empty on purpose.
- It goes on a line of its own; under the item when the caret is in a list; as words in a table's cell. Undo takes the link and leaves the file.
- What still comes in another way (pictures of a pasted web page, those pasted from another page) waits in app data and is copied to the same folder under the same names when the page is saved. No `<note>.assets/` or `.assets/` is made in a vault.
- `pages/attachments/` is read, never written to or tidied.

**How files show.** A line that is only `![[file.docx]]`, or a list item, task or numbered item that is only that, is a card with the file's kind, name (or alias) and size; a click opens it in its own app, an `.html` too. A picture is a picture. In a list the card is on the item's own line, beside its mark; what is under the item stays under it. Among words, `![[file.docx]]` reads as a link. A file that isn't there is said to be missing; a name several files have says so and asks on the click. Two pictures of one name don't ask: the page's folder, then the attachments folder has it, as before. The words stay in the document as they are, so the page is written back byte for byte.

**In the file list.** A folder's page lists its other files under what it shows: Word, Excel, PowerPoint, PDF and the rest of `doc_kind::FILES`, but for pictures (瀑布流 shows them) and what is a page already. The part is folded to a count, and open by itself in a folder with no pages, such as `attachments/`; in a vault such a folder is in the sidebar too, where before it was left out. A click opens the file in its own app; one that would run a program is shown in its folder instead. A right click offers both.

They are no documents (`library_files::others_in`, `src/folder_page/files.rs`): only the folder is read, off the window's thread, for names and sizes, so a file still online stays there, and none is in the index, the search or the sidebar's tree, where a row is a document everywhere in the code. Renaming and deleting are not offered. A rename would have to rewrite `![[…]]` in every note, and a delete would leave them broken; Obsidian does the first, and "Show in Explorer" leads to the file.

### 6.4 Lint

What Obsidian's Linter does on a save, kept from doing what this vault's guardrails forbid (decision D2). The rules are a pure function of a note's text (`fdl_core::lint`), so the app, `quiet lint` and the tests use the same.

**When.**

| | What it lints | How |
|---|---|---|
| Ctrl+S | Lines edited here since the note was opened or last linted, and the blank lines next to them | At once, after the save. The caret stays on its character |
| Autosave, quitting, leaving a page | Nothing | |
| "Lint This Note" (the page's ⋯ menu, Edit menu) | The whole note | A preview first: each change with its rule, counts by rule, and headings that skip a level. Cancel or Apply |
| `quiet lint PAGE` | The whole note | `--diff` (the default) and `--check` write nothing; `--apply` writes. One page at a time; there is no way to lint a folder |

The library knows which lines are edited: every save here compares the file's text before and after (`Store::follow_edits`). What another program writes moves those lines and adds none.

**What must stay.** The text before and after is read again. The blocks must be the same, but for empty lines, and so must the routes (`sections::routes`); if not, nothing is changed and a message says so. The new H1 of a new note is the one block allowed to come. Never touched: front matter and the blank lines right under it, code, HTML blocks, `%%` and `<!-- -->` comments over any number of lines, equations, link definitions, links and embeds, tags, block ids, task marks, indents, Templater commands (`<% %>`) over any number of lines, and what stands between the Linter's own `linter-disable` and `linter-enable` marks. Inline rules pass over a line indented by four spaces or more, which Obsidian takes for code.

**The rules**, by the names the Linter gives them:

| Rule | What it does here |
|---|---|
| `file-name-heading` | Only a note made in Quiet since it was started, with words and no H1 (a `===` title counts as one): its name, or for a daily note `YYYY-MM-DD`. Never an empty note, one still called untitled, one in the folder new notes go in, or one something is sent to |
| `header-increment` | Reported only. "Also put right headings that skip a level" in the preview, and `--levels`, change them. A heading becomes at most one level deeper than the one it is under, so every section keeps what it held; the first one keeps its level, where the Linter would make it an H1 |
| `heading-blank-lines` | A blank line over and under a top-level heading; only over it when the Linter's "bottom" is off. None is put between front matter and a heading, or before a line that is only a block id |
| `empty-line-around-code-fences`, `-tables`, `-blockquotes`, `-horizontal-rules` | The same for top-level blocks. Not between words and a `---` right under them (a heading to Obsidian), nor between a table or a quote and words right under it (one of its rows, or part of it) |
| `consecutive-blank-lines` | One blank line where there were more; not over a line that is only a block id |
| `unordered-list-style` | The mark the note uses most, or the one configured. A list of which only part may change keeps its own mark, as a second mark would make it two lists. Two lists that only their marks and a blank line tell apart stay as they are |
| `ordered-list-style` | `.` or `)` likewise. Numbers count on from the first, which stays as written, or are all alike where most lists of the note are. A number does not change where its width would move what is set in under it |
| `emphasis-style`, `strong-style` | The mark the note uses most, or the one configured. Not where the other mark is inside or beside it, or where `_` would stand inside a word. Quiet reads `_a_,` (a mark right before punctuation) as words, so that stays |
| `no-bare-urls` | `<` and `>` round `http://` and `https://` addresses with a space, a line's end or closing punctuation after them. Not `www.…`, which `<>` would break; not one with brackets of its own, in quotes, or on a line with HTML |
| `trailing-spaces` | Spaces and tabs at a line's end go. A lone list mark, task box or `#` keeps its space |
| `line-break-at-document-end` | Exactly one, when the last block is one that may change |

Where two styles are used alike the Linter's defaults win: `-`, `1.`, `*`, `**`.

**Two spaces at a line's end** are a line break in Markdown. The Linter takes them away unless its "Two space linebreak" is on, and Obsidian shows a single line break as one anyway unless "Strict line breaks" is on. Quiet's reader shows each line of a file as a line of its own and drops the spaces. So they go, unless one of those two settings is on; then two are kept where words follow on the next line.

**Settings.** The rules come from `.obsidian/plugins/obsidian-linter/data.json`, of any version, never written: which are on, their styles, "Folders to ignore", and a note's own `disabled rules:`. A rule it doesn't list is off, and one not in the table above is ignored, YAML rules among them. "Lint on save" is not looked at: the switch in Settings › Editing is Quiet's own, on by default where the vault has such settings. With no such file nobody has said that notes are to be linted: Ctrl+S lints nothing until it is switched on (`lint_without_linter`), and then, or when a whole note is asked for, all the rules above are on. A file that is there but can't be read (cut short by a sync, empty, locked, or none of the Linter's) says neither which rules nor which folders: nothing is linted, by the command and `quiet lint` either, and Ctrl+S says why once (`lint::Settings::of`). An `app.json` that can't be read keeps two spaces at a line's end. Each rule can be turned off in Settings. Outside a vault there is no lint.

**Undo.** A lint is one step. Most of what it changes is not in the editor's page (`_a_` or `*a*`, a blank line), so the step holds the file's text before and after, and undoing it has the next save write the page as the earlier text spells it (`Core::relined`, `Store::respell`): straight after, the file is back to the byte. Typing before the undo stays, if undone separately.

**Topic cards.** Ctrl+S in a card saves it, then lints the lines edited here that are in its section, and no other (`Store::lint_section`). `lint::lint` is told the lines to stay in and leaves the blank ones after them alone (`Ask::closed`). The result goes back as a save of the card, with the checks of one: a byte changed outside the section's lines, or a route, and nothing is written. It is one step of the card's undo, and the page in a tab or another card has it at once. A card that is lost or could not be saved is not linted.

**Cost.** A million characters: about 0.6 s, on another thread; what is typed meanwhile drops that lint, and the next Ctrl+S does it. `quick` profile, a two-core Linux machine (`a_long_note_is_linted_soon` prints it).

**Saves without a lint.** An ordinary save of a vault's page goes through `write_narrow` too since this phase (`markdown::write_edited`), so a paragraph right under its heading gets no blank line and an edited line keeps its `_`s and `<https://…>`. It takes as long as before (0.27 s and 0.28 s for a million characters written whole; a page of more than 128 KB is written by its sections after the first save).

### 6.5 Vault check

`quiet vault check [PATH]` reads the vault and reports; it has no repair mode. It opens no library, so it writes no file about the vault in app data either. Tests assert that it changes no byte. It exits with 1 when it finds a problem, so it can run before and after each step in 8.3.

| Problems | Only worth knowing |
|---|---|
| OneDrive conflict copies (4.3) | Notes that are only named like one |
| Links several files have the name of, embeds too | Several notes with one name |
| Unreadable notes; notes that are online only, which it does not download and so cannot check | Links to pages not made yet |
| Notes Quiet would not write back byte for byte when nothing changed | |
| A folder that could not be read | |

`quiet routes PAGE [--json]` prints `Store::topic`: what is sent to the page, its mentions and where it is shown, each with day, lines, headings above, other pages and ambiguity. It opens the library as every command does, so Quiet's own data about the vault may be made in app data; the vault stays as it is.

### 6.6 Unlinked mentions

A collapsed list on a topic page shows where its name appears without a link. Linking one is a single, previewed edit in the source. There is no "link all", since links are not to be backfilled.

**Finding and linking**, and `quiet mentions PAGE` (reads only; `--json` has each line as linking it would make it).

- `LinksJob::unlinked` runs on another thread: the index says which notes have the name in their words, only those are read. Whole words, letter case aside; Chinese and the like need no space around. Not in links and embeds, code, equations, addresses, tags, block ids or front matter, nor in a line with a comment in it. The name is the file's; `aliases` are not looked for. Conflict copies and the page itself are left out. Newest daily note first.
- `Store::preview_link` gives the line before and after, and the link's role there: in a heading or a list item it would send that section or item to the page, which the preview has to say. The words stay as written (`[[Alpha|ALPHA]]`), a name several notes have is linked by its path, and in a table the `|` is escaped. The text is read again before and after: if anything but that one link reads differently, or the note changed since, there is no preview.
- `Store::link_mention` writes it, through `rewrite_text`: that line and no other, only over the text just read. An open editor takes it in as a change from outside.

**The list on the page** (`src/editor/topic/loose.rs`): a second folded group, "Unlinked mentions", after the mentions. An empty topic nothing is sent to has it under its one line. A daily note has none, as days are named all over.

- Nothing is looked for until it is opened, so its count comes then. The question runs on another thread, is asked again when the library moved, and an answer the library has moved past is dropped; what was found before stays listed meanwhile.
- A row per place: its note and day as for a mention, its line, the name marked. A long line shows the words round the name. Filters and the year apply as to the mentions. A click opens the note there; Enter on the row asks to link it, Space opens the note.
- "Link…" shows the line as it is and as it would be, and says when it is a heading or a list item: the section, or the item with what is under it, will then show on this page.
- What is typed in the note and not saved, in a card, a day, a tab or another window, is saved first (`linked::save_now`), both before the preview and before the link. If it can't be, nothing is linked and a message says why.
- Only what was shown is written. If the line changed meanwhile, a message says so, the places are looked for again, and what a link would make of the same place now is asked about, if it is still there.
- The message after it has Undo (`Store::unlink_mention`): that line as it was, wherever it is by now, unless it was changed since. After that the link is taken out in the note, as any text.

### 6.7 Command palette

Ctrl+P (⌘P), in any library: Obsidian's key, which nothing in Quiet had. A board keeps its own palette on Ctrl+Shift+P.

- **No second list.** Each time it opens it takes the menu bar (`app::menu_bar`), the open page's ⋯ menu with its submenus (`docmenu::commands`) and the shortcuts of Settings (`shortcuts::rows`), each command once. One added to any of them is in it.
- **Only what applies.** What nothing in the window listens to is left out (GPUI's own answer, for the page's text wherever the keyboard was), and what `command_palette::applies` rules out: Back with nowhere to go, Edit Mode while editing, daily notes and the graph without a vault, what a Markdown file can't hold, what changes a page that is read-only.
- **Finding.** Letters in order, best at the start of words and in runs (`tdm`, `dark`, `tab new`), in the label, the menu's name, and the English and Chinese names whatever the interface's language.
- **Recent.** With nothing typed the last five run come first, then all by menu. Kept in `recent-commands.json` beside the shortcuts, never in a vault.
- A command runs where the keyboard was.

### 6.8 Graph

Ctrl+G, as in Obsidian, Go › Graph and Graph of This Note, for vaults only. It is a tab of its own, one a window (`src/graph.rs`, `src/app/graph.rs`).

| | |
|---|---|
| Nodes | Every note, and each name a link asks for that no file has (hollow). A topic, a note something is sent to, is blue; a daily note paler than others. Larger with more links |
| Lines | One a pair. Stronger where one sends the other a section or an item, fainter for mentions and embeds. An ambiguous link joins each note it may mean |
| Left out | Tags, attachments, `.obsidian/`, `.github/`, `.trash/`, conflict copies |
| At first | Unresolved names and orphans as `.obsidian/graph.json` says (`hideUnresolved`, `showOrphans`), shown by default; two buttons change it for the window |
| This note | What is one step or two from the note last in front, and it follows that note when the graph is beside it |
| Pointer | Drag moves the view, or a node, which stays there; the wheel zooms where the pointer is; over a node its neighbours stay bright. A click opens the note, with Ctrl or the middle button in a tab behind |
| Keys | Arrows, `+`, `-`, `0` for all of it; in the search field Enter goes to the next match |
| An unresolved node | A click asks, with a button that makes the note (6.2): a dot is easily pressed in passing |

`LinkIndex::graph` makes it from the index; `link_index::layout` places it: springs, repulsion with far nodes taken in groups, a pull to the middle. It starts from fixed places and uses no function that differs between machines, so a vault always comes out the same. After a change the nodes stay where they are and only new ones look for a place; asked for anew, it is laid out afresh. Reading and layout run on another thread, and nothing is drawn while nothing changes.

**Cost.** On a two-core Linux machine with software rendering, `quick` profile: laid out in 0.5 s at 2,000 notes and 2 s at 5,000, once a launch. A frame while panning or with a node lit takes 8 ms with 2,000 notes and 3,300 lines and 17 ms with 5,000 and 8,500; made-up vaults with three links a note 11 ms and 30 ms (`frames_of_thousands` prints these). Left alone it uses no processor time (`CASES=speed tools/harness/vault_graph.py`).

### 6.9 Comments, highlights and block ids

In a vault's page `%%comment%%` and `<!-- comment -->` are drawn dimmed, `==words==` with a highlighter and its signs dimmed, and a trailing `^id` dimmed (`markdown::marks`, `TextSpec::tones`). They stay text: typed, copied and saved as they are. A comment runs over lines, headings and lists as in 4.1.1, and a test holds the two readings together. A card that starts inside a comment opened above its section does not know of it.

`[[Note#^id]]`, `[[#^id]]` and `[…](#^id)` open the note at the block that ends with `^id`; with the id on a line of its own, at the block over it.

### 6.10 A topic on paper

Export › PDF with Backlinks, in a vault's page: the page's text, then every section and item sent to it under its note's name, day and headings, newest first (`topic_list::on_paper`), through the exporter as it is. Filters and the order chosen in the pane are not applied, mentions are left out, and an embedded page prints as it does in any export. There is no HTML export in the app: the exporter makes HTML only on the way to the PDF, with styles for paper.

### 6.11 What is off in Obsidian

With Outline or Properties turned off in `.obsidian/core-plugins.json`, Quiet's outline and properties panel are not shown in that vault's pages, whatever Settings say. Both forms of the file are read; with none, nothing is hidden. Everything else stays.

## 7. Phases

Each phase is its own change and can be used without the later ones.

| Phase | Contents | Done when |
|---|---|---|
| 0. Safety | Remove history with its replacements (3.1), `VaultProfile`, F2 to F5, F9 to F11, fixtures | Opening, browsing and closing the fixture vault changes no byte and adds no file; no code path writes history; every conflict test keeps both texts |
| 1. Index | `sections.rs`, `link_index.rs`, `quiet routes <page>` and `quiet vault check` (read-only) | All routing fixtures pass; the output matches Obsidian on a copy of the vault |
| 2. Topic pages | Pane, dates, filters, grouping, ambiguous links | Empty topics show every section once and stay zero bytes |
| 3. In-place editing | `editor::scope`, conflict bar in cards | Fuzzed edits never change a byte outside the scope |
| 4. Capture | Daily note, new topics, attachments (F6 to F8), then the day stream | The daily workflow works from launch to attachment |
| 5. Lint (built) | Rules, diff, route check | Linting twice equals linting once; routes never change |
| 6. The rest (built) | Graph, command palette, office files in the list, `%%` and `==`, PDF with backlinks, unlinked mentions | Per item |

Layering: the index goes in core and reaches the CLI through `api`. The pane and scope belong to the editor view. Launch and creation belong to the shell. New modules are added to `LAYERS` in `tools/dsm/dsm.py`.

## 8. Tests

### 8.1 Fixture vault

`crates/core/tests/fixtures/vault-routing/`, copied to a temporary folder for each test, with `QUIET_MD_HOME` set.

| File | Covers |
|---|---|
| `dailynotes/2026-01/2026-01-05.md` | Linked H2s; `## [[Alpha]] - [[Beta Plan]]`; an H3 inside an H2; embeds in lists and alone |
| `dailynotes/2026-01/2026-01-06.md` | `#` in ``` and `~~~` fences; list-item links with nested children; body mentions; CRLF; no final newline |
| `dailynotes/2026-01/2026-01-07.md` | The same topic in an H2, its H3 and a list item (shown once); two headings with the same text |
| `pages/Reference.md` | `# [[Alpha]] - Reference title`, with a title unlike the file name |
| `pages/Two titles.md` | A second H1 ends the first |
| `pages/Syntax.md` | Alias, `#Heading`, `#^block-id`, front matter, `%%` comments, tasks, tables |
| `pages/Comments.md` | `%%` and HTML comments, inline and over several lines, closed and not |
| `pages/Edges.md` | The rough edges of 4.1.1 |
| `pages/Plan.md`, `pages/Plan-B.md` | Two ordinary notes, not a copy of each other |
| `topics/Alpha.md`, `Beta Plan.md`, `Gamma, Delta, and More.md` | Zero-byte topics; commas in a name |
| `topics/Same.md`, `pages/Same.md` | An ambiguous name |
| `attachments/2026-01-05-Plan.docx`, `pages/attachments/Pasted image 20260105080000.png` | Both attachment folders |
| `attachments/twin.png`, `pages/attachments/twin.png` | An ambiguous attachment |
| `dailynotes/2026-01/2026-01-05-LAPTOP.md` | A OneDrive conflict copy |
| `.obsidian/*.json`, `.github/skills/SKILL.md`, `.trash/Discarded.md` | Settings are read; the folders are excluded |

### 8.2 Tests

| Area | Tests |
|---|---|
| Routing | A table of source, target, role and exact lines, one row per rule in 4.1 (`sections/tests.rs`: every link of every fixture page; rules 8 and 9 in `link_index/tests.rs`); the order of links in a heading makes no difference; scopes agree with the parser on `#` in fences |
| Index | An incremental update equals a full rebuild after random edits, renames, additions and deletions; a name with one answer has the answer a click has |
| Vault untouched | A hash of every file and the file list, before and after open, browse, search and close |
| Scoped edits | Fuzz (`editor/scope/tests.rs`): the editor's random edits (`step`) in a random scope of random pages, saved now and then; every byte outside its lines is equal, the caret never leaves, undo and redo hold. Three scopes and the page itself edited in turn stay one page. Through the library (`store/within/tests.rs`): CRLF without a last newline, a nested item, first and last sections, no blank line before a heading, twins (one half typed as the other), changes outside in the same and another section, a rename and a deletion; a section deleted outside stays deleted, a refused card holds up no other, and random merges change no byte outside (`merges_change_no_byte_outside`) |
| Cards, a tab and another program | Fuzz (`editor/linked/fuzz.rs`), the real `editor/linked.rs` over one note in a real library: up to three cards (nested ones, headings of the same words), a tab in front or behind that saves on its own thread as the app does, a day of the stream, lints of a card, and another program that edits, renames, deletes, reorders and puts back sections; lost cards are typed in all the same; cards and tabs close and open again at any moment. Every word typed or written is in the file, a conflict record or a recovery copy; a card's save, a tab's and a day's leave every line not typed in as it was; once all is quiet every view shows what the file has. `FDL_FUZZ_SEEDS=2000`, from `FDL_FUZZ_FROM` on, `FDL_FUZZ_STEPS` long; one seed with `FDL_FUZZ_SEED` |
| Concurrent edits | The file is changed before the save, during the merge, and just before the rename; the same block and another block; the source is deleted or renamed. No text is lost: each version is in the file, a conflict record or a recovery copy. Also: the write after a save's look, a failure after the swap, a pick racing a write, a leftover backup, a conversion, and records after a rename (`store/vault_tests.rs`). In a sync: during the fetch, at the last look, in the swap, and an unreadable file (`remote/engine/tests.rs`). Quitting with a page edited inside another (`editor/linked.rs`) |
| Broken reads | A note emptied, cut to half, locked, or not downloaded, while open, while edited and while closed: never saved over, and the text can be recovered. An ordinary section deletion does not set off the guard, but leaves a copy. An older version put back; a note read or written by the command line; an emptied file accepted once, then emptied again |
| Vault identity | A vault renamed, a new one at its old path, a link left there: each has its own metadata and trash. A folder removed and added again keeps its records and copies (`top_folders.rs`). The case-only rename on Windows needs a check by hand |
| History removed | After edits, saves, conflicts, renames, moves, deletions and restores, no `history/` or `objects/` folder exists, in a plain library or a vault (`no_library_keeps_a_history`); what an older build left is untouched; cloud sync's own tests still pass; the guides no longer mention it |
| Rename | Links in headings, aliases, anchors and embeds follow; undo restores every byte |
| Daily note | Formats, there and back; midnight; month change; many making one file at once; online only (`vault.rs`, `store/capture/tests.rs`). The stream: which days, scrolling changes no file nor the day written in, saving and undo per day, a change outside, a task, the draft; one day in the stream, as a card and in a tab at once, deleted while typed in, and over 4 MB with only its first part in the tab (`editor/days/tests.rs`). The app itself, from launch to attachment, comparing the vault after each: `tools/harness/vault_capture.py` |
| Attachments | Name clash, characters Windows does not allow, two files at once, docx and image, a file of the vault, ambiguous and missing names, byte-for-byte round trip with CRLF (`store/capture/tests.rs`, `editor/days/tests.rs`) |
| Lint | `lint/tests.rs`: a before and after table for each rule with what it must leave alone, also with CRLF; random notes and every fixture note, whole and by lines: twice equals once, the same blocks, routes and words, no other line changed. `store/lint/tests.rs`: only lines edited here, outside edits and merges, undo to the byte, empty topics, new notes' names. `editor/lint/tests.rs`: Ctrl+S, the caret, the preview. In a card: `editor/topic/tests.rs`. The app itself, comparing files: `tools/harness/vault_lint.py` |
| Graph | `link_index/tests.rs`: what is joined, the fixture vault's topics against it; `link_index/layout.rs`: twice the same to the bit, nothing overlaps, places kept. `src/graph/tests.rs`: opened, dragged, searched, narrowed, following a change, the fixture vault unchanged |
| Command palette | `src/command_palette/tests.rs`: finding, what applies, no command twice, the keyboard |
| Unlinked mentions | `link_index/unlinked.rs`: where, and one line changed by a link, over the fixture vault too, and taken back; the CLI in `crates/cli/tests/vault.rs`. The list: `src/editor/topic/tests.rs` (not read until opened, stale answers dropped, one line's bytes there and back, unsaved edits of the note, a line changed meanwhile). The app itself: `CASES=loose tools/harness/vault_graph.py` |
| Marks, other files, paper | `markdown/marks.rs`, `library_files.rs`, `topic_list/tests.rs`. The app itself, comparing files: `tools/harness/vault_graph.py` |
| Saves | `compat_obsidian.rs`: words typed in each block of each fixture note in turn change that block's own line and no other |
| Windows | Online-only files are not downloaded by listing; a locked file is retried; paths with spaces and commas |
| Performance | Index 5,000 notes and update one, against `docs/performance/goals.md` |
| Interface | The pane over the fixture vault (`src/editor/topic/tests.rs`): every section once, the filters, a change outside and one here, the place kept, stale answers dropped, the topic file at zero bytes; its order, groups, filters and folds in `topic_list/tests.rs`. A card edited: its file, its place in the list, a task ticked, a split, two cards of one page, the section gone, quitting and scrolling away; a lost card gives nothing to the others and can't be typed in, the last card closed with a tab behind, a note over 4 MB with only its first part in a tab, and a press beside the cards takes the keys from the topic's own text. The app itself, comparing files (a change outside, a section deleted, Ctrl+S, a day in the stream and as a card): `tools/harness/vault_cards.py` |

Run `scripts/check.sh --dev` while working and `scripts/check.sh` before a push. CI builds Windows only, so OneDrive attributes and watcher behaviour need the full CI job as well as a check by hand.

### 8.3 Reaching the real vault

Each step needs the owner's approval, and the next one waits for it.

1. A **copy** outside OneDrive, read-only: `quiet vault check`, then `quiet routes` against Obsidian's backlinks for every topic.
2. The same copy, with editing, checked by a file-by-file diff.
3. The real vault, opened with saving turned off.
4. The real vault, with editing, after a full backup. With no version history this backup is required, not optional.

## 9. Decisions

The owner has accepted D1 to D4 as written.

- **D1.** Keep Quiet's metadata and trash in local app data instead of `.quiet/` in the vault. The cost: that data does not follow the vault to another computer.
- **D2.** Lint as in 6.4: edited blocks only, on Ctrl+S, with the two contradicting rules limited.
- **D3.** Create the daily note on the first edit, not on launch. Obsidian creates it at once.
- **D4.** In `pages/`, the renamer template gives `<page name>-<file>`, while the attachments convention is `YYYY-MM-DD-<name>`. The plan follows the template, as Obsidian does today.

## 10. What comes from outl

[outl](https://github.com/outlmd/outl) (MIT, read at `f753327`) is a local-first outliner in Rust with daily notes and editable backlinks. Its documents were read; nothing was run or copied. Code taken later needs its copyright notice in THIRD_PARTY.md. Its GUI is Tauri, not GPUI, so mainly the designs carry over.

| Taken | Where here | From outl |
|---|---|---|
| Shrink guard for half-synced files | F10 | `crates/outl-md/src/matching/guard.rs` |
| Only "not found" means empty when a file will be written back | F11 | `crates/outl-md/src/atomic.rs` |
| Refuse instead of guessing a new place, and keep the typed text | 5.2 | `docs/client-backlinks.md` |
| One renderer, breadcrumbs that open the source, folding with a count | 5.1 | `docs/client-backlinks.md` |
| "Only" and "not" filters with one test | 5.1 | `docs/client-backlinks.md` |
| Day stream | 6.2 | RFC 0362 |
| Read-only check of the whole folder | 6.5 | `docs/doctor.md` |
| Unlinked mentions, linked one at a time | 6.6 | `docs/client-backlinks.md` |

One rule of thumb is taken as well: when fixing "the file is ahead of the editor", also state what then happens when the editor is ahead of the file. outl lost 1,426 lines of real notes to a fix that covered one direction only.

| Not taken | Why |
|---|---|
| CRDT, operation log, peer-to-peer sync, sidecar files | They make a log the truth beside the notes. Here the `.md` files are the only truth, and Obsidian and OneDrive write them too |
| The outline format | It is written as bullets, and a bare heading line is outside its dialect. This vault is built on headings |
| `key::` properties, `#tag` as a page link, nested names from `/`, lower-case slugs | They change what Obsidian reads, or which topic a link means |
| Query blocks and task words (`TODO`) | They put syntax in notes that Obsidian shows as code or plain text |
| Page history, themes | Out of scope |
| Plugins, mobile clients | Not asked for |

//! Cards of one note, a tab that has all of it (in front or behind) and another program, all at one file of a real
//! library: random edits, saves, looks, closings and openings, in any order. Whatever happens, a text typed or written is in the file, a
//! conflict record or a recovery copy; a save of a card changes no byte outside the sections typed in; and once all is
//! quiet every view shows what the file has. What is found wrong is noted and the run goes on: whether a word is nowhere is looked for in every run, at each quiet
//! moment and at its end, whatever was found before. Every piece of text has a word of its own to be found by.

use super::{CHANGED, Core, Editor, Host, ScopeKey, SharedStore, TEST_HOST, UNSAVED, before_saving, close, editors, look, made, mirror, open_scope, page_saved, page_saved_as, open_beside, peer, save, save_open, store, unsaved};
use gpui::{Context, Entity, IntoElement, Render, Window, div};
use crate::editor::core::{Pos, Selection};
use fdl_core::store::Store;
use fdl_core::top_folders::TopFolders;
use fdl_core::vfs;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 >> 12; self.0 ^= self.0 << 25; self.0 ^= self.0 >> 27; self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) }
    fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize }
    fn chance(&mut self, percent: u64) -> bool { self.next() % 100 < percent }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T { &xs[self.below(xs.len())] }
}

struct Tab { editor: Entity<Editor>, front: bool }
thread_local! { static TAB: RefCell<Option<Tab>> = const { RefCell::new(None) }; static UNSAVED_TAB: Cell<bool> = const { Cell::new(false) }; /// The tab has something typed in it that no save has written.
    static TAB_OWN: Cell<bool> = const { Cell::new(false) }; }
fn tab(front: bool) -> Vec<Entity<Editor>> { TAB.with(|t| t.borrow().iter().filter(|t| t.front == front).map(|t| t.editor.clone()).collect()) }
fn any_tab() -> Option<Entity<Editor>> { TAB.with(|t| t.borrow().as_ref().map(|t| t.editor.clone())) }
static TABS: Host = Host {
    showing: |_, _| tab(true), behind: |_, _| tab(false),
    mirror: |_, core, cx| if let Some(t) = any_tab() { UNSAVED_TAB.set(true); t.update(cx, |e, cx| e.receive_document(core, cx)); },
    merged: |id, m, cx| if let Some(d) = &m.doc { for e in any_tab().into_iter().chain(editors(id, None)) { e.update(cx, |e, cx| e.receive_external(d, cx)); } },
    bars: |_, _| {}, save: |_, _| true, pick: |_, _, _, _, _| {}, copies: |_, _| {}, kept: |_, _| {},
};

struct Nothing;
impl Render for Nothing { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }

/// The words texts are known by: `kw…z` there from the start, `ty…z` typed, `ou…z` written by the other program.
fn marks(t: &str) -> BTreeSet<String> {
    // (two may have come to stand right beside each other)
    ["kw", "ty", "ou"].iter().flat_map(|k| t.match_indices(k)).filter_map(|(i, _)| { let n = t[i + 2..].bytes().take_while(u8::is_ascii_digit).count(); (n > 0 && t[i + 2 + n..].starts_with('z')).then(|| t[i..i + 3 + n].to_string()) }).collect()
}
/// What a save was of, and what came of it, where a word is followed (`FDL_FUZZ_TRACE`).
pub(super) fn told(scopes: &[fdl_core::sections::filed::Scope], not: &[Option<(crate::store::NotWithin, Option<Vec<fdl_core::model::Block>>)>], wrote: bool, outside: bool) {
    if std::env::var_os("FDL_FUZZ_TRACE").is_none() { return }
    let t = |b: &[fdl_core::model::Block]| { let mut o = String::new(); fdl_core::model::each_block(b, &mut |b| { o.push_str(&b.text.text); o.push_str(" | ") }); o };
    println!("  save, wrote {wrote}, changed outside {outside}");
    for (s, n) in scopes.iter().zip(not) { println!("    {}: {}\n      was {}\n      base {:?}, not {:?}", s.filed.key.text, t(&s.now), t(&s.filed.was), s.base.as_ref().map(|b| t(b)), n.as_ref().map(|n| &n.0)); }
}
/// The sections taken out of the others' page, and why.
pub(super) fn told_out(were: &[(Core, bool)], why: &[String]) {
    if std::env::var_os("FDL_FUZZ_TRACE").is_none() { return }
    for (c, _) in were { println!("  out {why:?}: {}\n      as {}", doc_text(&c.doc), c.scope_filed().map(|f| doc_text(&fdl_core::model::Document { blocks: f.was.to_vec(), ..Default::default() })).unwrap_or_default()); }
}
/// A line but for its escapes and the spaces at its end, which a page merged with what was written outside may write another way.
fn plain(l: &str) -> String { l.trim_end().replace('\\', "") }
/// The file from heading to heading.
fn chunks(t: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for l in t.split_inclusive('\n') { if l.starts_with('#') && !out.last().unwrap().is_empty() { out.push(String::new()); } out.last_mut().unwrap().push_str(l); }
    out
}
fn doc_text(d: &fdl_core::model::Document) -> String { let mut t = String::new(); d.for_each_block(|b| { t.push_str(&b.text.text); t.push('\n') }); t.split_whitespace().collect::<Vec<_>>().join(" ") }

#[derive(Default, Debug)]
struct Counts { steps: u64, saves: u64, written: u64, merged_with_the_tabs: u64, guarded: u64, held: u64, lost: u64, outside: u64, opened: u64, not_opened: u64, tab: u64, day: u64, jobs: u64, wholes: u64, afresh: u64, linted: u64, lint_refused: u64, records: u64, copies: u64, compared: u64, unsaid: u64,
    /// The runs whose words were all looked for at the end, and those with some nowhere.
    looked: u64, nowhere: u64 }

struct World<'a> {
    cx: &'a mut gpui::TestAppContext, window: gpui::WindowHandle<Nothing>, _dir: vfs::TestDir, file: std::path::PathBuf, store: SharedStore, id: String,
    cards: Vec<(Entity<Editor>, bool)>, rng: Rng, n: u32,
    /// The words taken out on purpose, by whoever could see them.
    gone: BTreeSet<String>, all: BTreeSet<String>,
    /// Those a person took out here: put back outside as they were read, they are still taken out by the next save.
    cut: BTreeSet<String>,
    /// What the other program took out of the file, to put back.
    bin: Vec<(String, String)>,
    log: Vec<String>, counts: &'a mut Counts,
    /// The note shown whole inside another page too, as a day of the stream is: written in or not, and whether its save is due.
    day: Option<(Entity<Editor>, bool)>,
    /// The tab's save on another thread: what it wrote, and the tab's text it was of.
    job: Option<(fdl_core::store::Written, u64, fdl_core::model::Document)>,
    /// The words of the cards let go of while that was on its way: they are saved after it.
    late: BTreeSet<String>,
    /// What was found wrong so far.
    faults: Vec<String>,
}

impl World<'_> {
    fn word(&mut self, kind: &str) -> String { self.n += 1; let w = format!("{kind}{}z", self.n); self.all.insert(w.clone()); w }
    fn text(&self) -> String { vfs::read_to_string(&self.file).unwrap() }
    fn page(&mut self) -> String {
        let mut out = String::new();
        if self.rng.chance(20) { out.push_str("---\ntags: [a]\n---\n"); }
        let k = self.word("kw");
        if self.rng.chance(50) { out.push_str(&format!("# Day {k}\n\n")); }
        for i in 0..3 + self.rng.below(3) { let s = self.section(i); out.push_str(&s); }
        if self.rng.chance(30) { out.truncate(out.trim_end().len()); }
        if self.rng.chance(25) { out = out.replace('\n', "\r\n"); }
        out
    }
    fn section(&mut self, i: usize) -> String {
        let (a, b, c) = (self.word("kw"), self.word("kw"), self.word("kw"));
        let level = *self.rng.pick(&["##", "##", "##", "###", "#"]);
        match self.rng.below(7) {
            0 | 1 => format!("{level} [[T]] s{i}\n\n{a}\n\n*  {b}   odd\n\n"),
            // one of several of the same words
            2 => format!("{level} [[T]]\n\n{a}\n\n"),
            3 => format!("{level} [[T]]\n{a}  \n{b}\n\n\n"),
            4 => format!("{level} List {a}\n\n- {b}\n    - call [[T]] {i}\n        - {c}\n- {}\n\n", self.word("kw")),
            5 => format!("{level} Plain {a}\n\n+  {b}   spaced\n\n{c} [r]\n\n[r]: https://example.org\n\n"),
            _ => format!("{level} [[T]] n{i}\n\n{a}\n\n%% {b} %%\n\n- on [[T]] {i}\n    - {c}\n\n"),
        }
    }
    /// What an edit in view text `before` → `after` took out, or put back.
    fn seen(&mut self, before: &str, after: &str) {
        let (a, b) = (marks(before), marks(after));
        for w in a.difference(&b) { self.gone.insert(w.clone()); }
        for w in b.difference(&a).filter(|w| !self.cut.contains(*w)) { self.gone.remove(w); }
    }
    fn settle(&mut self) { self.cx.update(|_| ()); self.cx.run_until_parked(); }

    fn open_card(&mut self) {
        if self.cards.len() >= 3 { return }
        let text = self.text();
        let routes = fdl_core::sections::read(&text);
        let scopes: Vec<ScopeKey> = routes.into_iter().filter(|r| r.role.routes()).map(|r| r.scope).collect();
        if scopes.is_empty() { return }
        let key = self.rng.pick(&scopes).clone();
        let (id, w) = (self.id.clone(), self.window);
        let hidden = if self.rng.chance(15) { 1 } else { 0 };
        let made = self.cx.update(|cx| { let peer = peer(&id, cx); w.update(cx, |_, window, cx| open_scope(&id, &key, hidden, peer, window, cx)).unwrap() });
        match made { Ok(e) => { self.counts.opened += 1; self.cards.push((e, false)); } Err(_) => self.counts.not_opened += 1 }
    }

    /// Something typed in view `e`, a card's or the tab's.
    fn edit(&mut self, e: &Entity<Editor>) -> String {
        let mut core = self.cx.update(|cx| e.read(cx).core.clone());
        let before = doc_text(&core.doc);
        let w = self.word("ty");
        let us: Vec<_> = core.units().into_iter().filter(|u| u.text && u.id != fdl_core::editor::core::TITLE).collect();
        if us.is_empty() { return "nothing to type in".into() }
        let u = *self.rng.pick(&us);
        let len = core.text_of(u.id).unwrap().len();
        let end = self.rng.chance(70);
        core.sel = Selection::caret(Pos::new(u.id, if end { len } else { 0 }));
        let say = |w: &str| if end { format!(" {w}") } else { format!("{w} ") };
        let what = match self.rng.below(20) {
            0 | 1 => { core.enter(); core.insert_text(&say(&w)); "line" }
            2 => { core.enter(); core.insert_text("## "); core.markdown_block_shortcut(); core.insert_text(&w); "heading" }
            3 => { core.enter(); core.insert_text(&format!("%% {w}")); "comment opened" }
            4 => { core.enter(); core.insert_text(&format!("[r]: https://e.org/{w}")); "definition" }
            5 => { core.select_all(); core.backspace(); core.insert_text(&w); "all replaced" }
            6 | 7 => { core.undo(); "undo" }
            8 => { core.redo(); "redo" }
            9 => { core.enter(); core.insert_text("- "); core.markdown_block_shortcut(); core.insert_text(&w); "item" }
            // (never into a word)
            10 => { core.sel = Selection::caret(Pos::new(u.id, 0)); core.backspace(); "joined" }
            _ => { core.insert_text(&say(&w)); "words" }
        };
        core.settle();
        let after = doc_text(&core.doc);
        for w in marks(&after) { self.cut.remove(&w); }
        self.seen(&before, &after);
        for w in marks(&before).difference(&marks(&after)) { self.cut.insert(w.clone()); }
        if !marks(&after).contains(&w) { self.gone.insert(w); }
        self.cx.update(|cx| e.update(cx, |e, _| e.core = core));
        format!("{what} {:?}", after.chars().take(60).collect::<String>())
    }

    /// What `f` writes is only in the sections typed in: every other line is there, byte for byte, in the order it was.
    fn save(&mut self, f: impl FnOnce(&mut Self)) -> Result<(), String> {
        let id = self.id.clone();
        let typed: BTreeSet<String> = self.cx.update(|cx| editors(&id, None).iter().filter(|e| e.read(cx).core.scope_typed()).flat_map(|e| { let c = &e.read(cx).core; let mut m = marks(&doc_text(&c.doc)); m.extend(c.scope_heading().into_iter().flat_map(|h| marks(&h.text.text))); m.extend(c.scope_filed().into_iter().flat_map(|f| f.was.iter()).flat_map(|b| marks(&doc_text(&fdl_core::model::Document { blocks: vec![b.clone()], ..Default::default() })))); m }).collect());
        // (and what is written in those sections since: a merge may put that in a conflict's record)
        let there = self.store.with(Some(&id), |s| s.load(&id)).unwrap();
        let mut typed = typed;
        self.cx.update(|cx| for e in editors(&id, None) { let c = &e.read(cx).core; if c.scope_typed() && let Some(Ok(p)) = c.scope_filed().map(|f| f.place(&there)) { 
            let own = marks(&doc_text(&fdl_core::model::Document { blocks: p.blocks(&there).unwrap().to_vec(), ..Default::default() }));
            // (an item with no word of its own is known by the heading above it)
            if own.is_empty() {
                let top = p.up.first().copied().unwrap_or(p.from) as usize;
                let from = there.blocks[..top].iter().rposition(|b| matches!(b.kind, crate::model::BlockKind::Heading { .. })).unwrap_or(0);
                typed.extend(there.blocks[from..].iter().map(|b| marks(&b.text.text)).find(|m| !m.is_empty()).unwrap_or_default());
            }
            typed.extend(own);
        } });
        // (what is typed in the day is saved with it, or by it)
        if CHANGED.with(|c| c.borrow().contains(&id)) && let Some((e, _)) = self.day.clone() { typed.extend(self.differs(&e).unwrap_or_default()); }
        if TAB_OWN.get() && let Some(t) = any_tab() { typed.extend(self.differs(&t).unwrap_or_default()); }
        // (a look may save the day, or what a closed one left to the tab: all of the page)
        let whole = CHANGED.with(|c| c.borrow().contains(&id)) && (self.day.is_some() || any_tab().is_some());
        typed.extend(self.late.iter().cloned());
        self.saved(typed, whole, f)
    }

    /// Whether the page as a view of all of it has it can't be written over `was` line by line.
    fn anew(&mut self, was: &str) -> bool {
        let e = self.day.iter().map(|d| d.0.clone()).chain(any_tab()).next();
        let doc = e.map(|e| self.cx.update(|cx| e.read(cx).core.whole().into_owned()));
        doc.is_some_and(|d| fdl_core::markdown::write_narrow(&d, &fdl_core::markdown::Options { original: Some(was), ..Default::default() }).is_none())
    }

    /// `save` of what has the words `typed`.
    fn saved(&mut self, typed: BTreeSet<String>, whole: bool, f: impl FnOnce(&mut Self)) -> Result<(), String> {
        let (was, id) = (self.text(), self.id.clone());
        self.counts.saves += 1;
        let mut afresh = whole && self.anew(&was);
        let read = self.store.with(Some(&id), |s: &mut Store| Ok(s.as_read(&id).map(|d| doc_text(&d)))).unwrap();
        let (outside, records) = (self.store.with(Some(&id), |s| Ok(s.changed_outside(&id))).unwrap(), self.records());
        f(self);
        self.settle();
        let now = self.text();
        if now == was { return Ok(()) }
        // (as it went out: a comment opened meanwhile, or what was taken out before)
        afresh |= whole && self.anew(&was);
        self.counts.written += 1;
        // (nor is what was written outside in the words the tab's page has another way: that is in a conflict's record)
        if outside && (whole || any_tab().is_some() || self.day.is_some()) && self.records() > records { self.counts.merged_with_the_tabs += 1; TAB_OWN.set(false); return Ok(()) }
        let lines: BTreeSet<&str> = now.lines().collect();
        let mut at = 0;
        for c in chunks(&was) {
            let m = marks(&c);
            if m.is_empty() { continue }
            let as_was = now[at..].find(c.trim_end_matches(['\r', '\n']));
            // (what is written outside may be beside what is typed, which knows nothing of it: line by line then)
            if m.is_disjoint(&typed) && (as_was.is_some() || !outside) {
                // (the last one gets a line break when something follows it, and loses none)
                let Some(i) = as_was else {
                    // (what a page says that can't be written line by line is written as any page is)
                    if afresh { self.counts.afresh += 1; return Ok(()) }
                    return self.fault(format!("not as it was: {c:?}\nrecords {records} to {} outside {outside} read {}\nwords {typed:?}\n---- was\n{was}\n---- now\n{now}", self.records(), read.unwrap_or_default()))
                };
                at += i + c.trim_end().len();
            } else { for l in c.lines().filter(|l| { let m = marks(l); !m.is_empty() && m.is_disjoint(&typed) }) { if !lines.contains(l) { if whole && outside && lines.iter().any(|n| plain(n) == plain(l)) { continue }
                if afresh { self.counts.afresh += 1; return Ok(()) }
                return self.fault(format!("line not as it was: {l:?}\n---- was\n{was}\n---- now\n{now}")) } } }
        }
        Ok(())
    }

    /// Something wrong that is no reason to stop: the words are looked for all the same.
    fn fault(&mut self, e: String) -> Result<(), String> { self.log.push(format!("WRONG: {}", e.lines().next().unwrap_or_default())); self.faults.push(e); Ok(()) }
    fn note(&mut self, r: Result<(), String>) { if let Err(e) = r { let _ = self.fault(e); } }

    fn records(&self) -> usize { let mut n = 0; self.store.each(|s| n += fdl_core::remote::cloud::conflict::load(&fdl_core::app_dirs::local_data_dir(), s.key(), "n.md").len()); n }

    /// The words of what page `e` has otherwise than its file was read, and of what is beside that.
    fn differs(&mut self, e: &Entity<Editor>) -> Option<BTreeSet<String>> {
        let id = self.id.clone();
        let doc = self.cx.update(|cx| e.read(cx).core.whole().into_owned());
        let read = self.store.with(Some(&id), |s: &mut Store| Ok(s.as_read(&id))).unwrap()?;
        let one = |b: &crate::model::Block| fdl_core::model::Document { blocks: vec![b.clone()], ..Default::default() };
        let said = |d: &fdl_core::model::Document| d.blocks.iter().map(|b| (fdl_core::markdown::write_file(&one(b), "", None), marks(&doc_text(&one(b))))).collect::<Vec<_>>();
        let (a, b) = (said(&read), said(&doc));
        let mut typed = BTreeSet::new();
        // (the blocks in both, in one order)
        let mut same = vec![vec![0u32; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() { for j in (0..b.len()).rev() { same[i][j] = if a[i].0 == b[j].0 { same[i + 1][j + 1] + 1 } else { same[i + 1][j].max(same[i][j + 1]) }; } }
        let mut more = |x: &[(String, BTreeSet<String>)], i: usize| {
            // (what comes in is in the part of the words around it)
            typed.extend(x[i].1.iter().chain(x[..i].iter().rev().find(|b| !b.1.is_empty()).into_iter().flat_map(|b| &b.1)).chain(x[i + 1..].iter().find(|b| !b.1.is_empty()).into_iter().flat_map(|b| &b.1)).cloned());
        };
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i].0 == b[j].0 { (i, j) = (i + 1, j + 1); }
            else if j == b.len() || i < a.len() && same[i + 1][j] >= same[i][j + 1] { more(&a, i); i += 1; } else { more(&b, j); j += 1; }
        }
        // (of blocks that changed places, which were moved is not to be told)
        let both: Vec<(usize, usize)> = a.iter().enumerate().filter(|(_, x)| !x.1.is_empty()).filter_map(|(i, x)| Some((i, b.iter().position(|y| y.0 == x.0)?))).collect();
        for &(i, j) in &both { if both.iter().any(|&(k, l)| (k < i) != (l < j) && k != i) { typed.extend(a[i].1.iter().cloned()); } }
        Some(typed)
    }

    /// `f` writes page `e` whole: only what is not as the file had it.
    fn save_whole(&mut self, e: &Entity<Editor>, f: impl FnOnce(&mut Self)) -> Result<(), String> {
        let Some(typed) = self.differs(e) else { f(self); self.settle(); return Ok(()) };
        self.counts.wholes += 1;
        if std::env::var_os("FDL_FUZZ_TRACE").is_some() { let doc = self.cx.update(|cx| e.read(cx).core.whole().into_owned()); println!("  whole save, file {:?}\n    of {}", self.text(), doc_text(&doc)); }
        self.saved(typed, true, f)
    }

    /// The save of the tab that is on another thread, taken back (`Workspace::land_save_job`).
    fn land(&mut self) -> Result<(), String> {
        let Some((w, generation, doc)) = self.job.take() else { return Ok(()) };
        let (id, store) = (self.id.clone(), self.store.clone());
        let done = store.with(Some(&id), |s| s.save_done(w)).map_err(|e| format!("{e:#}"))?;
        let Some(t) = any_tab() else { return Ok(()) };
        let clean = self.cx.update(|cx| t.read(cx).core.generation) == generation;
        self.log.push(format!("the tab's save landed, {} (clean {clean})", if done.is_some() { "written" } else { "not" }));
        if done.is_none() { UNSAVED_TAB.set(true); return self.save_tab() }
        if clean { UNSAVED_TAB.set(false); TAB_OWN.set(false); }
        self.cx.update(|cx| { if !clean { page_saved_as(&id, &doc, cx); } page_saved(&id, clean, cx); if let Ok(Some(m)) = store.with(Some(&id), |s| Ok(s.take_outside_merge(&id))) { (TABS.merged)(&id, m, cx); } });
        self.settle();
        Ok(())
    }

    /// The tab's autosave (`Workspace::autosave`): written on another thread, and landed some steps later.
    fn start_job(&mut self) -> Result<(), String> {
        let Some(t) = any_tab().filter(|_| UNSAVED_TAB.get() && self.job.is_none()) else { return Ok(()) };
        let (id, store) = (self.id.clone(), self.store.clone());
        self.cx.update(|cx| before_saving(&id, std::slice::from_ref(&t), cx));
        let (doc, generation) = self.cx.update(|cx| { let c = &t.read(cx).core; (c.doc.clone(), c.generation) });
        let Some(mut job) = store.with(Some(&id), |s| Ok(s.save_job(&id, move || Some(doc)))).unwrap() else { return self.save_tab() };
        let of = self.cx.update(|cx| t.read(cx).core.doc.clone());
        job.prepare();
        if !store.with(Some(&id), |s| Ok(s.save_job_ready(&mut job))).unwrap() { return self.save_tab() }
        self.counts.jobs += 1;
        self.save_whole(&t, move |w| w.job = Some((job.run(), generation, of)))
    }

    /// The tab's own save (`Workspace::flush`): the one on its way lands first.
    fn save_tab(&mut self) -> Result<(), String> {
        self.land()?;
        let Some(t) = any_tab().filter(|_| UNSAVED_TAB.get()) else { return Ok(()) };
        let id = self.id.clone();
        let store = self.store.clone();
        self.cx.update(|cx| before_saving(&id, std::slice::from_ref(&t), cx));
        let of = t.clone();
        self.save_whole(&of, |w| {
            let failed = w.cx.update(|cx| {
                let doc = t.read(cx).core.doc.clone();
                let r = store.with(Some(&id), |s| s.save_editor_naming_later_since(&id, &doc, None));
                if let Err(e) = &r { return Some(format!("{e:#}")) }
                UNSAVED_TAB.set(false);
                page_saved(&id, true, cx);
                if let Ok(Some(m)) = store.with(Some(&id), |s| Ok(s.take_outside_merge(&id))) { (TABS.merged)(&id, m, cx); }
                None
            });
            if let Some(e) = failed { w.log.push(format!("  the tab's save failed: {e}")); }
        })?;
        if !UNSAVED_TAB.get() { TAB_OWN.set(false); }
        Ok(())
    }

    /// The day's save, `Ctrl+S` or in its time.
    fn save_day(&mut self) -> Result<(), String> {
        let Some((e, due)) = &mut self.day else { return Ok(()) };
        *due = false;
        let (e, id) = (e.clone(), self.id.clone());
        self.save_whole(&e.clone(), move |w| w.cx.update(|cx| { save(&id, &e, cx); }))
    }

    /// Ctrl+S in card `e`, saved just now: its lines edited here linted, in its section and nowhere else.
    fn lint_card(&mut self, e: &Entity<Editor>) -> Result<(), String> {
        let id = self.id.clone();
        let done = self.cx.update(|cx| {
            let job = e.read(cx).section_job(cx)?;
            let l = job.run();
            Some(e.update(cx, |e, cx| e.take_section(&job, &l, cx)))
        });
        match done { Some(Ok(true)) => {} Some(Err(_)) => { self.counts.lint_refused += 1; return Ok(()) } _ => return Ok(()) }
        self.counts.linted += 1;
        self.log.push("  linted".into());
        self.cx.update(|cx| mirror(&id, e, cx));
        self.save(|w| w.cx.update(|cx| { save(&id, e, cx); }))
    }

    /// The library moved: whoever has to looks at the file.
    fn look(&mut self) -> Result<(), String> {
        let id = self.id.clone();
        self.store.list();
        self.save(|w| w.cx.update(|cx| look(&id, cx)))?;
        if tab(true).is_empty() { return Ok(()) }
        if UNSAVED_TAB.get() { return self.save_tab() }
        let id = self.id.clone();
        let store = self.store.clone();
        self.cx.update(|cx| if let Ok(Some(doc)) = store.with(Some(&id), |s| s.refresh_external(&id)) {
            let core = Core::new(doc);
            for e in any_tab().into_iter().chain(editors(&id, None)) { e.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
        });
        self.settle();
        Ok(())
    }

    /// The other program writes the file.
    fn outside(&mut self) -> String {
        let was = self.text();
        let crlf = was.contains("\r\n");
        let front = if was.starts_with("---") { was.find("---\r\n").or(was.find("---\n")).and_then(|_| { let i = was[3..].find("\n---")? + 3; was[i + 1..].find('\n').map(|k| i + 1 + k + 1) }).unwrap_or(0) } else { 0 };
        let norm = was[front..].replace("\r\n", "\n");
        let mut all = chunks(&norm);
        let i = self.rng.below(all.len());
        let w = self.word("ou");
        let what = match self.rng.below(12) {
            0..=3 => { let c = &mut all[i]; let t = c.trim_end().len(); c.insert_str(t, &format!("\n\n{w}")); if !c.ends_with('\n') { c.push('\n'); } "a paragraph" }
            4 => { let c = &mut all[i]; let mut ls: Vec<String> = c.split('\n').map(str::to_string).collect(); let k = self.rng.below(ls.len()); if !ls[k].trim().is_empty() && !ls[k].starts_with('[') && !ls[k].starts_with("%%") && !ls[k].starts_with('#') { ls[k].push_str(&format!(" {w}")); } *c = ls.join("\n"); "words on a line" }
            5 | 6 => { let c = &mut all[i]; self.bin.push((c.clone(), String::new())); if c.starts_with('#') { let e = c.find('\n').unwrap_or(c.len()); c.insert_str(e, &format!(" {w}")); self.bin.last_mut().unwrap().1 = c.clone(); } "a heading renamed" }
            7 => { if all.len() > 2 { let c = all.remove(i); self.bin.push((c, String::new())); } "a section deleted" }
            8 => { let j = self.rng.below(all.len()); if !all.iter().any(|c| !c.ends_with('\n')) { all.swap(i, j); } "two sections swapped" }
            9 | 10 => match self.bin.pop() {
                // as it was, where it was renamed; or the one deleted again
                Some((old, new)) if !new.is_empty() => { if let Some(c) = all.iter_mut().find(|c| **c == new) { *c = old; } "a name put back" }
                Some((old, _)) => { let old = if old.ends_with('\n') { old } else { old + "\n" }; if all.last().is_some_and(|c| !c.ends_with('\n')) { all.last_mut().unwrap().push('\n'); } all.insert(i.max(1).min(all.len()), old); "a section put back" }
                None => "nothing",
            },
            _ => { let s = format!("## [[T]] {w}\n\nwritten outside, {w}\n\n"); if !all[i].ends_with('\n') { all[i].push('\n'); } all.insert(i + 1, s); "a new section" }
        };
        let new = all.concat();
        let new = format!("{}{}", &was[..front], if crlf { new.replace('\n', "\r\n") } else { new });
        self.seen(&was, &new);
        if !marks(&new).contains(&w) { self.gone.insert(w); }
        vfs::write(&self.file, &new).unwrap();
        self.counts.outside += 1;
        what.into()
    }

    fn step(&mut self) -> Result<(), String> {
        self.counts.steps += 1;
        let id = self.id.clone();
        let what = match self.rng.below(28) {
            0..=7 if !self.cards.is_empty() => {
                let i = self.rng.below(self.cards.len());
                let e = self.cards[i].0.clone();
                let s = self.edit(&e);
                self.cx.update(|cx| mirror(&id, &e, cx));
                self.cards[i].1 = true;
                let c = self.cx.update(|cx| { let c = &e.read(cx).core; (c.scope_lost().is_some(), c.scope_apart()) });
                format!("card {i} (lost, apart: {c:?}): {s}")
            }
            8..=10 if !self.cards.is_empty() => {
                let i = self.rng.below(self.cards.len());
                self.cards[i].1 = false;
                let e = self.cards[i].0.clone();
                self.log.push(format!("save of card {i}"));
                self.save(|w| w.cx.update(|cx| { save(&id, &e, cx); }))?;
                if self.rng.chance(40) { self.lint_card(&e)?; }
                // (the caret left it)
                if self.rng.chance(50) { self.cx.update(|cx| e.update(cx, |e, _| if !e.core.scope_typed() { e.core.end_scope() })); }
                "saved".into()
            }
            11..=14 => self.outside(),
            15 | 16 => { self.log.push("look".into()); self.look()?; "looked".into() }
            17 => {
                let Some(t) = tab(true).pop() else { return Ok(()) };
                self.counts.tab += 1;
                let s = self.edit(&t);
                UNSAVED_TAB.set(true);
                TAB_OWN.set(true);
                self.cx.update(|cx| { let core = t.read(cx).core.clone(); for e in editors(&id, None) { e.update(cx, |e, cx| e.receive_document(&core, cx)); } });
                format!("tab: {s}")
            }
            18 => { if self.rng.chance(50) { self.start_job()?; "the tab's save on its way".into() } else { self.save_tab()?; "the tab's save".into() } }
            19 => {
                if any_tab().is_some() {
                    // (a page is saved before another comes to the front: `Workspace::activate_tab`)
                    self.save_tab()?;
                    if UNSAVED_TAB.get() { return Ok(()) }
                    if self.rng.chance(50) { TAB.with(|t| { let mut t = t.borrow_mut(); let t = t.as_mut().unwrap(); t.front = !t.front; }); let _ = &self.look()?; "the tab to the front or behind".into() }
                    else {
                        let t = TAB.with(|t| t.borrow_mut().take());
                        self.cx.update(|cx| if editors(&id, None).is_empty() { store(cx).unwrap().forget_loaded(&id); });
                        drop(t);
                        "the tab closed".into()
                    }
                } else {
                    let (w, s) = (self.window, self.store.clone());
                    let t = self.cx.update(|cx| {
                        let peer = peer(&id, cx);
                        let doc = s.load_for_edit(&id, peer.is_some()).unwrap();
                        let core = peer.map(|p| p.read(cx).core.clone());
                        let waits = unsaved(&id, cx);
                        let e = w.update(cx, |_, window, cx| made(&id, doc, window, cx)).unwrap();
                        e.update(cx, |e, cx| { e.markdown = true; e.core.markdown = true; if let Some(c) = &core { e.receive_document(c, cx); } });
                        UNSAVED_TAB.set(waits);
                        e
                    });
                    TAB.with(|x| *x.borrow_mut() = Some(Tab { editor: t, front: self.rng.chance(60) }));
                    "a tab opened".into()
                }
            }
            21 => { self.land()?; "landed".into() }
            22 | 23 if self.day.is_some() => {
                let e = self.day.as_ref().unwrap().0.clone();
                self.counts.day += 1;
                let s = self.edit(&e);
                TAB_OWN.set(true);
                self.day.as_mut().unwrap().1 = true;
                self.cx.update(|cx| mirror(&id, &e, cx));
                format!("day: {s}")
            }
            24 if self.day.is_some() => { self.save_day()?; "the day's save".into() }
            25 => match self.day.take() {
                // (left: saved if it is due, then let go of, as `days::retire` does)
                Some((e, due)) => {
                    if due && self.rng.chance(70) { self.day = Some((e.clone(), due)); self.save_day()?; self.day = None; }
                    if self.rng.chance(60) { let of = e.clone(); self.save_whole(&e, move |w| w.cx.update(|cx| close(&id, &of, cx)))?; drop(e); } else { self.save_whole(&e.clone(), move |_| drop(e))?; }
                    "the day closed".into()
                }
                None => {
                    let w = self.window;
                    let e = self.cx.update(|cx| { let peer = peer(&id, cx); w.update(cx, |_, window, cx| open_beside(&id, peer, window, cx)).unwrap() }).map_err(|e| format!("the day does not open: {e:#}"))?;
                    self.day = Some((e, false));
                    "a day opened".into()
                }
            },
            20 if !self.cards.is_empty() => {
                let i = self.rng.below(self.cards.len());
                let (e, pending) = self.cards.remove(i);
                if let Some((_, _, doc)) = &self.job {
                    // (what that save writes and was taken out since is taken out by the card's)
                    let sent = marks(&doc_text(doc));
                    let words = self.cx.update(|cx| { let c = &e.read(cx).core; if !c.scope_typed() { return BTreeSet::new() } let here = marks(&doc_text(&c.whole())); marks(&doc_text(&c.doc)).into_iter().chain(c.scope_filed().into_iter().flat_map(|f| marks(&doc_text(&fdl_core::model::Document { blocks: f.was.to_vec(), ..Default::default() })))).chain(sent.difference(&here).cloned()).collect() });
                    self.late.extend(words);
                }
                if self.rng.chance(50) {
                    if pending && self.rng.chance(70) { self.save(|w| w.cx.update(|cx| { save(&id, &e, cx); }))?; }
                    self.log.push(format!("card {i} closed"));
                    self.save(|w| w.cx.update(|cx| close(&id, &e, cx)))?;
                    drop(e);
                } else { self.log.push(format!("card {i} dropped")); self.save(move |_| drop(e))?; }
                // (what it had and could not be written is the tab's now)
                if let Some(t) = any_tab() && !marks(&self.cx.update(|cx| doc_text(&t.read(cx).core.doc))).is_subset(&marks(&self.text())) { TAB_OWN.set(true); }
                "gone".into()
            }
            _ => { self.open_card(); format!("{} cards", self.cards.len()) }
        };
        self.settle();
        // (`FDL_FUZZ_TRACE`: a word to say after each step where it is)
        if let Ok(w) = std::env::var("FDL_FUZZ_TRACE") {
            let views = self.cx.update(|cx| self.cards.iter().map(|(e, _)| { let c = &e.read(cx).core; format!("{}{}{}", if marks(&doc_text(&c.doc)).contains(&w) { "doc " } else if marks(&doc_text(&c.whole())).contains(&w) { "page " } else { "- " }, if c.scope_typed() { "typed " } else { "" }, if c.in_step() { "" } else { "out" }) }).collect::<Vec<_>>());
            let whole = self.cx.update(|cx| any_tab().into_iter().chain(self.day.iter().map(|d| d.0.clone())).map(|e| marks(&doc_text(&e.read(cx).core.doc)).contains(&w)).collect::<Vec<_>>());
            println!("{what}\n      {w}: file {}, cards {views:?}, tab and day {whole:?} (front {}, unsaved {})", marks(&self.text()).contains(&w), !tab(true).is_empty(), UNSAVED_TAB.get());
        }
        self.log.push(what);
        Ok(())
    }

    /// What waited for the tab's save on another thread is written.
    fn wait(&mut self) -> Result<(), String> { self.land()?; self.save(|w| { w.cx.executor().advance_clock(std::time::Duration::from_millis(100)); w.cx.run_until_parked(); })?; self.late.clear(); Ok(()) }

    /// Nothing is going on: all that can be is saved, and every view shows what the file has.
    fn quiet(&mut self) -> Result<(), String> {
        // (a page behind with no card of it is looked at when it comes to the front)
        if self.cards.is_empty() && self.day.is_none() { TAB.with(|t| if let Some(t) = t.borrow_mut().as_mut() { t.front = true }); }
        for _ in 0..3 { self.wait()?; self.save_day()?; self.look()?; self.save_tab()?; }
        // (cut down outside to little of what it was, it is held back until it is said that it is to be so)
        if self.store.shrunk(&self.id).is_some() { self.counts.guarded += 1; self.store.with(Some(&self.id), |s| { s.accept_file(&self.id); Ok(()) }).unwrap(); self.look()?; self.save_tab()?; }
        self.look()?;
        let id = self.id.clone();
        let file = self.text();
        let read = self.store.with(Some(&id), |s: &mut Store| Ok(s.as_read(&id))).unwrap();
        let views: Vec<Entity<Editor>> = any_tab().into_iter().chain(self.day.iter().chain(&self.cards).map(|c| c.0.clone())).collect();
        let Some(read) = read else { return if views.is_empty() { Ok(()) } else { Err("what the views were read from is forgotten".into()) } };
        if self.store.with(Some(&id), |s| Ok(s.changed_outside(&id))).unwrap() { return Err(format!("the file is not what was read:\n{file}")) }
        let has = doc_text(&read);
        for e in views {
            let (step, typed, lost, page) = self.cx.update(|cx| { let e = e.read(cx); (e.core.in_step(), e.core.scope_typed(), e.core.scope_lost().is_some(), doc_text(&e.core.whole())) });
            if lost { self.counts.lost += 1; continue }
            if !step { self.counts.held += 1; continue }
            if typed && any_tab().as_ref() != Some(&e) && self.day.as_ref().is_none_or(|d| d.0 != e) { return Err(format!("typed and not saved: {page}")) }
            self.counts.compared += 1;
            if page != has {
                // Some of what is typed can't be said in Markdown (a line of spaces, a mark that is read as something else): the words are.
                if marks(&page) != marks(&has) { return Err(format!("a view shows\n{page}\nof\n{has}")) }
                self.counts.unsaid += 1;
            }
        }
        Ok(())
    }

    /// Every word that nobody took out is in the file, a view, a recovery copy or a conflict record.
    fn somewhere(&mut self) -> Result<(u64, u64), String> {
        let mut has = marks(&self.text());
        let views: Vec<Entity<Editor>> = any_tab().into_iter().chain(self.day.iter().chain(&self.cards).map(|c| c.0.clone())).collect();
        self.cx.update(|cx| for e in views { let c = &e.read(cx).core; has.extend(marks(&if c.in_step() { doc_text(&c.whole()) } else { doc_text(&c.doc) })); });
        let (mut copies, mut n, mut records) = (String::new(), 0, 0);
        self.store.each(|s| {
            for e in vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten() { n += 1; copies.push_str(&vfs::read_to_string(e.path()).unwrap()); }
            for (_, c) in fdl_core::remote::cloud::conflict::load(&fdl_core::app_dirs::local_data_dir(), s.key(), "n.md") { records += 1; has.extend(marks(&String::from_utf8_lossy(&c.theirs))); }
        });
        has.extend(marks(&copies));
        let missing: Vec<&String> = self.all.iter().filter(|w| !self.gone.contains(*w) && !has.contains(*w)).collect();
        if missing.is_empty() { Ok((n, records)) } else { Err(format!("nowhere: {missing:?}\n---- file\n{}\n---- copies\n{copies}", self.text())) }
    }

    /// All is saved and closed, and the words are looked for: Err only of those that are nowhere.
    fn end(&mut self) -> Result<(), String> {
        let r = self.quiet();
        self.note(r);
        let r = self.save(|w| w.cx.update(|cx| save_open(cx).unwrap()));
        self.note(r);
        let id = self.id.clone();
        for (e, _) in std::mem::take(&mut self.cards) { if self.rng.chance(50) { self.cx.update(|cx| close(&id, &e, cx)); } drop(e); self.settle(); }
        let r = self.save_tab();
        self.note(r);
        if let Some((e, _)) = self.day.take() { self.cx.update(|cx| close(&id, &e, cx)); drop(e); self.settle(); }
        TAB.with(|t| t.borrow_mut().take());
        self.settle();
        self.counts.looked += 1;
        let (n, records) = self.somewhere()?;
        (self.counts.copies, self.counts.records) = (self.counts.copies + n, self.counts.records + records);
        Ok(())
    }
}

fn run(seed: u64, steps: usize, cx: &mut gpui::TestAppContext, counts: &mut Counts) -> Result<(), String> {
    let dir = vfs::TestDir::new("quiet-linked-fuzz");
    vfs::create_dir_all(dir.join(".obsidian")).unwrap();
    vfs::write(dir.join("T.md"), "").unwrap();
    let file = dir.join("n.md");
    vfs::write(&file, "").unwrap();
    TAB.with(|t| t.borrow_mut().take());
    UNSAVED_TAB.set(false);
    TAB_OWN.set(false);
    CHANGED.with(|c| c.borrow_mut().clear());
    UNSAVED.with(|c| c.borrow_mut().clear());
    TEST_HOST.set(Some(&TABS));
    let window = cx.add_window(|_, _| Nothing);
    let mut w = World { window, _dir: dir, file, store: SharedStore::with_top_folders(TopFolders::transient()), id: String::new(), cards: vec![], rng: Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1), n: 0, gone: Default::default(), all: Default::default(), cut: Default::default(), bin: vec![], log: vec![], counts, cx, day: None, job: None, late: BTreeSet::new(), faults: vec![] };
    let page = w.page();
    vfs::write(&w.file, &page).unwrap();
    w.gone = w.all.difference(&marks(&page)).cloned().collect();
    let mut tops = TopFolders::transient();
    tops.add(&w._dir).unwrap();
    w.store = SharedStore::with_top_folders(tops);
    w.id = w.store.list().iter().find(|e| e.meta.rel == "n.md").unwrap().id.clone();
    let store = w.store.clone();
    w.cx.update(|cx| cx.set_global(store));
    // (looked at after each step where one seed is run, to see which it was)
    let one = std::env::var_os("FDL_FUZZ_SEED").is_some();
    let mut lost = Ok(());
    for n in 0..steps {
        let r = w.step();
        w.note(r);
        if n % 15 == 14 { w.log.push("quiet".into()); let r = w.quiet(); w.note(r); }
        if one || n % 15 == 14 { lost = w.somewhere().map(|_| ()); if lost.is_err() { w.log.push(format!("^ after step {n}")); break } }
    }
    if lost.is_ok() { w.log.push("the end".into()); lost = w.end(); }
    if lost.is_err() { w.counts.nowhere += 1; }
    let r = match (lost, std::mem::take(&mut w.faults)) {
        (Ok(()), f) if f.is_empty() => Ok(()),
        (Ok(()), f) => Err(format!("(no word is nowhere) {}", f.join("\n-- and\n"))),
        (Err(e), f) => Err(format!("{e}\n-- before that\n{}", f.join("\n-- and\n"))),
    };
    let views = w.cx.update(|cx| any_tab().iter().chain(w.cards.iter().map(|c| &c.0)).map(|e| { let c = &e.read(cx).core; format!("lost {:?} apart {} typed {}: {}", c.scope_lost(), c.scope_apart(), c.scope_typed(), doc_text(&c.doc)) }).collect::<Vec<_>>().join("\n  "));
    let r = r.map_err(|e| format!("seed {seed}: {e}\nviews:\n  {views}\nlast steps:\n  {}\n---- first\n{page}", w.log.iter().rev().take(if one { 500 } else { 12 }).rev().cloned().collect::<Vec<_>>().join("\n  ")));
    w.cards.clear();
    w.day = None;
    w.job = None;
    super::AFTER.with(|a| a.borrow_mut().clear());
    TAB.with(|t| t.borrow_mut().take());
    let _ = w.window.update(w.cx, |_, window, _| window.remove_window());
    w.settle();
    let mut own = vec![];
    w.store.each(|s| own.push(s.copies_folder()));
    TEST_HOST.set(None);
    for d in own { if let Some(d) = d.parent() { let _ = vfs::remove_dir_all(d); } }
    r
}

#[gpui::test]
fn cards_a_tab_and_another_program_lose_nothing(cx: &mut gpui::TestAppContext) {
    let num = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let seeds = match num("FDL_FUZZ_SEED") { Some(s) => s..s + 1, None => { let from = num("FDL_FUZZ_FROM").unwrap_or(0); from..from + num("FDL_FUZZ_SEEDS").unwrap_or(60) } };
    let steps = num("FDL_FUZZ_STEPS").unwrap_or(45) as usize;
    let (mut counts, mut fails) = (Counts::default(), vec![]);
    let n = seeds.end - seeds.start;
    for seed in seeds {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(seed, steps, cx, &mut counts)));
        match r { Ok(Ok(())) => {} Ok(Err(e)) => fails.push(e), Err(e) => { fails.push(format!("seed {seed}: {}", e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default())); break } }
    }
    println!("{n} seeds, {counts:?}\nof {n} runs {} had their words looked for at the end; some were nowhere in {}", counts.looked, counts.nowhere);
    let which = fails.iter().map(|f| f.lines().next().unwrap_or_default().chars().take(80).collect::<String>()).collect::<Vec<_>>().join("\n  ");
    assert!(fails.is_empty(), "{} of {n} seeds fail:\n  {which}\n{}", fails.len(), fails.iter().take(4).cloned().collect::<Vec<_>>().join("\n========\n"));
}

/// Runs that failed once: a heading typed in one of two views of a section that were both refused, both saved after, the section changed
/// outside meanwhile (the views lost what is under the heading, so a tab's save would have taken it out of the file); a card closed while
/// the tab's save was on its way; a heading typed in another view, taken out of the page with a refused card; a refused card of one of two alike,
/// which the file and the page took for different ones; a tab's save that took a card for gone by an old record of the file, and wrote what was there
/// before it (201330); one of two cards of an item closed, its words saved with the other's and taken out again by the tab (301134);
/// a card closed while the tab's save was on its way, all of it saved by the tab after that, and taken out of the tab's page as not to be placed (500139, 500578);
/// a card with a `%%` open in it, refused, that took the place of every section after it in the others' page once saved, as what followed it
/// was called otherwise by then (300206); an item said to be saved with the section around it, which had an older one of it (704710);
/// the same `%%` taking the sections after it out of the file (902262); a heading's part taken out with a refused card, where another view of it does not
/// show its end (1007201); a card closed after a tab that had its page, saved over what was written outside meanwhile (1005301);
/// what is under a heading typed in a card, no one's once another card of the section was typed in (1009980); two refused
/// cards of a section saved, the views left with less than the file has (1101134); a heading under a line that was a list item, written once more with each
/// save (1104992); a lost card with a `%%` opened in it, taking the sections after it out of the page with it (5005493, 6006255);
/// a refused card that does not show the section's last block, another written after that one: its save had the new one in the place of the old (20004472).
#[gpui::test]
fn runs_that_failed_once(cx: &mut gpui::TestAppContext) {
    for seed in [70935, 72339, 200343, 201330, 202370, 202445, 300206, 301134, 500139, 500578, 704710, 902262, 904641, 1005301, 1007201, 1009980, 1101134, 1104992, 5005004, 5005493, 6006255, 20004472] { if let Err(e) = run(seed, 110, cx, &mut Counts::default()) { panic!("{e}") } }
}

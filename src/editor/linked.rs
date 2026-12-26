//! A library document edited inside another view: a 数据库's 记录详情 note (`table::notes`), a
//! 嵌入's preview (`embed.rs`). Each is a whole `Editor` of that document, one document with the
//! windows' pages showing it and with every other such view (#488), saved through the library as
//! any page is.

use gpui::*;
use crate::editor::view::Editor;
use crate::shared_store::SharedStore;

/// What these views ask of the windows (`Workspace::host_views`, given at the start): the editors
/// of the windows' pages showing a document, and a change to one followed in them.
pub struct Host {
    pub showing: fn(&str, &mut App) -> Vec<Entity<Editor>>,
    pub mirror: fn(&str, &fdl_core::editor::core::Core, &mut App),
    /// A save here met a change made outside: every view of the page takes the merge, and its bars come up.
    pub merged: fn(&str, crate::store::OutsideMerge, &mut App),
    /// The page's conflict bars, brought up to date in every view of it.
    pub bars: fn(&str, &mut App),
    /// A pick on one of them in this editor.
    pub pick: fn(&str, &Entity<Editor>, std::path::PathBuf, crate::editor::conflict_bar::Keep, &mut App),
    /// Recovery copies may just have been made of the page's text: told of.
    pub copies: fn(&str, &mut App),
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

thread_local! {
    /// Every such view's editor, by document id.
    static OPEN: std::cell::RefCell<Vec<(String, WeakEntity<Editor>)>> = Default::default();
    /// The pages whose last save from here failed: the edits are only in their editors.
    static UNSAVED: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
    /// `save_open` is at it.
    static LEAVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pages edited in one since it was last saved, those above among them.
    static CHANGED: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

/// The views' editors of document `id`, but `but`.
pub(crate) fn editors(id: &str, but: Option<&Entity<Editor>>) -> Vec<Entity<Editor>> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|(_, e)| e.upgrade().is_some());
        o.iter().filter(|(i, _)| i == id).filter_map(|(_, e)| e.upgrade()).filter(|e| Some(e) != but).collect()
    })
}

fn showing(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { HOST.get().map(|h| (h.showing)(id, cx)).unwrap_or_default() }

fn store(cx: &App) -> Option<SharedStore> { cx.has_global::<SharedStore>().then(|| cx.global::<SharedStore>().clone()) }

/// Document `id` in an editor of its own, shown inside another view: its live state and save
/// baseline when it is open elsewhere already.
pub(crate) fn open(id: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Editor>> {
    let store = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?;
    let peer = showing(id, cx).into_iter().chain(editors(id, None)).next();
    let doc = store.load_for_edit(id, peer.is_some())?;
    let meta = store.listed(|tops| tops.iter().flat_map(|r| &r.1).find(|e| e.id == id).map(|e| e.meta.clone()));
    let editor = cx.new(|cx| {
        let mut e = Editor::new(doc, meta.as_ref().map_or_else(crate::time::now, |m| m.modified), Default::default(), window, cx);
        if let Some(m) = &meta { e.created = m.created; e.markdown = m.markdown; e.core.markdown = m.markdown; }
        e.doc_id = id.to_string();
        // shown narrow, in a panel or a card: no outline beside the text
        e.cat_pinned = false;
        e
    });
    if let Some(p) = peer { let core = p.read(cx).core.clone(); editor.update(cx, |e, cx| e.receive_document(&core, cx)); }
    OPEN.with(|o| o.borrow_mut().push((id.to_string(), editor.downgrade())));
    // Dropped with what showed it (its tab closed, another page opened there), `close` never called.
    let of = id.to_string();
    cx.observe_release(&editor, move |e, cx| if CHANGED.with(|c| c.borrow().contains(&of)) { let (id, doc) = (of.clone(), e.core.doc.clone()); cx.defer(move |cx| dropped(&id, &doc, cx)); }).detach();
    bars_soon(id, cx);
    copies_soon(id, cx);
    Ok(editor)
}

/// What the windows do for page `id` once this update is done: the one these views are in is being updated now.
fn later(id: &str, cx: &mut App, f: impl FnOnce(&Host, &str, &mut App) + 'static) { let id = id.to_string(); if HOST.get().is_some() { cx.defer(move |cx| if let Some(h) = HOST.get() { f(h, &id, cx) }) } }

fn bars_soon(id: &str, cx: &mut App) { later(id, cx, |h, id, cx| (h.bars)(id, cx)) }

/// (as the app goes they wait for the next time it runs, or the page's next opening: a toast now is seen by no one)
fn copies_soon(id: &str, cx: &mut App) { if !LEAVING.get() { later(id, cx, |h, id, cx| (h.copies)(id, cx)) } }

/// A pick on a conflict's bar in `editor`, which shows page `id`.
pub(crate) fn pick(id: &str, editor: &Entity<Editor>, record: std::path::PathBuf, keep: crate::editor::conflict_bar::Keep, cx: &mut App) {
    let editor = editor.clone();
    later(id, cx, move |h, id, cx| (h.pick)(id, &editor, record, keep, cx));
}

/// `editor` changed: the windows and the other views showing its document follow at once.
pub(crate) fn mirror(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    CHANGED.with(|c| c.borrow_mut().insert(id.to_string()));
    let core = editor.read(cx).core.clone();
    if let Some(host) = HOST.get() { (host.mirror)(id, &core, cx) }
    for e in editors(id, Some(editor)) { e.update(cx, |e, cx| e.receive_document(&core, cx)); }
}

/// Write `editor`'s document now; the library's lists follow. A file named after its title moves
/// with a new one: the returned row says where it is.
pub(crate) fn save(id: &str, editor: &Entity<Editor>, cx: &mut App) -> Option<crate::table::NoteSaved> {
    let store = store(cx)?;
    let doc = editor.read(cx).core.doc.clone();
    match store.with(Some(id), |s| s.save_editor(id, &doc)) {
        Ok(meta) => {
            saved_now(id);
            // changed outside since it was read: the save merged the two, every view of it takes the merge,
            // and where both changed the same words its bar comes up, as when a window saves
            if let Ok(Some(m)) = store.with(Some(id), |s| Ok(s.take_outside_merge(id))) {
                if HOST.get().is_some() { later(id, cx, move |h, id, cx| (h.merged)(id, m, cx)); }
                else if let Some(d) = &m.doc { editor.update(cx, |e, cx| e.receive_external(d, cx)); }
            }
            copies_soon(id, cx);
            editor.update(cx, |e, _| e.modified = meta.modified);
            let saved = crate::table::NoteSaved { id: id.to_string(), title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text().into(), meta };
            store.update_listed(id, |e| { (e.title, e.icon, e.body) = (saved.title.clone(), saved.icon.clone(), saved.body.clone()); e.meta.rel = saved.meta.rel.clone(); e.meta.modified = saved.meta.modified; });
            Some(saved)
        }
        Err(e) => {
            log::error!("保存失败 {id}: {e:#}");
            // Nothing is given up: the text stays in the editor and is tried again while it is shown (a
            // file cut down outside, until it is whole again or its bar is answered: `Store::shrunk`).
            let (first, id, ed) = (UNSAVED.with(|u| u.borrow_mut().insert(id.to_string())), id.to_string(), editor.downgrade());
            bars_soon(&id, cx);
            if first { cx.spawn(async move |cx| loop {
                cx.background_executor().timer(crate::store::SHRUNK_WAIT + std::time::Duration::from_millis(500)).await;
                let Some(ed) = ed.upgrade() else { break };
                if !cx.update(|cx| UNSAVED.with(|u| u.borrow().contains(&id)) && save(&id, &ed, cx).is_none()) { break }
            }).detach(); }
            None
        }
    }
}

fn saved_now(id: &str) -> bool { let u = UNSAVED.with(|u| u.borrow_mut().remove(id)); CHANGED.with(|c| c.borrow_mut().remove(id)) || u }

/// The app is quitting, or a window closing: every page edited in such a view is written now, not a moment later, and
/// one that can't be is a recovery copy. An error when one can be neither: only its editor has the text.
pub(crate) fn save_open(cx: &mut App) -> anyhow::Result<()> {
    let Some(store) = store(cx) else { return Ok(()) };
    let mut ids: Vec<String> = CHANGED.with(|c| c.borrow().iter().cloned().collect());
    ids.sort();
    let mut failed = None;
    LEAVING.set(true);
    for id in ids {
        let Some(ed) = editors(&id, None).into_iter().next() else { continue };
        if save(&id, &ed, cx).is_some() { continue }
        let doc = ed.read(cx).core.doc.clone();
        match store.with(Some(&id), |s| s.save_or_keep(&id, &doc)) {
            Ok(Some(_)) => { saved_now(&id); }
            // (still unsaved: should the app go on, it is tried again)
            Ok(None) => {}
            Err(e) => { log::error!("恢复副本 {id}: {e:#}"); failed = failed.or(Some(e)); }
        }
    }
    LEAVING.set(false);
    failed.map_or(Ok(()), Err)
}

/// The last view of page `id` went with `doc` in it not on disk: written, or a recovery copy, as in `save_open`.
fn dropped(id: &str, doc: &fdl_core::model::Document, cx: &mut App) {
    if !showing(id, cx).is_empty() || !editors(id, None).is_empty() || !saved_now(id) { return }
    let Some(store) = store(cx) else { return };
    if let Err(e) = store.with(Some(id), |s| s.save_or_keep(id, doc)) { log::error!("恢复副本 {id}: {e:#}"); }
    copies_soon(id, cx);
    store.forget_loaded(id);
}

/// `editor` is no longer shown: the library forgets the document's baseline unless a window or
/// another view still shows it.
pub(crate) fn close(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    OPEN.with(|o| o.borrow_mut().retain(|(_, e)| e.upgrade().is_some_and(|e| &e != editor)));
    let shown = !showing(id, cx).is_empty() || !editors(id, None).is_empty();
    if !shown && let Some(store) = store(cx) {
        // Never written: a recovery copy, before the library forgets the page.
        if saved_now(id) {
            let doc = editor.read(cx).core.doc.clone();
            if let Err(e) = store.with(Some(id), |s| s.keep_unsaved(id, &doc)) { log::error!("恢复副本 {id}: {e:#}"); }
            copies_soon(id, cx);
        }
        store.forget_loaded(id);
    }
}

#[cfg(test)]
mod tests {
    use super::{SharedStore, mirror, open, save_open};
    use gpui::{App, Context, IntoElement, Render, TestAppContext, Window, div};
    use fdl_core::top_folders::TopFolders;

    struct Nothing;
    impl Render for Nothing { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }

    /// A page edited inside another as the app quits, its save not due yet or refused: written, or in a recovery copy;
    /// an error where it can be neither, and then nothing is let go of.
    #[gpui::test]
    fn quitting_saves_what_is_typed_in_a_page_inside_another(cx: &mut TestAppContext) {
        let d = fdl_core::vfs::TestDir::new("quiet-linked-quit");
        fdl_core::vfs::create_dir_all(&d).unwrap();
        let file = d.join("Note.md");
        let long: String = (0..24).map(|i| format!("paragraph {i}\n\n")).collect::<String>() + "last\n";
        fdl_core::vfs::write(&file, &long).unwrap();
        let mut tops = TopFolders::transient();
        tops.add(&d).unwrap();
        let mut store = SharedStore::with_top_folders(tops);
        let id = store.list().iter().find(|e| e.title == "Note").unwrap().id.clone();
        cx.update(|cx| cx.set_global(store.clone()));
        let window = cx.add_window(|_, _| Nothing);
        let editor = window.update(cx, |_, window, cx| open(&id, window, cx).unwrap()).unwrap();
        let typed = |i: usize, t: &str, cx: &mut App| {
            let mut core = editor.read(cx).core.clone();
            core.doc.blocks[i].text = crate::model::RichText::plain(t);
            editor.update(cx, |e, cx| e.receive_document(&core, cx));
            mirror(&id, &editor, cx);
        };
        let copies = || { let mut v = vec![]; store.each(|s| v.extend(fdl_core::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| fdl_core::vfs::read_to_string(e.path()).unwrap()))); v };
        cx.update(|cx| {
            // nothing typed: nothing written
            save_open(cx).unwrap();
            assert_eq!(fdl_core::vfs::read_to_string(&file).unwrap(), long);
            // the moment before its save has not passed
            typed(2, "typed here", cx);
            save_open(cx).unwrap();
            assert_eq!(fdl_core::vfs::read_to_string(&file).unwrap(), long.replace("paragraph 2\n", "typed here\n"));
            // the file cut down outside: its save is refused
            fdl_core::vfs::write(&file, "paragraph 0\n").unwrap();
            typed(3, "typed and refused", cx);
            save_open(cx).unwrap();
            assert_eq!(fdl_core::vfs::read_to_string(&file).unwrap(), "paragraph 0\n");
            assert!(copies().iter().any(|c| c.contains("typed and refused")), "{:?}", copies());
            // not even a copy can be made
            let dir = { let mut v = vec![]; store.each(|s| v.push(s.copies_folder())); v.remove(0) };
            fdl_core::vfs::remove_dir_all(&dir).unwrap();
            fdl_core::vfs::write(&dir, "in the way").unwrap();
            typed(3, "typed since", cx);
            assert!(save_open(cx).is_err() && save_open(cx).is_err(), "it is still to be kept");
            fdl_core::vfs::remove_file(&dir).unwrap();
            save_open(cx).unwrap();
            assert!(copies().iter().any(|c| c.contains("typed since")));
            typed(3, "typed as its tab closed", cx);
        });
        // its view goes with the tab, the save refused still
        drop(editor);
        cx.update(|_| {});
        cx.run_until_parked();
        assert!(copies().iter().any(|c| c.contains("typed as its tab closed")));
    }
}

//! A library document edited inside another view: a 数据库's 记录详情 note (`table::notes`), a
//! 嵌入's preview (`embed.rs`). Each is a whole `Editor` of that document, one document with the
//! windows' pages showing it and with every other such view (#488), saved through the library as
//! any page is.

use gpui::*;
use crate::editor::view::Editor;
use crate::shared_store::SharedStore;
use fdl_core::editor::core::Core;
use fdl_core::sections::ScopeKey;

/// What these views ask of the windows (`Workspace::host_views`, given at the start): the editors
/// of the windows' pages showing a document, and a change to one followed in them.
pub struct Host {
    pub showing: fn(&str, &mut App) -> Vec<Entity<Editor>>,
    /// The same of the tabs behind.
    pub behind: fn(&str, &mut App) -> Vec<Entity<Editor>>,
    pub mirror: fn(&str, &fdl_core::editor::core::Core, &mut App),
    /// A save here met a change made outside: every view of the page takes the merge, and its bars come up.
    pub merged: fn(&str, crate::store::OutsideMerge, &mut App),
    /// The page's conflict bars, brought up to date in every view of it.
    pub bars: fn(&str, &mut App),
    /// A pick on one of them in this editor.
    pub pick: fn(&str, &Entity<Editor>, std::path::PathBuf, crate::editor::conflict_bar::Keep, &mut App),
    /// Recovery copies may just have been made of the page's text: told of.
    pub copies: fn(&str, &mut App),
    /// This one was, of a page that is gone.
    pub kept: fn(&std::path::Path, &mut App),
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

thread_local! {
    /// Every such view's editor, by document id.
    static OPEN: std::cell::RefCell<Vec<(String, WeakEntity<Editor>)>> = Default::default();
    /// The pages whose last save from here failed, and why: the edits are only in their editors.
    static UNSAVED: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
    /// By document, the library it is in and its file's name: where a copy goes when it is gone from there.
    static OF: std::cell::RefCell<std::collections::HashMap<String, (String, String)>> = Default::default();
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

fn behind(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { HOST.get().map(|h| (h.behind)(id, cx)).unwrap_or_default() }
fn showing(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { HOST.get().map(|h| (h.showing)(id, cx)).unwrap_or_default() }

fn store(cx: &App) -> Option<SharedStore> { cx.has_global::<SharedStore>().then(|| cx.global::<SharedStore>().clone()) }

/// Document `id` in an editor of its own, shown inside another view: its live state and save
/// baseline when it is open elsewhere already.
pub(crate) fn open(id: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Editor>> { let peer = peer(id, cx); open_beside(id, peer, window, cx) }

/// `open`, `peer` another view of the page, asked while no window is being updated (`peer`).
pub(crate) fn open_beside(id: &str, peer: Option<Entity<Editor>>, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Editor>> {
    let doc = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?.load_for_edit(id, peer.is_some())?;
    let editor = made(id, doc, window, cx);
    if let Some(p) = peer { let core = p.read(cx).core.clone(); editor.update(cx, |e, cx| e.receive_document(&core, cx)); }
    shown(id, &editor, cx);
    Ok(editor)
}

/// One section or list item of document `id` in an editor of its own (`fdl_core::editor::scope`), the last `hidden` of
/// its blocks not in it, `peer` another view of the page (`peer`, asked while no window is being updated): one document with every other view of it, and only what is in the scope is ever changed from
/// it. Err: the page can't be read, or `key` is not to be told in it.
pub(crate) fn open_scope(id: &str, key: &ScopeKey, hidden: usize, peer: Option<Entity<Editor>>, window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Editor>> {
    let store = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?;
    let doc = store.load_for_edit(id, peer.is_some())?;
    let whole = match &peer { Some(p) => p.read(cx).core.whole().into_owned(), None => doc };
    let core = match Core::within(whole, key, hidden) {
        Ok(c) => c,
        Err(found) => { if peer.is_none() { store.forget_loaded(id); } return Err(crate::store::NotWithin::Lost(found).into()) }
    };
    let editor = made(id, Default::default(), window, cx);
    editor.update(cx, |e, _| e.core.take_over(core));
    refile(id, &editor, &store, cx);
    shown(id, &editor, cx);
    Ok(editor)
}

/// Another view of document `id`, if it has one: one document with it.
pub(crate) fn peer(id: &str, cx: &mut App) -> Option<Entity<Editor>> { showing(id, cx).into_iter().chain(behind(id, cx)).chain(editors(id, None).into_iter().filter(|e| e.read(cx).core.scope_lost().is_none())).next() }

fn made(id: &str, doc: fdl_core::model::Document, window: &mut Window, cx: &mut App) -> Entity<Editor> {
    let meta = store(cx).and_then(|s| s.listed(|tops| tops.iter().flat_map(|r| &r.1).find(|e| e.id == id).map(|e| e.meta.clone())));
    cx.new(|cx| {
        let mut e = Editor::new(doc, meta.as_ref().map_or_else(crate::time::now, |m| m.modified), Default::default(), window, cx);
        if let Some(m) = &meta { e.created = m.created; e.markdown = m.markdown; e.core.markdown = m.markdown; }
        e.doc_id = id.to_string();
        // shown narrow, in a panel or a card: no outline beside the text
        e.cat_pinned = false;
        e
    })
}

fn shown(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    OPEN.with(|o| o.borrow_mut().push((id.to_string(), editor.downgrade())));
    if let Some(of) = store(cx).and_then(|s| s.with(Some(id), |s| Ok(s.file_name(id).map(|n| (s.key().to_string(), n)))).ok().flatten()) { OF.with(|o| o.borrow_mut().insert(id.to_string(), of)); }
    // Dropped with what showed it (its tab closed, another page opened there), `close` never called.
    let of = id.to_string();
    cx.observe_release(editor, move |e, cx| {
        // (what was typed in a section no longer found is only here)
        if e.core.scope_lost().is_some() { if !e.core.scope_typed() { return } let (id, doc) = (of.clone(), e.core.whole().into_owned()); return cx.defer(move |cx| keep_said(&id, &doc, cx)) }
        if CHANGED.with(|c| c.borrow().contains(&of)) { let (id, core) = (of.clone(), e.core.clone()); cx.defer(move |cx| dropped(&id, &core, cx)); }
    }).detach();
    bars_soon(id, cx);
    copies_soon(id, cx);
}

/// A recovery copy of `doc`, which is not to be written to page `id`; of one gone from its library, in what this computer has of that.
fn keep(id: &str, doc: &fdl_core::model::Document, cx: &mut App) -> anyhow::Result<()> {
    let store = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?;
    if store.with(Some(id), |s| { anyhow::ensure!(s.file_name(id).is_some(), "{id}"); s.keep_unsaved(id, doc) }).is_ok() { copies_soon(id, cx); return Ok(()) }
    let of = OF.with(|o| o.borrow().get(id).cloned()).ok_or_else(|| anyhow::anyhow!("{id}"))?;
    let mut kept = None;
    store.each(|s| if s.key() == of.0 && kept.is_none() { kept = Some(s.keep_gone(&of.1, doc)) });
    let copy = kept.ok_or_else(|| anyhow::anyhow!("{id}"))??;
    if !LEAVING.get() { later(id, cx, move |h, _, cx| (h.kept)(&copy, cx)); }
    Ok(())
}
fn keep_said(id: &str, doc: &fdl_core::model::Document, cx: &mut App) { if let Err(e) = keep(id, doc, cx) { log::error!("恢复副本 {id}: {e:#}"); } }

/// The page's file was read, or saved from another view, since `editor` last knew which of its lines the section is on.
fn refile(id: &str, editor: &Entity<Editor>, store: &SharedStore, cx: &mut App) {
    let stamp = store.with(Some(id), |s| Ok(s.read_stamp(id))).ok().flatten();
    if !editor.read(cx).core.is_within() || stamp.is_none() || editor.read(cx).filed == stamp { return }
    editor.update(cx, |e, _| {
        let key = e.core.scope_now().map(|s| s.0).filter(|_| !e.core.scope_split());
        let lines = key.and_then(|k| store.with(Some(id), |s| Ok(s.lines_of(id, &k))).ok().flatten());
        e.core.found_on(lines);
        e.filed = stamp;
    });
}

/// Page `id` as a view that has only a section of it, or the whole of it, saves it.
fn write(id: &str, core: &Core, store: &SharedStore, cx: &mut App) -> anyhow::Result<fdl_core::store::Meta> {
    let doc = core.whole();
    if !core.is_within() { return store.with(Some(id), |s| s.save_editor(id, &doc)) }
    if let Some(why) = core.scope_lost() { return Err(crate::store::NotWithin::Lost(why.clone()).into()) }
    let others = editors(id, None);
    let elsewhere = !showing(id, cx).is_empty() || !behind(id, cx).is_empty() || others.iter().any(|e| !e.read(cx).core.is_within());
    let views: Vec<_> = others.into_iter().filter(|e| { let c = &e.read(cx).core; c.is_within() && c.scope_lost().is_none() }).collect();
    let mut scopes: Vec<_> = views.iter().filter_map(|e| e.read(cx).core.scope_filed().cloned()).collect();
    // (its view is gone already: saved as it goes)
    if let Some(own) = core.scope_filed() && !scopes.contains(own) { scopes.push(own.clone()); }
    let (meta, lines) = store.with(Some(id), |s| s.save_within(id, &doc, crate::store::Within { scopes, elsewhere }))?;
    let stamp = store.with(Some(id), |s| Ok(s.read_stamp(id))).ok().flatten();
    for (e, l) in views.iter().zip(lines.into_iter().chain(std::iter::repeat(None))) {
        e.update(cx, |e, _| match l { Some(l) => { e.core.filed(Some(l)); e.filed = stamp; } None => { e.core.filed(None); e.filed = None } });
    }
    Ok(meta)
}

/// Why page `id`'s last save from here was refused, while it is.
pub(crate) fn trouble(id: &str) -> Option<String> { UNSAVED.with(|u| u.borrow().get(id).cloned()) }

/// Page `id` was edited in a view inside another since it was last saved.
pub(crate) fn changed(id: &str) -> bool { CHANGED.with(|c| c.borrow().contains(id)) }

/// Page `id`'s file may have changed outside while only views inside other pages show it: they follow it. What is typed
/// there and not saved is, which merges the two. (A window showing the page looks itself: `Workspace::refresh_external`.)
pub(crate) fn look(id: &str, cx: &mut App) {
    let all = editors(id, None);
    let (Some(store), Some(first)) = (store(cx), all.iter().find(|e| e.read(cx).core.scope_lost().is_none())) else { return };
    if !showing(id, cx).is_empty() { return }
    if changed(id) { save(id, first, cx); return }
    match store.with(Some(id), |s| s.refresh_external(id)) {
        Ok(Some(doc)) => {
            let core = Core::new(doc);
            for e in behind(id, cx).iter().chain(&all) { e.update(cx, |e, cx| { e.receive_markdown(&core, cx); e.filed = None; }); refile(id, e, &store, cx); }
            copies_soon(id, cx);
        }
        Ok(None) => {}
        // The file is gone. (One that can't be read just now is looked at again with the next change.)
        Err(_) if gone(id, &store) => { lose(id, &store, cx); }
        Err(e) => log::warn!("{id}: {e:#}"),
    }
    bars_soon(id, cx);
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

/// `editor` changed: the windows and the other views showing its document follow at once (of a section, with the
/// whole page it is of: `Editor::receive_document`).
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
    refile(id, editor, &store, cx);
    let core = editor.read(cx).core.clone();
    let doc = core.whole();
    match write(id, &core, &store, cx) {
        Ok(meta) => {
            saved_now(id);
            // changed outside since it was read: the save merged the two, every view of it takes the merge,
            // and where both changed the same words its bar comes up, as when a window saves
            if let Ok(Some(m)) = store.with(Some(id), |s| Ok(s.take_outside_merge(id))) {
                if HOST.get().is_some() { later(id, cx, move |h, id, cx| (h.merged)(id, m, cx)); }
                else if let Some(d) = &m.doc { for e in editors(id, None) { e.update(cx, |e, cx| e.receive_external(d, cx)); } }
            }
            copies_soon(id, cx);
            editor.update(cx, |e, _| e.modified = meta.modified);
            let saved = crate::table::NoteSaved { id: id.to_string(), title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text().into(), meta };
            store.update_listed(id, |e| { (e.title, e.icon, e.body) = (saved.title.clone(), saved.icon.clone(), saved.body.clone()); e.meta.rel = saved.meta.rel.clone(); e.meta.modified = saved.meta.modified; });
            Some(saved)
        }
        Err(e) => {
            log::error!("保存失败 {id}: {e:#}");
            // The section is not in its file any more, or not to be told there: this view keeps what it has, and nothing
            // is written from it. The others of the page go on as they are when theirs is still there.
            if (e.is::<crate::store::NotWithin>() || gone(id, &store)) && lose(id, &store, cx) {
                let left = editors(id, None).into_iter().find(|e| e.read(cx).core.is_within() && e.read(cx).core.scope_lost().is_none());
                bars_soon(id, cx);
                let Some(left) = left else { saved_now(id); return None };
                return save(id, &left, cx)
            }
            // Nothing is given up: the text stays in the editor and is tried again while it is shown (a
            // file cut down outside, until it is whole again or its bar is answered: `Store::shrunk`).
            let (first, id, ed) = (UNSAVED.with(|u| u.borrow_mut().insert(id.to_string(), format!("{e:#}")).is_none()), id.to_string(), editor.downgrade());
            editor.update(cx, |_, cx| cx.notify());
            bars_soon(&id, cx);
            if first { cx.spawn(async move |cx| loop {
                cx.background_executor().timer(crate::store::SHRUNK_WAIT + std::time::Duration::from_millis(500)).await;
                let Some(ed) = ed.upgrade() else { break };
                if !cx.update(|cx| UNSAVED.with(|u| u.borrow().contains_key(&id)) && save(&id, &ed, cx).is_none()) { break }
            }).detach(); }
            None
        }
    }
}

fn saved_now(id: &str) -> bool { let u = UNSAVED.with(|u| u.borrow_mut().remove(id)).is_some(); CHANGED.with(|c| c.borrow_mut().remove(id)) || u }

/// Page `id`'s file is not there any more, nor under another name.
fn gone(id: &str, store: &SharedStore) -> bool { store.file_path(id).is_none_or(|p| matches!(p.try_exists(), Ok(false))) }

/// The views of page `id` whose section its file no longer has, or has several that may be it, are lost. Whether any was.
/// Their edits are taken out of the others, which are saved after them.
fn lose(id: &str, store: &SharedStore, cx: &mut App) -> bool {
    let now = match store.with(Some(id), |s| s.load(id)) { Ok(d) => Some(d), Err(_) if gone(id, store) => None, Err(_) => return false };
    let mut any = false;
    let views: Vec<_> = editors(id, None).into_iter().filter(|e| e.read(cx).core.is_within() && e.read(cx).core.scope_lost().is_none()).collect();
    for e in &views {
        let Some((key, _)) = e.read(cx).core.scope_filed().cloned() else { continue };
        let found = now.as_ref().map_or(fdl_core::sections::Found::Missing, |d| fdl_core::sections::find(d, &key));
        if matches!(found, fdl_core::sections::Found::One(_)) { continue }
        any = true;
        e.update(cx, |e, cx| { e.core.lose_scope(found); e.set_read_only(true, cx); cx.notify(); });
    }
    let left: Vec<_> = views.iter().filter(|e| e.read(cx).core.scope_lost().is_none()).cloned().collect();
    if any && !left.is_empty() && showing(id, cx).is_empty() && let Some(mut page) = store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten() && left.iter().all(|e| e.read(cx).core.put_in(&mut page)) {
        let core = Core::new(page);
        for e in left { e.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
    }
    any
}

/// The app is quitting, or a window closing: every page edited in such a view is written now, not a moment later, and
/// one that can't be is a recovery copy. An error when one can be neither: only its editor has the text.
pub(crate) fn save_open(cx: &mut App) -> anyhow::Result<()> {
    let Some(store) = store(cx) else { return Ok(()) };
    let mut ids: Vec<String> = CHANGED.with(|c| c.borrow().iter().cloned().collect());
    ids.sort();
    let mut failed = None;
    LEAVING.set(true);
    for id in ids {
        let Some(ed) = editors(&id, None).into_iter().find(|e| e.read(cx).core.scope_lost().is_none()) else { continue };
        if save(&id, &ed, cx).is_some() { continue }
        let doc = ed.read(cx).core.whole().into_owned();
        // (a section's page is not written another way than its save would)
        let within = ed.read(cx).core.is_within();
        match if within { keep(&id, &doc, cx).map(|_| None) } else { store.with(Some(&id), |s| s.save_or_keep(&id, &doc)) } {
            Ok(Some(_)) => { saved_now(&id); }
            // (still unsaved: should the app go on, it is tried again)
            Ok(None) => {}
            Err(e) => { log::error!("恢复副本 {id}: {e:#}"); failed = failed.or(Some(e)); }
        }
    }
    // What sections no longer in their pages have: only in their editors.
    let lost: Vec<(String, Entity<Editor>)> = OPEN.with(|o| o.borrow().iter().filter_map(|(i, e)| Some((i.clone(), e.upgrade()?))).collect());
    for (id, ed) in lost {
        if !{ let c = &ed.read(cx).core; c.scope_lost().is_some() && c.scope_typed() } { continue }
        let doc = ed.read(cx).core.whole().into_owned();
        match keep(&id, &doc, cx) { Ok(()) => ed.update(cx, |e, _| e.core.filed(None)), Err(e) => { log::error!("恢复副本 {id}: {e:#}"); failed = failed.or(Some(e)); } }
    }
    LEAVING.set(false);
    failed.map_or(Ok(()), Err)
}

/// The last view of page `id` went with `core` in it not on disk: written, or a recovery copy, as in `save_open`.
fn dropped(id: &str, core: &Core, cx: &mut App) {
    if !showing(id, cx).is_empty() || !editors(id, None).is_empty() || !saved_now(id) { return }
    let Some(store) = store(cx) else { return };
    let kept = if core.is_within() { write(id, core, &store, cx).map(|_| ()).or_else(|_| keep(id, &core.whole(), cx)) } else { store.with(Some(id), |s| s.save_or_keep(id, &core.doc).map(|_| ())) };
    if let Err(e) = kept { log::error!("恢复副本 {id}: {e:#}"); }
    copies_soon(id, cx);
    store.forget_loaded(id);
}

/// `editor` is no longer shown: the library forgets the document's baseline unless a window or
/// another view still shows it.
pub(crate) fn close(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    // What a section no longer found has is a recovery copy, once.
    if editor.read(cx).core.scope_lost().is_some() && editor.read(cx).core.scope_typed() {
        let doc = editor.read(cx).core.whole().into_owned();
        editor.update(cx, |e, _| e.core.filed(None));
        keep_said(id, &doc, cx);
    }
    OPEN.with(|o| o.borrow_mut().retain(|(_, e)| e.upgrade().is_some_and(|e| &e != editor)));
    let shown = !showing(id, cx).is_empty() || !editors(id, None).is_empty();
    if !shown && let Some(store) = store(cx) {
        // Never written: a recovery copy, before the library forgets the page.
        if saved_now(id) {
            let doc = editor.read(cx).core.whole().into_owned();
            keep_said(id, &doc, cx);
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

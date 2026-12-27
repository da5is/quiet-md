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
    /// The edits the windows' pages have of it, written now. False when they can't be.
    pub save: fn(&str, &mut App) -> bool,
    /// Recovery copies may just have been made of the page's text: told of.
    pub copies: fn(&str, &mut App),
    /// This one was, of a page that is gone.
    pub kept: fn(&std::path::Path, &mut App),
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();
// (a test's own windows, on its thread)
#[cfg(test)]
thread_local! { pub(crate) static TEST_HOST: std::cell::Cell<Option<&'static Host>> = const { std::cell::Cell::new(None) }; }
fn host() -> Option<&'static Host> {
    #[cfg(test)]
    if let Some(h) = TEST_HOST.get() { return Some(h) }
    HOST.get()
}

thread_local! {
    /// Every such view's editor, by document id.
    static OPEN: std::cell::RefCell<Vec<(String, WeakEntity<Editor>)>> = Default::default();
    /// The pages whose last save from here failed, and why: the edits are only in their editors.
    static UNSAVED: std::cell::RefCell<std::collections::HashMap<String, String>> = Default::default();
    /// By document, the library it is in and its file's name: where a copy goes when it is gone from there.
    static OF: std::cell::RefCell<std::collections::HashMap<String, (String, String)>> = Default::default();
    /// `save_open` is at it.
    static LEAVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Pages to be saved once the window's own save of them is done.
    static AFTER: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
    /// `save_quitting` is at it: a window is being updated, and can't be asked.
    static QUITTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pages edited in one since it was last saved, those above among them.
    static CHANGED: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
    /// Those of them typed in where all of the page is: a section's save doesn't write that, and it is a tab's when that view is gone.
    static BESIDE: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
}

/// The views' editors of document `id`, but `but`.
pub(crate) fn editors(id: &str, but: Option<&Entity<Editor>>) -> Vec<Entity<Editor>> {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|(_, e)| e.upgrade().is_some());
        o.iter().filter(|(i, _)| i == id).filter_map(|(_, e)| e.upgrade()).filter(|e| Some(e) != but).collect()
    })
}

/// The views of all of page `id`: the windows' pages, the tabs behind, and those inside other pages.
fn wholes(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { showing(id, cx).into_iter().chain(behind(id, cx)).chain(editors(id, None).into_iter().filter(|e| !e.read(cx).core.is_within())).collect() }

/// The views' sections of page `id` that are the page the others have too (`Core::in_step`), and typed in since they were saved.
fn typed(id: &str, cx: &App) -> Vec<Entity<Editor>> { editors(id, None).into_iter().filter(|e| { let c = &e.read(cx).core; c.is_within() && c.in_step() && c.scope_typed() }).collect() }

fn behind(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { host().filter(|_| !QUITTING.get()).map(|h| (h.behind)(id, cx)).unwrap_or_default() }
fn showing(id: &str, cx: &mut App) -> Vec<Entity<Editor>> { host().filter(|_| !QUITTING.get()).map(|h| (h.showing)(id, cx)).unwrap_or_default() }

fn store(cx: &App) -> Option<SharedStore> { cx.has_global::<SharedStore>().then(|| cx.global::<SharedStore>().clone()) }

/// What is typed in a section could not be saved: of which text, over which file, and why.
pub(crate) struct Held { generation: u64, stamp: Option<u64>, why: String }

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
    // What is not saved yet in another view is not what the file calls it.
    let known = if peer.is_none() { editor.update(cx, |e, _| e.core.filed()); true } else {
        store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten().is_some_and(|file| editor.update(cx, |e, _| e.core.filed_in(&file)))
    };
    if !known { return Err(crate::store::NotWithin::Lost(fdl_core::sections::Found::NotUnique).into()) }
    shown(id, &editor, cx);
    Ok(editor)
}

/// Something typed in a view of page `id` inside another is in no file yet: a view made of it now has that too.
pub(crate) fn unsaved(id: &str, cx: &App) -> bool { changed(id) || !typed(id, cx).is_empty() }

/// Another view of document `id`, if it has one: one document with it. All of it, when it was opened from its first part.
/// One whose section was lost, or could not be saved, has a page of its own.
pub(crate) fn peer(id: &str, cx: &mut App) -> Option<Entity<Editor>> {
    let all: Vec<_> = showing(id, cx).into_iter().chain(behind(id, cx)).chain(editors(id, None).into_iter().filter(|e| e.read(cx).core.in_step())).collect();
    let store = store(cx)?;
    all.into_iter().find(|e| take_rest(id, e, &store, true, cx))
}

/// The rest of `ed`'s page, if it was opened from its first part and the rest is parsed (`wait`: parsed now if it isn't
/// yet, as before a save or for another view of it). False while it is still on its way.
pub(crate) fn take_rest(id: &str, ed: &Entity<Editor>, store: &SharedStore, wait: bool, cx: &mut App) -> bool {
    let Some(whole) = (match &ed.read(cx).rest { Some((r, _)) => r.take(wait), None => return true }) else { return false };
    let mut raw = Some(whole);
    let whole = match store.with(Some(id), |s| Ok(s.finish_markdown_rest(id, raw.take().unwrap_or_default()))) { Ok(d) => d, Err(_) => raw.unwrap_or_default() };
    ed.update(cx, |e, cx| e.take_rest(whole, cx));
    true
}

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
    cx.observe_release(editor, move |e, cx| { let (id, core) = (of.clone(), e.core.clone()); cx.defer(move |cx| let_go(&id, &core, cx)); }).detach();
    bars_soon(id, cx);
    copies_soon(id, cx);
}

/// Every line of `blocks` is a line of `page` too, as often.
fn says_all(page: &fdl_core::model::Document, blocks: &[fdl_core::model::Block]) -> bool {
    let mut has: std::collections::HashMap<String, usize> = Default::default();
    page.for_each_block(|b| *has.entry(b.text.text.trim().to_string()).or_default() += 1);
    let mut all = true;
    fdl_core::model::each_block(blocks, &mut |b| { let t = b.text.text.trim(); if !t.is_empty() { match has.get_mut(t) { Some(n @ 1..) => *n -= 1, _ => all = false } } });
    all
}

/// The page `core` has is the one its file has: a tab's save wrote it, what is typed here too, while this was not told.
fn is_filed(id: &str, core: &Core, store: &SharedStore) -> bool {
    if !core.in_step() || store.with(Some(id), |s| Ok(s.changed_outside(id))).unwrap_or(true) { return false }
    let Some(file) = store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten() else { return false };
    let page = core.whole();
    page.blocks.len() == file.blocks.len() && page.blocks.iter().zip(&file.blocks).all(|(a, b)| fdl_core::model::same_but_ids(a, b))
}

/// A recovery copy of `doc`, which is not to be written to page `id`; of one gone from its library, in what this computer has of that.
/// None is made of what the file has as it is, but where another view's page (`all`, of all of it, and those here) is without some of it: that is older, and saved next it takes it out of the file.
fn keep(id: &str, doc: &fdl_core::model::Document, all: &[Entity<Editor>], cx: &mut App) -> anyhow::Result<()> {
    let store = store(cx).ok_or_else(|| anyhow::anyhow!("no library"))?;
    let older = all.iter().cloned().chain(editors(id, None)).any(|e| { let c = &e.read(cx).core; c.in_step() && !says_all(&c.whole(), &doc.blocks) });
    if store.with(Some(id), |s| { anyhow::ensure!(s.file_name(id).is_some(), "{id}"); if older { s.keep_whatever(id, doc) } else { s.keep_unsaved(id, doc) } }).is_ok() { copies_soon(id, cx); return Ok(()) }
    let of = OF.with(|o| o.borrow().get(id).cloned()).ok_or_else(|| anyhow::anyhow!("{id}"))?;
    let mut kept = None;
    store.each(|s| if s.key() == of.0 && kept.is_none() { kept = Some(s.keep_gone(&of.1, doc)) });
    let copy = kept.ok_or_else(|| anyhow::anyhow!("{id}"))??;
    if !LEAVING.get() { later(id, cx, move |h, _, cx| (h.kept)(&copy, cx)); }
    Ok(())
}

/// Page `id` is about to be written whole by one of `all`, the views of all of it: a section typed in here that its file no
/// longer has is not to come back with it. (`all` is given, as the window asking is being updated now.)
pub(crate) fn before_saving(id: &str, all: &[Entity<Editor>], cx: &mut App) {
    let (views, Some(store)) = (typed(id, cx), store(cx)) else { return };
    if views.is_empty() || !store.with(Some(id), |s| Ok(s.changed_outside(id))).unwrap_or(false) { return }
    let Ok(now) = store.with(Some(id), |s| s.load(id)) else { return };
    use crate::store::NotWithin::Lost;
    // One whose record of the file is older than the file it was last read or saved as is told by that, and what goes out of the page with it is what is
    // typed since; one whose words the file has all is in it, whatever it is called there: taken out of the page, it would be taken out of the file by
    // what is saved now.
    let read = store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten();
    let views: Vec<_> = views.into_iter().filter(|e| {
        let there = |c: &Core| c.scope_filed().is_none_or(|f| f.place(&now).is_ok());
        if there(&e.read(cx).core) { return true }
        if let Some(read) = &read { let mut c = e.read(cx).core.clone(); if c.filed_in(read) { e.update(cx, |e, _| { e.core.filed_in(read); }); if there(&c) { return true } } }
        !says_all(&now, &e.read(cx).core.scope_blocks())
    }).collect();
    if views.is_empty() { return }
    let mut out: Vec<Out> = views.iter().filter_map(|e| { let found = e.read(cx).core.scope_filed()?.place(&now).err()?; Some((e.clone(), Lost(found), None)) }).collect();
    // (what is typed inside one of them would bring it back too)
    let inside: Vec<Out> = views.into_iter().filter(|e| !out.iter().any(|o| o.0 == *e) && out.iter().any(|o| o.0.read(cx).core.scope_holds(&e.read(cx).core))).map(|e| (e, Lost(fdl_core::sections::Found::Missing), None)).collect();
    out.extend(inside);
    set_out(id, out, None, None, all, cx);
}

/// Page `id` was written whole on another thread, as `saved`, its views' page a moment ago; something was typed since.
pub(crate) fn page_saved_as(id: &str, saved: &fdl_core::model::Document, cx: &mut App) {
    for e in editors(id, None) { let c = &e.read(cx).core; if c.is_within() && c.in_step() { e.update(cx, |e, _| { e.core.filed_as(saved); }); } }
}

/// Page `id` was written whole, as every view of it has it. `all`: nothing was typed since.
pub(crate) fn page_saved(id: &str, all: bool, cx: &mut App) {
    if all { saved_now(id); }
    let views: Vec<_> = editors(id, None).into_iter().filter(|e| { let c = &e.read(cx).core; c.is_within() && c.in_step() }).collect();
    if views.is_empty() { return }
    let file = if all { None } else { store(cx).and_then(|s| s.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten()) };
    for e in views { e.update(cx, |e, _| match &file { Some(f) => { e.core.filed_in(f); } None => if all { e.core.filed() } }); }
}

/// `page`, in the views `all` and those inside other pages, but those not in step with them.
fn give(id: &str, page: std::sync::Arc<fdl_core::model::Document>, all: &[Entity<Editor>], cx: &mut App) {
    let mut to = all.to_vec();
    for e in editors(id, None) { if !to.contains(&e) { to.push(e); } }
    for e in to { if e.read(cx).core.in_step() { let page = page.clone(); e.update(cx, |e, cx| e.follow_page(page, None, cx)); } }
}

/// The page the views in step have: one of all of it first, which may have more than the others.
fn live_page(id: &str, all: &[Entity<Editor>], cx: &App) -> Option<std::sync::Arc<fdl_core::model::Document>> { all.iter().cloned().chain(editors(id, None)).find(|e| e.read(cx).core.in_step()).map(|e| e.read(cx).core.whole_shared()) }

/// A section that is not in its file, why, and what the file it was read from had of it.
type Out = (Entity<Editor>, crate::store::NotWithin, Option<Vec<fdl_core::model::Block>>);

/// Sections that can't be saved keep what they have, and say why. One the file no longer has, or has several that may be it, is lost: nothing is
/// written from it. What is typed in them is taken out of the page of the other views (`all` and those here), so that these can
/// be saved, and no save of one brings back what was deleted. `gone`: the same of one whose view is gone.
fn set_out(id: &str, out: Vec<Out>, gone: Option<&Core>, stamp: Option<u64>, all: &[Entity<Editor>], cx: &mut App) {
    let is_lost = |o: &Out| matches!(o.1, crate::store::NotWithin::Lost(_));
    let mut were: Vec<(Core, bool)> = gone.into_iter().map(|c| (c, true)).chain(out.iter().map(|o| (&o.0.read(cx).core, is_lost(o)))).filter(|(c, _)| c.in_step() && c.scope_typed()).map(|(c, l)| (c.clone(), l)).collect();
    #[cfg(test)]
    fuzz::told_out(&were, &out.iter().map(|o| format!("{:?}", o.1)).collect::<Vec<_>>());
    let stay: Vec<_> = typed(id, cx).into_iter().filter(|e| !out.iter().any(|o| o.0 == *e)).filter(|e| { let c = &e.read(cx).core; were.iter().any(|w| w.0.scope_holds(c)) }).filter_map(|e| e.read(cx).core.scope_save()).collect();
    for (e, why, base) in out {
        e.update(cx, |e, cx| {
            match why {
                crate::store::NotWithin::Lost(found) => { e.core.lose_scope(found, base); e.follow_lost(cx); }
                why => {
                    if e.core.in_step() && let Some(b) = base.or_else(|| Some(e.core.scope_filed()?.was.to_vec())) { e.core.set_apart(b); }
                    e.held = Some(Held { generation: e.core.generation, stamp, why: why.to_string() });
                }
            }
            cx.notify();
        });
    }
    // (typed in another view, where the card shows nothing of it, and taken out with the rest: a copy, as it is in no view then)
    for (c, lost) in &were { if (*lost || c.scope_item().is_some() || c.takes_along()) && c.hidden_changed() && let Err(e) = keep(id, &c.whole(), all, cx) { log::error!("恢复副本 {id}: {e:#}"); } }
    were.sort_by_key(|c| c.0.scope_item().is_some());
    let (cores, lost): (Vec<&Core>, Vec<bool>) = were.iter().map(|w| (&w.0, w.1)).unzip();
    if let Some(page) = Core::page_without(&cores, &lost, &stay) { give(id, page, all, cx); }
}

/// `core`, a section that was out of step, is saved, and takes the place of what the others' `page`, which it follows now, has there: a copy of that where it is not what the
/// file `had`, as it is in no other view then, nor in the file.
fn keep_other(id: &str, core: &Core, page: &fdl_core::model::Document, had: &fdl_core::model::Document, all: &[Entity<Editor>], cx: &mut App) {
    let Some(Ok(p)) = core.scope_filed().map(|f| f.place(had)) else { return };
    let other = core.scope_replaces();
    let mine = p.blocks(had).unwrap_or_default();
    let same = other.len() == mine.len() && other.iter().zip(mine).all(|(a, b)| fdl_core::model::same_but_ids(a, b));
    if !same && let Err(e) = keep(id, page, all, cx) { log::error!("恢复副本 {id}: {e:#}"); }
}

/// Sections that were in no page but their own were saved. What the file has of them may be more than one view of one had (two refused, both saved): a page
/// without some of it is older than the file, and saved next it takes it out again. One that has nothing more takes the file's; one that has is
/// not to be told of, and what the file has is copied.
fn level(id: &str, all: &[Entity<Editor>], store: &SharedStore, cx: &mut App) {
    if store.with(Some(id), |s| Ok(s.changed_outside(id))).unwrap_or(true) { return }
    let (Some(page), Some(file)) = (live_page(id, all, cx), store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten()) else { return };
    if says_all(&page, &file.blocks) { return }
    if !says_all(&file, &page.blocks) { if let Err(e) = keep(id, &file, all, cx) { log::error!("恢复副本 {id}: {e:#}"); } return }
    give(id, std::sync::Arc::new(file), all, cx);
    for e in editors(id, None) { let c = &e.read(cx).core; if c.is_within() && c.in_step() { e.update(cx, |e, _| e.core.filed()); } }
}

/// The sections typed in here, and `gone`, one whose view is gone already, in page `id`'s file, each on its own. The page's
/// row: None where nothing was written.
fn write_sections(id: &str, mut gone: Option<&Core>, store: &SharedStore, cx: &mut App) -> anyhow::Result<Option<fdl_core::store::Meta>> {
    let all = wholes(id, cx);
    for e in &all { take_rest(id, e, store, true, cx); }
    let mut refused = None;
    let end = |refused: Option<crate::store::NotWithin>, meta| match refused { Some(why) => Err(why.into()), None => Ok(meta) };
    // (each time round, one more is lost or held)
    for _ in 0..16 {
        let stamp = store.with(Some(id), |s| Ok(s.file_stamp(id))).ok().flatten();
        let outside = store.with(Some(id), |s| Ok(s.changed_outside(id))).unwrap_or(false);
        let views: Vec<_> = editors(id, None).into_iter().filter(|e| {
            let e = e.read(cx);
            // One refused is asked about again once it is another text, or its file is.
            e.core.is_within() && e.core.scope_typed() && e.core.scope_lost().is_none() && !e.held.as_ref().is_some_and(|h| h.generation == e.core.generation && h.stamp == stamp)
        }).collect();
        // One set apart is saved only where the others' page has it too: of twins the file may give it another one's place.
        if (views.iter().any(|e| e.read(cx).core.scope_apart()) || gone.is_some_and(|c| c.scope_apart())) && let Some(page) = live_page(id, &all, cx) && let Ok(file) = store.with(Some(id), |s| s.load(id)) {
            use crate::store::NotWithin::Lost;
            let strays = |c: &Core| c.scope_apart() && !c.same_of_twins(&page, &file);
            if gone.is_some_and(strays) { refused = Some(Lost(fdl_core::sections::Found::NotUnique)); gone = None; }
            let out: Vec<Out> = views.iter().filter(|e| strays(&e.read(cx).core)).map(|e| (e.clone(), Lost(fdl_core::sections::Found::NotUnique), None)).collect();
            if !out.is_empty() { set_out(id, out, None, stamp, &all, cx); continue }
        }
        let (views, mut scopes): (Vec<_>, Vec<_>) = views.into_iter().filter_map(|e| { let s = e.read(cx).core.scope_save()?; Some((e, s)) }).unzip();
        scopes.extend(gone.and_then(|c| c.scope_save()));
        if scopes.is_empty() { return end(refused, None) }
        let whole = all.first().map(|e| e.read(cx).core.whole().into_owned());
        // What the file had, where a view of all of the page may have something else in the place of one that is not in its page.
        let had = if whole.is_some() && scopes.iter().any(|s| s.base.is_some()) { store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten() } else { None };
        let saved = store.with(Some(id), |s| s.save_scopes(id, &scopes, whole.as_ref()))?;
        let mut not = saved.not;
        #[cfg(test)]
        fuzz::told(&scopes, &not, saved.meta.is_some(), outside);
        let left = if not.len() > views.len() && let Some((why, _)) = not.pop().flatten() { refused = Some(why); gone.take() } else { None };
        // (its words are in the file, saved by a tab or as part of another view's: taken out of the page as lost, the next save of a tab would take them out of the file)
        let left = left.filter(|c| !(saved.meta.is_some() && views.iter().zip(&not).any(|(o, n)| n.is_none() && o.read(cx).core.scope_has_all(c)))
            && !(c.in_step() && !outside && store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten().is_some_and(|f| says_all(&f, &c.scope_blocks()) && says_all(&c.whole(), &f.blocks))));
        // First those that are not in the file: what they are inside of is as it was still.
        let out: Vec<Out> = views.iter().zip(&not).filter_map(|(e, n)| { let (why, base) = n.clone()?; Some((e.clone(), why, base)) }).collect();
        let any = left.is_some() || !out.is_empty();
        let (filed, out): (Vec<Out>, Vec<Out>) = out.into_iter().partition(|(e, ..)| is_filed(id, &e.read(cx).core, store));
        for (e, ..) in filed { e.update(cx, |e, cx| { e.held = None; e.core.filed(); cx.notify(); }); }
        // One not to be found any more whose words are in the file all the same, as part of another that was saved: its heading was taken into the text.
        let (there, out): (Vec<Out>, Vec<Out>) = out.into_iter().partition(|(e, ..)| saved.meta.is_some() && views.iter().zip(&not).any(|(o, n)| n.is_none() && o.read(cx).core.scope_has_all(&e.read(cx).core)));
        for (e, why, _) in there { if let crate::store::NotWithin::Lost(found) = why { e.update(cx, |e, cx| { e.core.scope_kept(); e.core.lose_scope(found, None); e.follow_lost(cx); cx.notify(); }); } }
        set_out(id, out, left, stamp, &all, cx);
        let Some(meta) = saved.meta else { if any { continue } return end(refused, None) };
        // One whose view is gone, that was not in the others' page: they take it as it is in the file now.
        if let Some(c) = gone.filter(|c| !c.in_step() && !outside) {
            let mut core = c.clone();
            let page = live_page(id, &all, cx);
            if page.clone().is_none_or(|p| core.follow(p, None)) {
                if let Some((page, had)) = page.as_ref().zip(had.as_ref()) { keep_other(id, &core, page, had, &all, cx); }
                match saved.merged.last().cloned().flatten() { Some(b) => core.take_saved(&b, store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten().as_ref()), None => core.filed() }
                give(id, core.whole_shared(), &all, cx);
            }
        }
        let mut ours = vec![];
        let apart = scopes.iter().zip(&not).any(|(s, n)| s.base.is_some() && n.is_none()) || had.is_some();
        // (those not in the others' page after the rest, each given to them before the next is one of them)
        let mut done: Vec<(usize, bool)> = (0..views.len()).filter(|&i| not[i].is_none()).map(|i| (i, !views[i].read(cx).core.in_step())).collect();
        done.sort_by_key(|d| d.1);
        for (i, was_apart) in done {
            let e = &views[i];
            let merged = saved.merged.get(i).cloned().flatten();
            // (its page may be an old one: what was not saved did not hold up the others')
            let page = if was_apart { live_page(id, &all, cx).or_else(|| store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten().map(std::sync::Arc::new)) } else { None };
            if let Some(page) = page {
                e.update(cx, |e, _| e.core.follow(page.clone(), None));
                if e.read(cx).core.scope_lost().is_some() { continue }
                if let Some(had) = &had { let core = e.read(cx).core.clone(); keep_other(id, &core, &page, had, &all, cx); }
            }
            let file = merged.as_ref().filter(|_| was_apart).and_then(|_| store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten());
            e.update(cx, |e, cx| {
                e.held = None;
                match merged { Some(b) if !outside => { let g = e.core.generation; e.core.take_saved(&b, file.as_ref()); if e.core.generation != g { e.taken_in(cx); } } _ => e.core.filed() }
                e.modified = meta.modified;
                cx.notify();
            });
            if was_apart { let page = e.read(cx).core.whole_shared(); give(id, page, &all, cx); }
            ours.push(e.read(cx).core.clone());
        }
        if apart { level(id, &all, store, cx); }
        // The others that show what was saved now find it as the file has it.
        let rest: Vec<_> = editors(id, None).into_iter().filter(|e| { let c = &e.read(cx).core; c.is_within() && c.in_step() && !c.scope_typed() && !views.contains(e) }).collect();
        if all.is_empty() { for e in rest { e.update(cx, |e, _| e.core.filed()); } }
        else {
            let rest: Vec<_> = rest.into_iter().filter(|e| { let c = &e.read(cx).core; ours.iter().any(|o| o.scope_holds(c) || c.scope_holds(o)) }).collect();
            if !rest.is_empty() && let Some(file) = store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten() { for e in rest {
                // (not found in it, of several twins: one that is all in what was saved is as that has it)
                e.update(cx, |e, _| if !e.core.filed_in(&file) && ours.iter().any(|o| o.scope_has_all(&e.core)) { e.core.filed(); });
            } }
        }
        return end(refused, Some(meta))
    }
    end(refused, None)
}

/// Why what is typed in `e`, a section of page `id`, is not in its file, while it is not.
pub(crate) fn why_not(id: &str, e: &Editor) -> Option<String> { e.held.as_ref().filter(|_| e.core.only_here()).map(|h| h.why.clone()).or_else(|| trouble(id)) }

/// The title and icon of the page `core` is an editor of, for the lists: a section's own document has none.
pub(crate) fn title_of(core: &Core) -> (String, Option<String>) { let page = core.whole_shared(); (page.title.text.clone(), page.icon.clone()) }

/// Why page `id`'s last save from here was refused, while it is.
pub(crate) fn trouble(id: &str) -> Option<String> { UNSAVED.with(|u| u.borrow().get(id).cloned()) }

/// Page `id` was edited in a view inside another since it was last saved.
pub(crate) fn changed(id: &str) -> bool { CHANGED.with(|c| c.borrow().contains(id)) }

/// Page `id`'s file may have changed outside while only views inside other pages show it: they follow it. What is typed
/// there and not saved is, which merges the two. (A window showing the page looks itself: `Workspace::refresh_external`.)
pub(crate) fn look(id: &str, cx: &mut App) {
    let all = editors(id, None);
    let (Some(store), false) = (store(cx), all.is_empty()) else { return };
    if !showing(id, cx).is_empty() { return }
    if all.iter().any(|e| { let c = &e.read(cx).core; c.scope_typed() && c.scope_lost().is_none() }) || changed(id) { save_any(id, cx); }
    // (what is not saved is not written over by what is there)
    if changed(id) || !typed(id, cx).is_empty() { return }
    match store.with(Some(id), |s| s.refresh_external(id)) {
        Ok(Some(doc)) => {
            let core = Core::new(doc);
            for e in behind(id, cx).iter().chain(&editors(id, None)) { e.update(cx, |e, cx| e.receive_markdown(&core, cx)); }
            copies_soon(id, cx);
        }
        Ok(None) => {}
        // The file is gone. (One that can't be read just now is looked at again with the next change.)
        Err(_) if gone(id, &store) => lose_all(id, cx),
        Err(e) => log::warn!("{id}: {e:#}"),
    }
    bars_soon(id, cx);
}

/// Page `id`'s file is not there any more: every section of it is lost.
fn lose_all(id: &str, cx: &mut App) {
    let all = wholes(id, cx);
    let out = editors(id, None).into_iter().filter(|e| { let c = &e.read(cx).core; c.is_within() && c.scope_lost().is_none() }).map(|e| (e, crate::store::NotWithin::Lost(fdl_core::sections::Found::Missing), None)).collect();
    set_out(id, out, None, None, &all, cx);
}

/// What the windows do for page `id` once this update is done: the one these views are in is being updated now.
fn later(id: &str, cx: &mut App, f: impl FnOnce(&Host, &str, &mut App) + 'static) { let id = id.to_string(); if host().is_some() { cx.defer(move |cx| if let Some(h) = host() { f(h, &id, cx) }) } }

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
/// What a section has that is lost, or could not be saved, is that view's alone.
pub(crate) fn mirror(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    editor.update(cx, |e, _| e.core.scope_edited());
    if !editor.read(cx).core.in_step() { return }
    CHANGED.with(|c| c.borrow_mut().insert(id.to_string()));
    if !editor.read(cx).core.is_within() { BESIDE.with(|b| b.borrow_mut().insert(id.to_string())); }
    let core = editor.read(cx).core.clone();
    if let Some(host) = host() { (host.mirror)(id, &core, cx) }
    for e in editors(id, Some(editor)) { e.update(cx, |e, cx| e.receive_document(&core, cx)); }
}

/// Write `editor`'s document now; the library's lists follow. A file named after its title moves
/// with a new one: the returned row says where it is. Of a section, all that are typed in of its page are written. None: what is in `editor` is not in the file.
pub(crate) fn save(id: &str, editor: &Entity<Editor>, cx: &mut App) -> Option<crate::table::NoteSaved> {
    let store = store(cx)?;
    // The window's own save of the page is on its way on another thread (`Store::save_job`): what it writes is not a change made outside, so after it.
    if store.with(Some(id), |s| Ok(s.saving(id))).unwrap_or(false) && !LEAVING.get() { save_after(id, cx); return None }
    let within = editor.read(cx).core.is_within();
    let done = if within { write_sections(id, None, &store, cx) } else {
        let all = wholes(id, cx);
        before_saving(id, &all, cx);
        let doc = editor.read(cx).core.doc.clone();
        let r = store.with(Some(id), |s| s.save_editor(id, &doc));
        if r.is_ok() { page_saved(id, true, cx); }
        r.map(Some)
    };
    match done {
        Ok(meta) => {
            let wrote = meta.is_some();
            // (a view of all of the page may have more, which is its own to save)
            let left = within && (editors(id, None).iter().any(|e| !e.read(cx).core.is_within()) || BESIDE.with(|b| b.borrow().contains(id)) && !behind(id, cx).is_empty());
            if left { UNSAVED.with(|u| u.borrow_mut().remove(id)); } else { saved_now(id); }
            // changed outside since it was read: the save merged the two, every view of it takes the merge,
            // and where both changed the same words its bar comes up, as when a window saves
            take_merge(id, &store, cx);
            copies_soon(id, cx);
            bars_soon(id, cx);
            // (one refused has what is not in the file)
            let core = editor.read(cx).core.clone();
            let doc = if core.in_step() { core.whole().into_owned() } else { store.with(Some(id), |s| Ok(s.as_read(id))).ok().flatten()? };
            let meta = match meta { Some(m) => m, None => store.listed(|tops| tops.iter().flat_map(|r| &r.1).find(|e| e.id == id).map(|e| e.meta.clone()))? };
            editor.update(cx, |e, _| e.modified = meta.modified);
            let saved = crate::table::NoteSaved { id: id.to_string(), title: doc.title.text.clone(), icon: doc.icon.clone(), body: doc.plain_text().into(), meta };
            if wrote { store.update_listed(id, |e| { (e.title, e.icon, e.body) = (saved.title.clone(), saved.icon.clone(), saved.body.clone()); e.meta.rel = saved.meta.rel.clone(); e.meta.modified = saved.meta.modified; }); }
            (!core.only_here() && core.in_step()).then_some(saved)
        }
        Err(e) => {
            log::error!("保存失败 {id}: {e:#}");
            // Its file is not there: a section keeps what it has.
            if within && gone(id, &store) { lose_all(id, cx); saved_now(id); bars_soon(id, cx); return None }
            // Nothing is given up: the text stays in the editor and is tried again while it is shown (a
            // file cut down outside, until it is whole again or its bar is answered: `Store::shrunk`).
            let (first, id, ed) = (UNSAVED.with(|u| u.borrow_mut().insert(id.to_string(), format!("{e:#}")).is_none()), id.to_string(), editor.downgrade());
            editor.update(cx, |_, cx| cx.notify());
            bars_soon(&id, cx);
            if first { cx.spawn(async move |cx| loop {
                cx.background_executor().timer(crate::store::SHRUNK_WAIT + std::time::Duration::from_millis(500)).await;
                let Some(ed) = ed.upgrade() else { break };
                if !cx.update(|cx| UNSAVED.with(|u| u.borrow().contains_key(&id)) && { save(&id, &ed, cx); UNSAVED.with(|u| u.borrow().contains_key(&id)) }) { break }
            }).detach(); }
            None
        }
    }
}

/// `save_any` of page `id` in a moment, once.
fn save_after(id: &str, cx: &mut App) {
    if !AFTER.with(|a| a.borrow_mut().insert(id.to_string())) { return }
    let id = id.to_string();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
        cx.update(|cx| { AFTER.with(|a| a.borrow_mut().remove(&id)); save_any(&id, cx); });
    }).detach();
}

/// A save that merged a change made outside: every view of the page takes the merge.
fn take_merge(id: &str, store: &SharedStore, cx: &mut App) {
    let Ok(Some(m)) = store.with(Some(id), |s| Ok(s.take_outside_merge(id))) else { return };
    if let Some(d) = &m.doc { for e in editors(id, None) { e.update(cx, |e, cx| e.receive_external(d, cx)); } }
    if host().is_some() { later(id, cx, move |h, id, cx| (h.merged)(id, m, cx)); }
}

/// Page `id` as a view of all of it had it, `doc`, that is gone or going: written (true), or a recovery copy. The cards of it follow, as after any save.
fn write_or_keep(id: &str, doc: &fdl_core::model::Document, store: &SharedStore, cx: &mut App) -> anyhow::Result<bool> {
    let wrote = store.with(Some(id), |s| s.save_or_keep(id, doc))?.is_some();
    if wrote { page_saved(id, true, cx); take_merge(id, store, cx); }
    Ok(wrote)
}

/// Whatever is typed in page `id`'s views and not saved, saved.
fn save_any(id: &str, cx: &mut App) {
    let of = editors(id, None);
    if let Some(e) = of.iter().find(|e| { let c = &e.read(cx).core; c.scope_typed() && c.scope_lost().is_none() }) { save(id, e, cx); }
    if !changed(id) { return }
    if let Some(e) = of.iter().find(|e| !e.read(cx).core.is_within()) { save(id, e, cx); return }
    // One that is gone left what was typed in it to the tab behind, which takes what was merged just now first (`take_merge`).
    if showing(id, cx).is_empty() && !behind(id, cx).is_empty() { later(id, cx, |h, id, cx| if changed(id) && let Some(e) = (h.behind)(id, cx).into_iter().next() { save(id, &e, cx); }); }
    else if typed(id, cx).is_empty() { saved_now(id); }
}

/// Page `id`'s edits are written now, wherever they are typed, for a change to its file. False when some are not. (Asked while no window is being updated.)
pub(crate) fn save_now(id: &str, cx: &mut App) -> bool {
    // (the windows first: a save of theirs on its way is waited for)
    if !host().is_none_or(|h| (h.save)(id, cx)) { return false }
    save_any(id, cx);
    typed(id, cx).is_empty() && !changed(id)
}

/// What is typed in page `id`'s sections is in its file, or in no page but its own.
pub(crate) fn settle(id: &str, cx: &mut App) { if !typed(id, cx).is_empty() { save_any(id, cx); } }

fn saved_now(id: &str) -> bool { BESIDE.with(|b| b.borrow_mut().remove(id)); let u = UNSAVED.with(|u| u.borrow_mut().remove(id)).is_some(); CHANGED.with(|c| c.borrow_mut().remove(id)) || u }

/// Page `id`'s file is not there any more, nor under another name.
fn gone(id: &str, store: &SharedStore) -> bool { store.file_path(id).is_none_or(|p| matches!(p.try_exists(), Ok(false))) }

/// `save_open` as the app quits, called from within a window's own update. The windows have saved their pages by then.
pub(crate) fn save_quitting(cx: &mut App) -> anyhow::Result<()> { QUITTING.set(true); let r = save_open(cx); QUITTING.set(false); r }

/// The app is quitting, or a window closing: every page edited in such a view is written now, not a moment later, and
/// one that can't be is a recovery copy. An error when one can be neither: only its editor has the text.
pub(crate) fn save_open(cx: &mut App) -> anyhow::Result<()> {
    let Some(store) = store(cx) else { return Ok(()) };
    let open: Vec<(String, Entity<Editor>)> = OPEN.with(|o| o.borrow().iter().filter_map(|(i, e)| Some((i.clone(), e.upgrade()?))).collect());
    let mut ids: Vec<String> = CHANGED.with(|c| c.borrow().iter().cloned().collect());
    ids.extend(open.iter().filter(|(_, e)| { let c = &e.read(cx).core; c.scope_typed() && c.scope_lost().is_none() }).map(|(i, _)| i.clone()));
    ids.sort();
    ids.dedup();
    let mut failed = None;
    let mut said = |id: &str, e: anyhow::Error| { log::error!("恢复副本 {id}: {e:#}"); if failed.is_none() { failed = Some(e); } };
    LEAVING.set(true);
    for id in ids {
        save_any(&id, cx);
        // (a section's page is not written another way than its save would. Still unsaved: should the app go on, it is tried again)
        if let Some(e) = typed(&id, cx).first() { let doc = e.read(cx).core.whole().into_owned(); let all = wholes(&id, cx); if let Err(e) = keep(&id, &doc, &all, cx) { said(&id, e) } }
        else if changed(&id) && let Some(e) = editors(&id, None).into_iter().find(|e| !e.read(cx).core.is_within()) {
            let doc = e.read(cx).core.doc.clone();
            if let Err(e) = write_or_keep(&id, &doc, &store, cx) { said(&id, e) }
        }
    }
    // What sections no longer in their pages have, and those that could not be saved: only in their editors.
    for (id, ed) in open {
        if !ed.read(cx).core.only_here() { continue }
        let doc = ed.read(cx).core.whole().into_owned();
        let all = wholes(&id, cx);
        match keep(&id, &doc, &all, cx) { Ok(()) => ed.update(cx, |e, _| if e.core.scope_lost().is_some() { e.core.scope_kept() }), Err(e) => said(&id, e) }
    }
    LEAVING.set(false);
    failed.map_or(Ok(()), Err)
}

/// A view of page `id` is gone, `core` what it had. What was typed in it and is in no other view that saves it is written, or a
/// recovery copy, as in `save_open`; the library forgets the page unless a window, a tab behind or another view still shows it.
fn let_go(id: &str, core: &Core, cx: &mut App) {
    let Some(store) = store(cx) else { return };
    // (as in `save`: after the window's own save on its way. What is only here is not left to wait: should the app quit, nothing else has it)
    let mut only = false;
    if core.is_within() && core.scope_typed() && core.scope_lost().is_none() && !LEAVING.get() && store.with(Some(id), |s| Ok(s.saving(id))).unwrap_or(false) {
        if core.in_step() {
            let (id, mut core, store) = (id.to_string(), core.clone(), store.clone());
            cx.spawn(async move |cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
                cx.update(|cx| {
                    let all = wholes(&id, cx);
                    // (that save had what is typed in it, as those still shown are told by `page_saved_as`)
                    let live = live_page(&id, &all, cx);
                    let with = live.is_some();
                    if let Some(p) = live { core.follow(p, None); }
                    // (no other view has it any more, and what was written in the file since is not in it: an edit of what that had then)
                    else if let Some(was) = core.scope_filed().map(|f| f.was.to_vec()) { core.set_apart(was); }
                    if with && core.in_step() && let Some(file) = store.with(Some(&id), |s| Ok(s.as_read(&id))).ok().flatten() { core.filed_in(&file); }
                    let_go(&id, &core, cx)
                });
            }).detach();
            return
        }
        only = true;
    }
    let all = wholes(id, cx);
    let whole = !all.is_empty();
    let kept = if core.is_within() {
        if !core.scope_typed() || core.scope_lost().is_none() && is_filed(id, core, &store) { Ok(()) }
        else if only || core.scope_lost().is_some() { keep(id, &core.whole(), &all, cx) }
        else {
            let done = write_sections(id, Some(core), &store, cx);
            page_saved(id, false, cx);
            take_merge(id, &store, cx);
            done.map(|_| ()).or_else(|e| {
                log::warn!("{id}: {e:#}");
                // (a window's page has it too, and saves it, unless it is one that can't be: `set_out`)
                if !e.is::<crate::store::NotWithin>() && core.in_step() && !showing(id, cx).is_empty() { return Ok(()) }
                keep(id, &core.whole(), &all, cx)
            })
        }
    } else if changed(id) && !whole { write_or_keep(id, &core.doc, &store, cx).map(|_| ()) } else { Ok(()) };
    if let Err(e) = kept { log::error!("恢复副本 {id}: {e:#}"); }
    copies_soon(id, cx);
    if !whole && editors(id, None).is_empty() { saved_now(id); store.forget_loaded(id); }
}

/// `editor` is no longer shown (`let_go`).
pub(crate) fn close(id: &str, editor: &Entity<Editor>, cx: &mut App) {
    OPEN.with(|o| o.borrow_mut().retain(|(_, e)| e.upgrade().is_some_and(|e| &e != editor)));
    let core = editor.read(cx).core.clone();
    let_go(id, &core, cx);
    // What it had is where it is to be, once.
    editor.update(cx, |e, _| e.core.scope_kept());
}

#[cfg(test)]
mod fuzz;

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

    /// What the file has already needs no copy, but where a view of the page is without it: that one's save takes it out again.
    #[gpui::test]
    fn what_an_older_view_would_write_over_is_copied(cx: &mut TestAppContext) {
        let d = fdl_core::vfs::TestDir::new("quiet-linked-older");
        fdl_core::vfs::create_dir_all(&d).unwrap();
        fdl_core::vfs::write(d.join("Note.md"), "one\n\ntyped and saved\n").unwrap();
        let mut tops = TopFolders::transient();
        tops.add(&d).unwrap();
        let mut store = SharedStore::with_top_folders(tops);
        let id = store.list().iter().find(|e| e.title == "Note").unwrap().id.clone();
        cx.update(|cx| cx.set_global(store.clone()));
        let window = cx.add_window(|_, _| Nothing);
        let editor = window.update(cx, |_, window, cx| open(&id, window, cx).unwrap()).unwrap();
        let copies = || { let mut v = vec![]; store.each(|s| v.extend(fdl_core::vfs::read_dir(s.copies_folder()).into_iter().flatten().flatten().map(|e| fdl_core::vfs::read_to_string(e.path()).unwrap()))); v };
        cx.update(|cx| {
            let doc = editor.read(cx).core.doc.clone();
            super::keep(&id, &doc, &[], cx).unwrap();
            assert!(copies().is_empty());
            let mut core = editor.read(cx).core.clone();
            core.doc.blocks[1].text = crate::model::RichText::plain("before that");
            editor.update(cx, |e, cx| e.receive_document(&core, cx));
            super::keep(&id, &doc, &[], cx).unwrap();
            assert!(copies().iter().any(|c| c.contains("typed and saved")), "{:?}", copies());
        });
    }
}

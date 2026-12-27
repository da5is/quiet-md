//! The window's side of the graph (`graph`): which vault it is of, its tab, the note it follows, and
//! what a click on a node opens.
use crate::app::Workspace;
use crate::design::{Toast, ToastTone};
use crate::graph::{GraphAsk, GraphView};
use crate::l10n::tr;
use crate::shell::{OpenIn, View};
use crate::tabs::GRAPH;
use gpui::{prelude::FluentBuilder, *};

/// The graph's view, answered here.
pub(crate) fn view(store: crate::shared_store::SharedStore, window: &mut Window, cx: &mut Context<Workspace>) -> (Entity<GraphView>, Subscription) {
    let view = cx.new(|cx| GraphView::new(store, cx));
    let sub = cx.subscribe_in(&view, window, |w, _, ask: &GraphAsk, window, cx| match ask {
        GraphAsk::Open { id, how } => { w.open_in(id, *how, window, cx); }
        // a dot pressed in passing makes no file: asked first
        GraphAsk::Missing { name, from } => {
            let (ws, n, from) = (cx.entity().downgrade(), name.clone(), from.clone());
            w.show_toast_with(Toast::new(ToastTone::Info, crate::localized_format!("还没有「{name}」这篇笔记", "There is no note “{name}” yet"))
                .action(tr("新建", "Create"), move |window, cx| { let _ = ws.update(cx, |w, cx| w.make_linked_page(&from, &n, OpenIn::Here, window, cx)); }), cx);
        }
    });
    (view, sub)
}

/// A page of the vault the window is in: the page in front, else one of the top-level folder in front.
/// None: no vault, and so no graph.
pub(crate) fn vault_page(w: &Workspace) -> Option<String> {
    let of = |id: &str| w.store.with(Some(id), |s| Ok(if s.in_vault(id) { Some(id.to_string()) } else { s.any_vault_page() })).ok().flatten();
    match w.page_in_front() { Some(id) => of(&id), None => None }
        .or_else(|| { let top = w.store.active_top()?; w.store.in_top(&top, |s| Ok(s.any_vault_page())).ok().flatten() })
}

/// 关系图 (`local`: around the note in front), in a tab of its own.
pub(crate) fn open(w: &mut Workspace, local: bool, window: &mut Window, cx: &mut Context<Workspace>) {
    if w.layer_open(window) || w.still_loading(cx) { return }
    let Some(page) = vault_page(w) else { return w.show_toast_kind(crate::ui::ToastKind::Info, tr("关系图只用于 Obsidian 仓库", "The graph is for Obsidian vaults"), cx) };
    let note = w.current.clone().filter(|id| w.view == View::Doc && *id == page);
    let local = local && (note.is_some() || w.graph.read(cx).has_note());
    w.graph.update(cx, |g, cx| g.open(page, note, Some(local), cx));
    if w.view == View::Graph { return cx.notify() }
    if !w.tabs_on() { w.show_view(View::Graph, cx) }
    else if let Some(t) = w.tab_showing(GRAPH) { w.activate_tab(t, window, cx); }
    else { w.new_tab(Some(GRAPH.into()), true, window, cx); }
    let f = w.graph.read(cx).focus.clone();
    window.focus(&f, cx);
}

/// The note in front, for the graph around it.
pub(crate) fn follow(w: &mut Workspace, cx: &mut Context<Workspace>) {
    if w.view != View::Doc { return }
    let Some(id) = &w.current else { return };
    if w.graph.read(cx).follows(id) { return }
    w.graph.update(cx, |g, cx| g.follow(id, cx));
}

pub(crate) fn render(w: &mut Workspace, cx: &mut Context<Workspace>) -> AnyElement {
    // back from the last run in this tab: of the vault it is in now
    if !w.graph.read(cx).is_open() && let Some(p) = vault_page(w) { w.graph.update(cx, |g, cx| g.open(p, None, None, cx)); }
    let header = crate::app::regions::page_header(w, tr("关系图", "Graph"), 26., cx);
    let none = !w.graph.read(cx).is_open();
    div().size_full().flex().flex_col().child(header)
        .when(none, |d| d.child(crate::trash::empty_state("illus/empty-list.svg", tr("关系图只用于 Obsidian 仓库", "The graph is for Obsidian vaults"))))
        .when(!none, |d| d.child(div().flex_1().min_h_0().child(w.graph.clone())))
        .into_any_element()
}

//! The window's side of the command palette (`command_palette`): what it lists, by what the window
//! shows now, and running what is picked where the keyboard was.
use crate::app::{Layer, Workspace};
use crate::command_palette::{Command, CommandPalette, Now, PaletteAsk, Run, applies, collect};
use crate::l10n::tr;
use crate::shell::View;
use gpui::*;

/// The palette while it is open, and where the keyboard was.
pub(crate) struct Palette { pub(crate) layer: Layer<CommandPalette>, back: Option<FocusHandle> }

/// ⌘P: opens it, or closes it.
pub(crate) fn toggle(w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    if w.palette.is_some() { return close(w, window, cx) }
    if w.layer_open(window) || w.still_loading(cx) { return }
    w.close_menus();
    // a page's commands are its text's, wherever the keyboard is: in it already, or it goes there
    let page = w.editor.as_ref().filter(|_| w.view == View::Doc).map(|e| e.read(cx).focus.clone());
    let back = match &page { Some(p) if !p.contains_focused(window, cx) => page, _ => window.focused(cx) };
    let list = commands(w, back.as_ref(), window, cx);
    let view = cx.new(|cx| CommandPalette::new(list, window, cx));
    let sub = cx.subscribe_in(&view, window, |w, _, ask: &PaletteAsk, window, cx| {
        close(w, window, cx);
        if let PaletteAsk::Run(run) = ask {
            match run.clone() {
                Run::Action(a) => window.dispatch_action(a.boxed_clone(), cx),
                Run::Call(f) => cx.defer_in(window, move |_, window, cx| { let f = f.clone(); window.defer(cx, move |window, cx| f(window, cx)) }),
            }
        }
    });
    w.palette = Some(Palette { layer: Layer { view, _sub: sub }, back });
    cx.notify();
}

fn close(w: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(p) = w.palette.take() else { return };
    let back = p.back.unwrap_or_else(|| w.focus.clone());
    window.focus(&back, cx);
    cx.notify();
}

fn now(w: &mut Workspace, cx: &mut Context<Workspace>) -> Now {
    let shown = w.doc_shown(cx);
    let text = shown.as_ref().is_some_and(|s| s.page == crate::docmenu::Page::Doc);
    let editor = w.editor.as_ref().filter(|_| text).map(|e| e.read(cx));
    let (selection, locked, markdown) = editor.map_or((false, false, false), |e| (!e.core.sel.is_collapsed() || e.core.block_sel.is_some(), e.read_only || e.locked, e.markdown));
    let page = w.page_in_front();
    let entries = &w.entries;
    let mut go = |dir| { let to = w.nav.target(dir, |id| entries.iter().any(|e| e.id == id && e.meta.folder.is_none())).is_some(); w.nav.going = None; to };
    let (back, forward) = (go(crate::nav_history::Dir::Back), go(crate::nav_history::Dir::Forward));
    let names = |markdown| {
        fn walk(m: Menu, out: &mut Vec<&'static str>) { for i in m.items { match i { MenuItem::Submenu(m) => walk(m, out), MenuItem::Action { action, .. } => out.push(action.name()), _ => {} } } }
        let mut out = vec![];
        for m in crate::app::menu_bar(markdown) { walk(m, &mut out); }
        out
    };
    let kept = names(true);
    let mut not_markdown = names(false);
    not_markdown.retain(|n| !kept.contains(n));
    Now {
        text, markdown, selection, back, forward, not_markdown,
        writes: text && !locked,
        reading: w.reading(),
        vaulted: shown.as_ref().is_some_and(|s| s.vaulted),
        vault: crate::app::graph::vault_page(w).is_some(),
        days: w.has_daily(),
        up: page.as_ref().is_some_and(|id| w.ancestors(id).last().is_some()),
        page: page.is_some(),
        tabs: w.tabs.panes[w.tabs.focused()].tabs.len(),
        splits: w.tabs_on(),
        closed: !w.tabs.closed.is_empty(),
    }
}

/// Every command that applies now: the menu bar's, the page's 「…」, the shortcuts'.
fn commands(w: &mut Workspace, focus: Option<&FocusHandle>, window: &mut Window, cx: &mut Context<Workspace>) -> Vec<Command> {
    let now = now(w, cx);
    let shown = w.doc_shown(cx);
    let heard = |a: &dyn Action| match focus { Some(f) => window.is_action_available_in(a, f, cx), None => window.is_action_available(a, cx) };
    let keep = |a: &dyn Action| applies(a.name(), &now) && heard(a);
    let find = |name: &str| cx.build_action(name, None).ok();
    // the app's own menu (关于, 退出) is the least looked for: after the others
    let mut menus = crate::app::menu_bar(now.markdown);
    menus.rotate_left(1);
    let mut rest = collect(menus, crate::shortcuts::rows(cx), find, keep);
    // (设置 lists only the shortcuts that can be changed)
    for c in &mut rest { if c.key.is_empty() && let Run::Action(a) = &c.run { c.key = crate::shortcuts::key_of(cx, a.name()); } }
    let mut out = vec![];
    if let Some(shown) = shown {
        let ws = cx.entity().downgrade();
        let page = tr("页面", "Page");
        for (row, export) in crate::docmenu::commands(&shown) {
            // the same command as an action already listed, or one that doesn't apply (编辑模式 while editing)
            if row.keys.is_some_and(|(action, _)| crate::shortcuts::label(action).is_some()) { continue }
            let (ws, act) = (ws.clone(), row.act.clone());
            out.push(Command {
                id: row.id.into(), key: String::new(), also: vec![],
                label: row.label.into(), group: if export { format!("{page} › {}", tr("导出", "Export")).into() } else { page.into() },
                run: Run::Call(std::rc::Rc::new(move |window, cx| { let _ = ws.update(cx, |w, cx| w.doc_act(act.clone(), window, cx)); })),
            });
        }
    }
    out.append(&mut rest);
    out
}

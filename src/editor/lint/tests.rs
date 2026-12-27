use super::*;
// (not GPUI's, which the line above brings too)
use core::prelude::v1::test;
use super::super::core::{Pos, Selection};
use crate::shared_store::SharedStore;
use fdl_core::top_folders::TopFolders;
use gpui::{TestAppContext, VisualTestContext, px, size};
use std::time::Duration;

struct Shown { dir: fdl_core::vfs::TestDir, store: SharedStore, editor: Entity<Editor>, id: String, cx: VisualTestContext, _saves: Subscription }

const NOTE: &str = "# Garden\nfirst line \n* one \n* two \n\n\n\n_x_ last ";

/// Page `pages/Garden.md` of a vault, saved as the window saves it.
fn open(name: &str, text: &str, cx: &mut TestAppContext) -> Shown {
    crate::prefs::set_lint_on_save(true, true);
    let dir = fdl_core::vfs::TestDir::new(&format!("quiet-lint-{name}")).canonical();
    for (p, t) in [(".obsidian/app.json", "{}"), ("pages/Garden.md", text)] { let p = dir.join(p); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, t).unwrap(); }
    let mut tops = TopFolders::transient();
    tops.add(&dir).unwrap();
    let mut store = SharedStore::with_top_folders(tops);
    let id = store.list().iter().find(|e| e.meta.rel == "pages/Garden.md").unwrap().id.clone();
    cx.update(|cx| cx.set_global(store.clone()));
    let (s, i) = (store.clone(), id.clone());
    let (editor, mut cx) = crate::design::kit::test_window(cx, move |window, cx| cx.new(|cx| {
        let mut e = Editor::new(s.load_for_edit(&i, false).unwrap(), 0, None, window, cx);
        (e.markdown, e.core.markdown, e.doc_id) = (true, true, i);
        e
    }));
    let (s, i) = (store.clone(), id.clone());
    let saves = cx.update(|_, cx| cx.subscribe(&editor, move |ed, ev: &EditorEvent, cx| if matches!(ev, EditorEvent::Save) { let doc = ed.read(cx).core.doc.clone(); s.with(Some(&i), |s| s.save_editor(&i, &doc)).unwrap(); }));
    cx.simulate_resize(size(px(900.), px(700.)));
    let mut v = Shown { dir, store, editor, id, cx, _saves: saves };
    v.settle();
    v
}

impl Shown {
    fn settle(&mut self) { for _ in 0..4 { self.cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); }); self.cx.run_until_parked(); } self.cx.executor().advance_clock(Duration::from_millis(50)); }
    fn edit<R>(&mut self, f: impl FnOnce(&mut Editor, &mut Window, &mut Context<Editor>) -> R) -> R { let e = self.editor.clone(); let r = self.cx.update(|window, cx| e.update(cx, |e, cx| f(e, window, cx))); self.settle(); r }
    fn file(&self) -> String { std::fs::read_to_string(self.dir.join("pages/Garden.md")).unwrap() }
    fn types(&mut self, after: &'static str, words: &'static str) {
        self.edit(|e, window, cx| {
            let mut at = None;
            e.core.doc.for_each_block(|b| if b.text.text.contains(after) { at = Some(Pos::new(b.id, b.text.text.find(after).unwrap() + after.len())) });
            e.core.sel = Selection::caret(at.unwrap());
            e.core.insert_text(words);
            e.changed(window, cx);
        });
    }
    fn save(&mut self) { self.edit(|e, window, cx| { cx.emit(EditorEvent::Save); e.lint_edited(window, cx) }); }
}

/// Ctrl+S lints the lines typed in and keeps the caret; undo brings the file back to the byte.
#[gpui::test]
fn ctrl_s_lints_what_was_typed_in(cx: &mut TestAppContext) {
    let mut v = open("ctrl-s", NOTE, cx);
    v.save();
    assert_eq!(v.file(), NOTE);
    v.types("two", "!");
    let caret = v.edit(|e, _, _| e.core.sel);
    v.save();
    let linted = "# Garden\nfirst line \n* one \n* two!\n\n_x_ last ";
    assert_eq!(v.file(), linted);
    assert_eq!(v.edit(|e, _, _| e.core.sel), caret);
    v.edit(|e, window, cx| { assert!(e.core.undo()); e.changed(window, cx); cx.emit(EditorEvent::Save); });
    assert_eq!(v.file(), NOTE.replace("two ", "two!"));
    v.edit(|e, window, cx| { assert!(e.core.redo()); e.changed(window, cx); cx.emit(EditorEvent::Save); });
    assert_eq!(v.file(), linted);
    v.edit(|e, window, cx| { while e.core.undo() {} e.changed(window, cx); cx.emit(EditorEvent::Save); });
    // (the space typing after took away is its line's)
    assert_eq!(v.file().replace("two\n", "two \n"), NOTE);
    // Turned off, a save only saves.
    crate::prefs::set_lint_on_save(false, true);
    v.types("last", "!");
    v.save();
    crate::prefs::set_lint_on_save(true, true);
    assert!(v.file().ends_with("_x_ last!"), "{}", v.file());
}

/// Ctrl+S lints by what the vault says: with no Linter only where it was switched on, and never by settings that can't be read, which is said once.
#[gpui::test]
fn ctrl_s_lints_only_where_it_is_asked_to(cx: &mut TestAppContext) {
    let mut v = open("asked", NOTE, cx);
    // (how often it was said since the last look)
    let said = |v: &mut Shown| v.cx.update(|window, cx| { let n = std::cell::Cell::new(0); crate::design::toast::dismiss_where(window.window_handle(), |_, t| { let is = t == unread(); n.set(n.get() + usize::from(is)); is }, cx); n.get() });
    crate::prefs::set_lint_on_save(true, false);
    v.types("two", "!");
    v.save();
    assert_eq!((v.file(), said(&mut v)), (NOTE.replace("two ", "two!"), 0));
    let settings = v.dir.join(".obsidian/plugins/obsidian-linter/data.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "{\"ruleConfigs\":{\"trailing-spa").unwrap();
    for n in [1, 0] { v.types("two", "!"); v.save(); assert_eq!(said(&mut v), n); }
    v.edit(|e, window, cx| e.lint_note(window, cx));
    assert!(!v.edit(|e, _, _| e.lint_asks()));
    assert_eq!((v.file(), said(&mut v)), (NOTE.replace("two ", "two!!!"), 1), "said each time it is asked for");
    std::fs::write(&settings, "{\"ruleConfigs\":{\"consecutive-blank-lines\":{\"enabled\":true}}}").unwrap();
    v.types("two", "!");
    v.save();
    assert_eq!(v.file(), NOTE.replace("two ", "two!!!!").replace("\n\n\n\n", "\n\n"));
}

/// 整理这篇笔记 shows what it would do, does nothing until told to, and puts heading levels right only when asked.
#[gpui::test]
fn the_whole_note_is_asked_about_first(cx: &mut TestAppContext) {
    let text = format!("{NOTE}\n### Deep\n");
    let mut v = open("ask", &text, cx);
    v.edit(|e, window, cx| e.lint_note(window, cx));
    assert!(v.edit(|e, _, _| e.lint_asks()));
    assert_eq!(v.file(), text);
    v.edit(|e, _, cx| e.close_lint(cx));
    assert_eq!((v.edit(|e, _, _| e.lint_asks()), v.file()), (false, text.clone()));
    v.edit(|e, window, cx| e.lint_note(window, cx));
    v.edit(|e, window, cx| e.apply_lint(window, cx));
    let linted = "# Garden\n\nfirst line\n* one\n* two\n\n_x_ last\n\n### Deep\n";
    assert_eq!(v.file(), linted);
    v.edit(|e, window, cx| e.lint_note(window, cx));
    v.edit(|e, window, cx| { let p = e.lint.shown.as_mut().unwrap(); assert!(p.linted.changes.is_empty()); p.with_levels = true; e.apply_lint(window, cx) });
    assert_eq!(v.file(), linted.replace("### Deep", "## Deep"));
    assert!(v.edit(|e, _, _| matches!(e.core.doc.blocks.last().unwrap().kind, crate::model::BlockKind::Heading { level: 2, .. })));
    v.edit(|e, window, cx| { e.core.undo(); e.core.undo(); e.changed(window, cx); cx.emit(EditorEvent::Save); });
    assert_eq!(v.file(), text);
    // Nothing left to say: no dialog.
    v.edit(|e, window, cx| { e.core.redo(); e.core.redo(); e.changed(window, cx); cx.emit(EditorEvent::Save); });
    v.edit(|e, window, cx| e.lint_note(window, cx));
    assert!(!v.edit(|e, _, _| e.lint_asks()));
}

/// An empty page of a vault stays at zero bytes, whatever is pressed.
#[gpui::test]
fn an_empty_topic_stays_empty(cx: &mut TestAppContext) {
    let mut v = open("empty", "", cx);
    v.save();
    v.edit(|e, window, cx| e.lint_note(window, cx));
    assert!(!v.edit(|e, _, _| e.lint_asks()));
    assert_eq!(std::fs::metadata(v.store.file_path(&v.id).unwrap()).unwrap().len(), 0);
}

/// `- ![[Plan.docx]]` is a card in the item.
#[gpui::test]
fn a_file_alone_in_an_item_is_a_card(cx: &mut TestAppContext) {
    let v = &mut open("card", "- ![[Plan.docx]]\n- [ ] ![[Plan.docx]]\n\t- under\n1. ![[Notes]]\n", cx);
    let kinds = v.edit(|e, _, _| e.core.doc.blocks.iter().map(|b| (b.text.is_empty(), b.children[0].file_embed().map(str::to_string), matches!(b.children[0].kind, crate::model::BlockKind::Embed { .. }), b.children.len())).collect::<Vec<_>>());
    assert_eq!(kinds, [(true, Some("Plan.docx".into()), true, 1), (true, Some("Plan.docx".into()), true, 2), (true, None, true, 1)]);
    v.types("under", "!");
    v.save();
    assert_eq!(v.file(), "- ![[Plan.docx]]\n- [ ] ![[Plan.docx]]\n\t- under!\n1. ![[Notes]]\n");
}

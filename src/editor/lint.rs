//! Linting a page of an Obsidian vault as its Linter does (`fdl_core::lint`; docs/design/obsidian-vault.md, 6.4).
//! Ctrl+S saves the page, then lints the lines edited in it since it was opened or last linted; the autosave never
//! does. 整理这篇笔记 is for the whole note: what would change is shown first, by rule, with heading levels that skip
//! one apart, for a person to say yes to. Either is one step to undo, and the caret stays on its character.

use super::view::{Editor, EditorEvent};
use crate::design::{self as design, Button, Pointer as _, Switch, color, text};
use crate::editor_ui::ToastKind;
use crate::l10n::tr;
use fdl_core::lint::{Change, Linted, Refused, Rule, fix_levels, follow};
use gpui::{prelude::FluentBuilder, *};

#[derive(Default)]
pub(super) struct LintUi { shown: Option<Preview>, focus: Option<design::DialogFocus>, run: Option<Task<()>> }

/// What 整理这篇笔记 would do, while it is asked.
struct Preview {
    /// The page's file, and the editor's `generation`, as it was looked at.
    text: String,
    generation: u64,
    linted: Linted,
    /// The heading levels put right on top of it, when some skip one; made only when asked for.
    levels: Option<Linted>,
    with_levels: bool,
    scroll: ScrollHandle,
}

/// Rows of the diff drawn at most: a dialog is no place to read more.
const MOST_ROWS: usize = 400;

/// What a rule is called.
pub(crate) fn rule_name(r: Rule) -> &'static str {
    match r {
        Rule::FileNameHeading => tr("新笔记以文件名作一级标题", "File name as heading in a new note"),
        Rule::HeaderIncrement => tr("标题逐级递进（只提示）", "Headings go down one level at a time (only reported)"),
        Rule::HeadingBlankLines => tr("标题前后空一行", "Blank lines around headings"),
        Rule::EmptyLineAroundCodeFences => tr("代码块前后空一行", "Blank lines around code blocks"),
        Rule::EmptyLineAroundTables => tr("表格前后空一行", "Blank lines around tables"),
        Rule::EmptyLineAroundBlockquotes => tr("引用前后空一行", "Blank lines around quotes"),
        Rule::EmptyLineAroundHorizontalRules => tr("分隔线前后空一行", "Blank lines around horizontal rules"),
        Rule::ConsecutiveBlankLines => tr("连续空行合为一行", "No blank lines in a row"),
        Rule::UnorderedListStyle => tr("统一列表符号", "One bullet mark"),
        Rule::OrderedListStyle => tr("统一有序列表的写法", "One style of list numbers"),
        Rule::EmphasisStyle => tr("统一斜体的写法", "One mark for emphasis"),
        Rule::StrongStyle => tr("统一粗体的写法", "One mark for bold"),
        Rule::NoBareUrls => tr("网址用 <> 括起来", "Bare links in <>"),
        Rule::TrailingSpaces => tr("去掉行尾空格", "No spaces at line ends"),
        Rule::LineBreakAtDocumentEnd => tr("文件末尾留一个换行", "One line break at the end"),
    }
}

fn store(cx: &App) -> Option<crate::shared_store::SharedStore> { cx.try_global::<crate::shared_store::SharedStore>().cloned() }

/// Why nothing is linted in a vault whose Linter's settings can't be read.
pub(crate) fn unread() -> &'static str { tr("读不出这个仓库的 Linter 设置（可能还没同步完），所以没有整理任何内容", "This vault’s Linter settings can’t be read (they may still be syncing), so nothing was linted") }

thread_local! { /// That was said after a Ctrl+S, and they could not be read since.
    static SAID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

fn rules_off() -> Vec<Rule> { crate::prefs::lint_off().iter().filter_map(|r| Rule::named(r)).collect() }

impl Editor {
    /// Whether the keys are the preview's.
    pub(super) fn lint_asks(&self) -> bool { self.lint.shown.is_some() }

    /// A lint undone, redone or made: the page's next save writes its lines as that text has them (`Store::respell`).
    pub(super) fn sync_spelling(&mut self, cx: &App) {
        // (a section's goes with its own save: `Core::scope_save`)
        if self.core.is_within() { return }
        if let Some(t) = self.core.take_respell() && let Some(s) = store(cx) { let _ = s.with(Some(&self.doc_id), |s| { s.respell(&self.doc_id, &t); Ok(()) }); }
    }

    /// After Ctrl+S: the lines edited here, once the page is on disk.
    pub(super) fn lint_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !crate::prefs::lint_on_save(true) || !self.in_vault() || self.doc_id.is_empty() || self.read_only || self.locked { return }
        match self.lint_settings(cx) {
            Err(_) => { if !SAID.replace(true) { self.toast_kind(ToastKind::Error, unread(), cx); } return }
            Ok(Some(s)) if crate::prefs::lint_on_save(s.own) => SAID.set(false),
            Ok(_) => return,
        }
        if self.core.is_within() { return self.lint_section(window, cx) }
        let generation = self.core.generation;
        // (the save is the windows' or the day stream's, done when this update is)
        self.lint.run = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(job)) = this.update(cx, |e, cx| e.lint_job(false, cx)) else { return };
            let (job, linted) = cx.background_executor().spawn(async move { let l = job.run(); (job, l) }).await;
            let _ = this.update_in(cx, |e, window, cx| {
                // Typed in meanwhile: the next Ctrl+S has all of it.
                if e.core.generation != generation { return }
                if let Some(why) = linted.refused { return e.toast_kind(ToastKind::Error, refusal(why), cx) }
                if linted.changes.is_empty() { return e.lint_done(cx) }
                e.take_lint(job.text().to_string(), linted.text, window, cx);
            });
        }));
    }

    /// The same of a section edited in its card: only its own lines, and nothing while what is typed in it is not in the file (its section is
    /// lost, or its save was refused).
    fn lint_section(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.core.generation;
        self.lint.run = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(job)) = this.update(cx, |e, cx| if e.core.generation == generation { e.section_job(cx) } else { None }) else { return };
            let (job, linted) = cx.background_executor().spawn(async move { let l = job.run(); (job, l) }).await;
            let _ = this.update_in(cx, |e, window, cx| {
                // Typed in meanwhile, here or in another view: the next Ctrl+S has all of it.
                if e.core.generation != generation { return }
                match e.take_section(&job, &linted, cx) { Ok(true) => { e.changed_preserving_viewport(window, cx); cx.emit(EditorEvent::Save); } Ok(false) => {} Err(why) => e.toast_kind(ToastKind::Error, refusal(why), cx) }
            });
        }));
    }

    /// The lint of this section's lines edited here, for another thread.
    pub(super) fn section_job(&self, cx: &App) -> Option<fdl_core::store::LintJob> {
        if !self.core.in_step() || self.core.scope_typed() || self.core.scope_split() { return None }
        let (off, filed, hidden) = (rules_off(), self.core.scope_filed()?, self.core.scope_hidden());
        store(cx)?.with(Some(&self.doc_id), |s| Ok(if s.saving(&self.doc_id) { None } else { s.lint_section(&self.doc_id, filed, hidden, &off) })).ok().flatten()
    }

    /// The section as linted, one undo step. Whether it is to be saved.
    pub(super) fn take_section(&mut self, job: &fdl_core::store::LintJob, linted: &Linted, cx: &App) -> Result<bool, Refused> {
        let (Some(s), Some(lines), true) = (store(cx), job.section_lines(), self.core.in_step()) else { return Ok(false) };
        // (the file was saved from another view since, or written outside)
        if !s.with(Some(&self.doc_id), |s| Ok(s.reads_as_text(&self.doc_id, job.text()))).unwrap_or(false) { return Ok(false) }
        if let Some(why) = linted.refused { return Err(why) }
        if !linted.changes.is_empty() {
            let to = job.section(linted, &self.core.doc.blocks).ok_or(Refused::Reads)?;
            self.core.relined(to.blocks, to.was, to.now);
        }
        let _ = s.with(Some(&self.doc_id), |s| { s.linted_in(&self.doc_id, lines); Ok(()) });
        Ok(!linted.changes.is_empty())
    }

    fn lint_settings(&self, cx: &App) -> Result<Option<fdl_core::lint::Settings>, fdl_core::lint::Unread> {
        store(cx).and_then(|s| s.with(Some(&self.doc_id), |s| Ok(s.lint_settings(&self.doc_id))).ok()).unwrap_or(Ok(None))
    }

    fn lint_job(&self, whole: bool, cx: &App) -> Option<fdl_core::store::LintJob> {
        let off = rules_off();
        store(cx)?.with(Some(&self.doc_id), |s| Ok(if s.saving(&self.doc_id) { None } else { s.lint_job(&self.doc_id, whole, &off) })).ok().flatten()
    }

    fn lint_done(&self, cx: &App) { if let Some(s) = store(cx) { let _ = s.with(Some(&self.doc_id), |s| { s.linted(&self.doc_id); Ok(()) }); } }

    /// The page as linted, `was` its file's text and `now` what it is to be: one undo step, saved at once.
    fn take_lint(&mut self, was: String, now: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = follow(&self.core.doc.blocks, &was, &now) else { return self.toast_kind(ToastKind::Error, refusal(Refused::Reads), cx) };
        self.core.relined(next, was, now);
        self.lint_done(cx);
        self.changed_preserving_viewport(window, cx);
        cx.emit(EditorEvent::Save);
    }

    /// 整理这篇笔记: what it would change, shown first.
    pub(crate) fn lint_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only || self.locked { return self.read_only_toast(cx) }
        if !self.in_vault() || self.doc_id.is_empty() || self.core.is_within() { return self.toast_kind(ToastKind::Info, tr("只能整理 Obsidian 仓库里的笔记", "Only notes of an Obsidian vault can be linted"), cx) }
        // (one written in under today's: the preview is the page's, whose own menu it is in)
        if self.flow.is_some() { return self.toast_kind(ToastKind::Info, tr("打开这篇笔记再整理", "Open this note to lint all of it"), cx) }
        if self.lint_settings(cx).is_err() { return self.toast_kind(ToastKind::Error, unread(), cx) }
        self.core.break_coalescing();
        cx.emit(EditorEvent::Save);
        let generation = self.core.generation;
        self.lint.run = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(job) = this.update(cx, |e, cx| e.lint_job(true, cx)) else { return };
            let Some(job) = job else { let _ = this.update(cx, |e, cx| e.toast_kind(ToastKind::Info, tr("仓库的 Linter 设置里排除了这篇笔记所在的文件夹", "The vault’s Linter leaves this note’s folder alone"), cx)); return };
            let (job, linted, levels) = cx.background_executor().spawn(async move {
                let l = job.run();
                let levels = (!l.jumps.is_empty()).then(|| fix_levels(&l.text)).filter(|f| f.refused.is_none() && !f.changes.is_empty());
                (job, l, levels)
            }).await;
            let _ = this.update(cx, |e, cx| {
                if e.core.generation != generation { return }
                if let Some(why) = linted.refused { return e.toast_kind(ToastKind::Error, refusal(why), cx) }
                if linted.changes.is_empty() && levels.is_none() { return e.toast_kind(ToastKind::Success, tr("这篇笔记没有要整理的", "Nothing to lint in this note"), cx) }
                e.lint.shown = Some(Preview { text: job.text().to_string(), generation, linted, levels, with_levels: false, scroll: ScrollHandle::new() });
                cx.notify();
            });
        }));
    }

    fn close_lint(&mut self, cx: &mut Context<Self>) { self.lint.shown = None; cx.notify(); }

    fn apply_lint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.lint.shown.take() else { return };
        cx.notify();
        let now = if p.with_levels { p.levels.map_or(p.linted.text, |l| l.text) } else { p.linted.text };
        if now == p.text { return }
        // Another window or program changed the page while it was asked.
        if self.core.generation != p.generation { return self.toast_kind(ToastKind::Error, tr("笔记刚才有改动，没有整理", "The note changed meanwhile and was not linted"), cx) }
        self.take_lint(p.text, now, window, cx);
    }

    /// The preview, over the window.
    pub(super) fn lint_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.lint.shown.is_some();
        if !open && self.lint.focus.is_none() { return None }
        self.lint.focus.get_or_insert_with(|| design::DialogFocus::new(cx)).sync(open, window, cx);
        let (p, focus) = (self.lint.shown.as_ref()?, self.lint.focus.as_ref()?);
        let vp = window.viewport_size();
        let g = design::geo();
        let mut by: Vec<(Rule, usize)> = vec![];
        for c in &p.linted.changes { for r in &c.rules { match by.iter_mut().find(|b| b.0 == *r) { Some(b) => b.1 += 1, None => by.push((*r, 1)) } } }
        let small = || div().text_size(px(g.text_xs)).line_height(px(text::XS_LINE)).text_color(color::muted_foreground());
        let rules = div().flex().flex_wrap().gap(px(6.)).children(by.iter().map(|(r, n)| design::Badge::outline(format!("{} {n}", rule_name(*r)))));
        let mut rows: Vec<AnyElement> = vec![];
        for c in &p.linted.changes { change_rows(c, &mut rows); }
        if p.with_levels { for c in p.levels.iter().flat_map(|l| &l.changes) { change_rows(c, &mut rows); } }
        let more = rows.len().saturating_sub(MOST_ROWS);
        rows.truncate(MOST_ROWS);
        if more > 0 { rows.push(small().px(px(12.)).py(px(6.)).child(crate::localized_format!("还有 {} 行没有列出", "{} more lines not shown", more)).into_any_element()); }
        let nothing = rows.is_empty();
        let max = (f32::from(vp.height) - 360.).clamp(120., 420.);
        let diff = div().relative().rounded(px(design::R - 2.)).border_1().border_color(color::border()).overflow_hidden()
            .child(div().id("lint-diff").max_h(px(max)).overflow_y_scroll().track_scroll(&p.scroll).py(px(4.)).font_family(crate::editor_theme::mono_font()).text_size(px(12.)).line_height(px(18.)).children(rows))
            .child(design::scroll::bar("lint-diff", &p.scroll, design::R - 2.));
        let levels = p.levels.as_ref().map(|l| {
            let on = p.with_levels;
            let list = l.jumps.iter().take(4).map(|j| crate::localized_format!("第 {} 行：H{} 应为 H{}　{}", "Line {}: H{} should be H{}  {}", j.line, j.level, j.to, j.text)).collect::<Vec<_>>().join("\n");
            let list = if l.jumps.len() > 4 { format!("{list}\n…") } else { list };
            div().flex().items_start().gap(px(12.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.))
                    .child(tr("同时改正跳级的标题", "Also put right headings that skip a level"))
                    .child(small().child(list)))
                .child(div().id("lint-levels").relative().children(crate::devtools::anchor_probe("lint-levels")).cursor_control().child(Switch::new("lint-levels-on", on))
                    .on_click(cx.listener(|e, _, _, cx| { if let Some(p) = &mut e.lint.shown { p.with_levels = !p.with_levels; } cx.notify(); })))
        });
        let n = p.linted.changes.len();
        let about = if n == 0 { tr("只有标题跳级，别的都不用改。", "Only heading levels skip; nothing else would change.").to_string() }
            else { crate::localized_count!(n, "有 {} 处要改，内容和链接不变。应用后可以撤销。", "{} place would change; what the note says and links to stays. You can undo it.", "{} places would change; what the note says and links to stays. You can undo it.", n) };
        let me = cx.entity().downgrade();
        let (no, yes) = (me.clone(), me);
        let dialog = design::Dialog::new("lint-dialog").w(px(640.)).title(tr("整理这篇笔记", "Lint this note")).description(about)
            .closable(cx.listener(|e, _, _, cx| e.close_lint(cx)))
            .keys(focus, move |_, cx| { let _ = no.update(cx, |e, cx| e.close_lint(cx)); }, Some(move |window: &mut Window, cx: &mut App| { let _ = yes.update(cx, |e, cx| e.apply_lint(window, cx)); }))
            .when(!by.is_empty(), |d| d.child(rules))
            .when(!nothing, |d| d.child(diff))
            .children(levels)
            .footer(design::dialog::footer_buttons(window, false, [
                Button::outline("lint-no").label(crate::l10n::text("取消")).on_click(cx.listener(|e, _, _, cx| e.close_lint(cx))).into_any_element(),
                Button::primary("lint-yes").relative().children(crate::devtools::anchor_probe("lint-yes")).label(tr("应用", "Apply")).disabled(nothing).autofocus().on_click(cx.listener(|e, _, window, cx| e.apply_lint(window, cx))).into_any_element(),
            ]));
        // (a press or key in it is none of the page's)
        let layer = div().relative().w(vp.width).h(vp.height).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(design::scrim().child(dialog));
        Some(deferred(anchored().position_mode(AnchoredPositionMode::Window).position(point(px(0.), px(0.))).child(layer)).with_priority(design::layer::VIEWER).into_any_element())
    }
}

fn refusal(why: Refused) -> &'static str {
    match why {
        Refused::Reads => tr("没有整理：整理后笔记的内容会变", "Not linted: the note would read differently"),
        Refused::Routes => tr("没有整理：整理后链接归属的段落会变", "Not linted: its links would send other sections"),
    }
}

/// A change's rows: where and by which rules, then its lines, those gone and those come.
fn change_rows(c: &Change, out: &mut Vec<AnyElement>) {
    let names = c.rules.iter().map(|r| rule_name(*r)).collect::<Vec<_>>().join(tr("、", ", "));
    out.push(div().px(px(12.)).pt(px(6.)).font_family(crate::theme::ui_family()).text_color(color::muted_foreground()).child(crate::localized_format!("第 {} 行 · {}", "Line {} · {}", c.line, names)).into_any_element());
    for l in &c.old { out.push(diff_row("-", l, color::destructive())); }
    for l in &c.new { out.push(diff_row("+", l, color::success())); }
}

/// A line of a diff, gone or come.
pub(super) fn diff_row(mark: &'static str, l: &str, tint: Hsla) -> AnyElement {
    // Spaces at the end are what a rule may be about: seen as dots.
    let words = l.trim_end_matches([' ', '\t']);
    let line = if l.is_empty() { div().text_color(color::muted_foreground()).child(tr("（空行）", "(blank line)")) }
        else { div().flex_1().min_w_0().child(format!("{words}{}", l[words.len()..].replace(' ', "·").replace('\t', "→"))) };
    div().px(px(12.)).flex().gap(px(8.)).bg(design::alpha(tint, if crate::theme::dark() { 0.16 } else { 0.1 })).child(div().flex_none().text_color(tint).child(mark)).child(line).into_any_element()
}

#[cfg(test)]
mod tests;

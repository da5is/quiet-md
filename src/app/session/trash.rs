//! The 回收站 from the library session's side: putting a page back, purging pages (one write per
//! top-level folder), the unused-asset sweep.
use crate::app::{Confirm, Workspace};
use crate::l10n::display_title;
use std::path::PathBuf;
use crate::store::TrashEntry;
use crate::ui;
use crate::ui::ToastKind;
use gpui::*;
use crate::trash::{ListedTrash, PurgedTrash, TrashAsk, TrashPage};

impl Workspace {
    pub(crate) fn restore_doc(&mut self, id: &str, cx: &mut Context<Self>) {
        let file_before = self.store.track_file_changes();
        match self.store.restore(id) {
            Ok(moved) => {
                let t = crate::design::Toast::new(crate::ui::ToastKind::Success, crate::l10n::text("恢复成功"));
                // a page whose folder is gone came back to 我的文档
                self.show_toast_with(if moved { t.description(crate::l10n::tr("原位置已删除的文档放在了“我的文档”", "Pages whose folder is gone are in My documents")) } else { t }, cx);
            }
            Err(e) => {
                let detail = e.chain().map(|cause| crate::l10n::diagnostic(&cause.to_string())).collect::<Vec<_>>().join(": ");
                let msg = crate::localized_format!("恢复失败：{}", "Restoring the document failed: {}", detail);
                self.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
                self.status = crate::shell::SaveStatus::Failed(msg);
            }
        }
        self.entries.set(self.store.list());
        self.sort(cx);
        self.sync_sub_pages(cx);
        self.trash = self.store.list_trash();
        self.show_store_warnings(cx);
        self.remember_files(file_before, crate::l10n::tr("恢复", "Restore"));
    }

    pub(crate) fn purge_doc(&mut self, id: &str, cx: &mut Context<Self>) {
        let success = crate::l10n::text("已彻底删除");
        self.purge_trash(vec![id.to_string()], success, None, cx);
    }

    /// 清空回收站: purges every trashed page; stops at the first failure.
    pub(crate) fn empty_trash(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.trash.iter().map(|t| t.id.clone()).collect();
        let success = crate::l10n::text("已清空回收站");
        self.purge_trash(ids, success, None, cx);
    }

    /// 管理空间's 清空回收站 for one top-level folder (`key`); then 检查未使用资源 there, since the
    /// pictures only those pages used are unused now.
    pub(crate) fn empty_trash_of(&mut self, key: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.trash.iter().filter(|t| self.store.trash_top(&t.id).as_deref() == Some(key)).map(|t| t.id.clone()).collect();
        let root = self.store.top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d);
        if ids.is_empty() { if let Some(r) = root { self.check_unused(r, cx) } return }
        self.purge_trash(ids, crate::l10n::text("已清空回收站"), root, cx);
    }

    /// `then`: a top-level folder to check for unused assets once the pages are gone.
    fn purge_trash(&mut self, ids: Vec<String>, success: &'static str, then: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        if self.store.file_task_busy() || self.file_history.busy || ids.is_empty() { return; }
        let (later, after) = (ids.clone(), then.clone());
        if self.after_tree_writes(move |w, _, cx| w.purge_trash(later, success, after, cx)) { return; }
        let Some(task_guard) = self.store.begin_file_task() else { return };
        // Each top-level folder's 回收站 is its own: one writer, and one write, per top-level folder.
        let mut writers: Vec<(String, crate::store::Store, Vec<String>)> = vec![];
        for id in &ids {
            let Some(key) = self.store.trash_top(id) else { continue };
            match writers.iter_mut().find(|(k, _, _)| *k == key) {
                Some((_, _, v)) => v.push(id.clone()),
                None => if let Some(w) = self.store.top_writer(&key) { writers.push((key, w, vec![id.clone()])); },
            }
        }
        let task = cx.background_executor().spawn(async move {
            let (mut errors, mut lists, mut warnings) = (vec![], vec![], vec![]);
            for (key, mut writer, gone) in writers {
                // The 回收站's index is written once, not once a page.
                errors.extend(writer.purge_many(&gone).err().map(|e| e.to_string()));
                warnings.extend(writer.take_warnings());
                lists.push((key, writer.list_trash()));
            }
            (PurgedTrash { errors }, ListedTrash { lists, warnings })
        });
        // The rows go now; the 回收站 read back afterwards replaces this.
        let ids: std::collections::HashSet<String> = ids.into_iter().collect();
        self.trash.retain(|t| !ids.contains(&t.id));
        self.trash_page.update(cx, |p, _| p.close_menus());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _task_guard = task_guard;
            let (done, listed) = task.await;
            let _ = this.update(cx, |w, cx| {
                for (key, trash) in listed.lists { w.trash = w.store.merge_trash(&key, trash); }
                let mut errors = done.errors;
                errors.extend(listed.warnings.iter().map(|s| crate::l10n::diagnostic(s)));
                if errors.is_empty() {
                    w.show_toast(success, cx);
                    if let Some(root) = then { w.check_unused(root, cx) }
                } else {
                    let msg = errors.iter().map(|e| crate::localized_format!("删除失败：{}", "Deleting the document failed: {}", crate::l10n::diagnostic(e))).collect::<Vec<_>>().join("；");
                    w.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
                    w.status = crate::shell::SaveStatus::Failed(msg);
                }
                cx.notify();
            });
        }).detach();
    }

    /// What the unused-asset sweep (#237) reads besides the library: the
    /// sources every open editor holds — this window's and the others',
    /// quick notes included — that the disk does not (unsaved text, the
    /// snapshots Undo can still bring back), and the files opened on their own,
    /// whose pasted pictures are copied into the library's assets too.
    pub(crate) fn sweep_inputs(&self, cx: &mut Context<Self>) -> (Vec<String>, Vec<std::path::PathBuf>) {
        let mut live: Vec<String> = self.editor.as_ref().map(|e| e.read(cx).core.asset_refs()).unwrap_or_default();
        // The other windows' documents. Not through their handles: this window may be on the stack
        // (a menu's click, 设置 › 同步's ⋯ › 检查未使用资源), and reading it aborts the app.
        for ws in Self::other_workspaces(cx) {
            if let Some(e) = &ws.read(cx).editor { live.extend(e.read(cx).core.asset_refs()); }
        }
        let outside = self.entries.iter().filter_map(|e| e.meta.path.as_ref().map(std::path::PathBuf::from)).chain(self.store.copies_folders()).collect();
        (live, outside)
    }

    /// #237: the files in `root`'s asset folder no document (the Trash included) mentions; any, and
    /// a confirm offers to move them out.
    pub(crate) fn check_unused(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let (live, outside) = self.sweep_inputs(cx);
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let sweep = cx.background_executor().spawn(async move { crate::store::Store::unused_assets_at(at, live, outside) }).await;
            let _ = this.update(cx, |w, cx| match sweep {
                Ok(files) if files.is_empty() => w.show_toast_kind(ui::ToastKind::Info, crate::l10n::text("资源都在使用中"), cx),
                Ok(files) => { w.confirm = Some(crate::app::Confirm::RemoveUnused(root, files)); cx.notify(); }
                Err(e) => w.sweep_failed(&e, cx),
            });
        }).detach();
    }

    pub(crate) fn sweep_failed(&mut self, e: &anyhow::Error, cx: &mut Context<Self>) {
        log::warn!("unused assets: {e:#}");
        self.show_toast_with(crate::design::Toast::new(ToastKind::Error, crate::l10n::tr("读取文档库失败", "Reading the library failed"))
            .description(crate::localized_format!("文件都保持原样：{}", "Every file stays as it was: {}", e)), cx);
    }

    /// A folder's ⋯ › 检查未使用资源 (#237): take away the listed files that are
    /// still unused. The sweep runs again first, off the UI thread: a page
    /// restored or a picture brought back by Undo since the list was made
    /// keeps its file.
    pub(crate) fn remove_unused_assets(&mut self, root: std::path::PathBuf, names: Vec<(String, u64)>, cx: &mut Context<Self>) {
        let (live, outside) = self.sweep_inputs(cx);
        cx.spawn(async move |this, cx| {
            let gone = cx.background_executor().spawn(async move {
                let still = crate::store::Store::unused_assets_at(root.clone(), live, outside)?;
                let names: Vec<String> = names.into_iter().map(|(n, _)| n).filter(|n| still.iter().any(|(s, _)| s == n)).collect();
                anyhow::Ok(crate::store::Store::remove_unused_assets(&root, &names))
            }).await;
            let _ = this.update(cx, |w, cx| match gone {
                Ok(0) => w.show_toast_kind(ToastKind::Info, crate::l10n::text("资源都在使用中"), cx),
                Ok(n) => w.show_toast_kind(ToastKind::Success, &crate::localized_format!("已移出 {} 个未使用资源", "Moved {} unused assets out of the asset folder", n), cx),
                Err(e) => w.sweep_failed(&e, cx),
            });
        }).detach();
    }

    fn show_store_warnings(&mut self, cx: &mut Context<Self>) {
        self.show_store_warnings_from(&self.store.take_warnings(), cx);
    }

    pub(crate) fn show_store_warnings_from(&mut self, warnings: &[String], cx: &mut Context<Self>) {
        if !warnings.is_empty() {
            let msg = warnings.iter().map(|s| crate::l10n::diagnostic(s)).collect::<Vec<_>>().join(crate::l10n::tr("；", "; "));
            self.show_toast_kind(crate::ui::ToastKind::Error, &msg, cx);
            self.status = crate::shell::SaveStatus::Failed(msg);
        }
    }


    /// 回收站's page, answered here.
    pub(crate) fn trash_page(store: crate::shared_store::SharedStore, anchors: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>, window: &mut Window, cx: &mut Context<Self>) -> (Entity<TrashPage>, Subscription) {
        let ws = cx.entity().downgrade();
        let header: std::rc::Rc<dyn Fn(&'static str, &mut Window, &mut App) -> Stateful<Div>> = std::rc::Rc::new(move |title, _, cx| {
            ws.update(cx, |w, cx| crate::app::regions::page_header(w, title, 26., cx)).unwrap_or_else(|_| div().id("page-header"))
        });
        let page = cx.new(|_| TrashPage::new(store, anchors, header, window));
        let sub = cx.subscribe_in(&page, window, Self::trash_ask);
        (page, sub)
    }

    fn trash_ask(&mut self, _: &Entity<TrashPage>, ask: &TrashAsk, _: &mut Window, cx: &mut Context<Self>) {
        match ask {
            TrashAsk::Restore(id) => self.confirm = Some(Confirm::Restore(id.clone())),
            TrashAsk::Purge(id) => self.confirm = Some(Confirm::Purge(id.clone())),
            TrashAsk::Empty => self.confirm = Some(Confirm::EmptyTrash),
            TrashAsk::Relist => self.trash = self.store.list_trash(),
        }
        cx.notify();
    }

    /// The page, with the 回收站 as listed now.
    pub(crate) fn render_trash(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.trash.iter().map(|t| (t.clone(), self.trash_location(t))).collect();
        self.trash_page.update(cx, |p, _| p.rows = rows);
        self.trash_page.clone().into_any_element()
    }

    /// Where a trashed page goes back to: its parent if that page is live, else the top-level
    /// folder whose 回收站 holds it (its row's name, as the sidebar shows it).
    fn trash_location(&self, t: &TrashEntry) -> String {
        if let Some(e) = t.parent.as_ref().and_then(|p| self.entries.iter().find(|e| &e.id == p)) { return display_title(&e.title) }
        let Some(key) = self.store.trash_top(&t.id) else { return crate::l10n::label("我的文档") };
        let row = crate::shared_store::top_row(&key);
        self.entries.iter().find(|e| e.id == row).map(|e| display_title(&e.title))
            .or_else(|| self.store.top_path(&key).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())))
            .unwrap_or_else(|| crate::l10n::label("我的文档"))
    }
}

//! The window's confirmation dialog: what a feature asks first (删除, 恢复, 彻底删除, 清空回收站,
//! 关闭历史版本, 打开文件…), drawn as a `Dialog` (an action sheet on a phone), answered here.
use crate::app::{Confirm, Workspace}; use crate::shell::{ConfirmCancel, ConfirmOk};
use crate::l10n::display_title;
use crate::design::{Button, Checkbox, Dialog};
use crate::design::Pointer;
use crate::ui::ui_text;
use crate::theme;
use gpui::{prelude::FluentBuilder, *};

impl Workspace {
    pub(crate) fn confirm_ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.confirm.take() else { return };
        match c {
            Confirm::Delete { ids, batch } => {
                if batch {
                    self.batch.update(cx, |b, _| b.ids = None);
                }
                self.delete_docs(&ids, window, cx);
            }
            Confirm::Restore(id) => self.restore_doc(&id, cx),
            Confirm::Purge(id) => self.purge_doc(&id, cx),
            Confirm::EmptyTrash => self.empty_trash(cx),
            Confirm::EmptyTrashOf(key, _, _) => self.empty_trash_of(&key, cx),
            Confirm::Space(a) => a.run(cx),
            Confirm::HistoryOff => self.set_keeps_history(false, window, cx),
            Confirm::RunFile(path) => self.run_file(&path, cx),
            Confirm::ChooseLink { .. } => {}
            Confirm::OpenApp { url, scheme, always } => self.allow_app_link(&url, &scheme, always, cx),
            Confirm::ClearHistory(..) => self.clear_history(cx),
            Confirm::Rollback(v) => crate::update::rollback(v, cx),
            #[cfg(not(target_family = "wasm"))]
            Confirm::RestoreFolder => self.restore_folder(window, cx),
            #[cfg(target_family = "wasm")]
            Confirm::RestoreFolder => {}
            Confirm::RemoveUnused(root, files) => self.remove_unused_assets(root, files, cx),
            Confirm::Refs { show, no_ask } => {
                if no_ask {
                    let mut s = self.store.settings();
                    s.refs_hide_no_ask = true;
                    let _ = self.store.save_settings(&s);
                }
                self.set_refs_hidden(!show, cx);
            }
            Confirm::SaveFailed => self.resolve_save_failed(true, window, cx),
            Confirm::Migrate(_) => self.migrate_library(window, cx),
            Confirm::RemoveFolder(key, _) => self.remove_folder(&key, window, cx),
            Confirm::RemoveFromCloud(key, _) => self.remove_from_cloud(&key, cx),
            Confirm::ClearBrowser(_) => crate::cloud::Cloud::sign_in(cx),
            Confirm::DeleteAccount(_) => crate::cloud::Cloud::delete_account(cx),
            Confirm::RotateKey => crate::cloud::Cloud::rotate_key(cx),
            Confirm::Import { what, target } => self.import_dropped(what, target, window, cx),
            Confirm::Convert { id, markdown, .. } => self.convert_doc(&id, markdown, window, cx),
            Confirm::AddFolder(ask) => self.add_asked_folder(ask, window, cx),
            Confirm::NewFolder(f) => { let name = f.read(cx).text.clone(); self.make_top_folder(&name) }
            Confirm::LibraryFailed { .. } => self.pick_library(window, cx),
        }
        cx.notify();
    }

    /// 取消 and Esc: close the dialog, and drop what was waiting on a save.
    pub(crate) fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.after_save = None;
        cx.notify();
    }

    /// A dialog takes focus as it opens, so ↩ can't reach the document
    /// beneath, and gives it back where it was once it closes (unless what
    /// the dialog did moved it on).
    pub(crate) fn sync_confirm_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match (self.confirm.is_some(), self.confirm_return.is_some()) {
            (true, false) => {
                self.confirm_return = Some(window.focused(cx).map(|f| f.downgrade()));
                // 新建文件夹's name is typed right away (its ↩ makes the folder)
                if let Some(Confirm::NewFolder(f)) = &self.confirm { let f = f.focus_handle(cx); window.focus(&f, cx); return }
                window.focus(&self.confirm_focus, cx);
                // then the button ↩ answers (`autofocus`: 取消 on a delete, else the action)
                crate::design::focus::enter_later(&self.confirm_focus, window);
            }
            (false, true) => {
                let back = self.confirm_return.take().flatten().and_then(|f| f.upgrade());
                if !self.confirm_focus.contains_focused(window, cx) { return }
                match back.or_else(|| self.editor.as_ref().map(|e| e.read(cx).focus.clone())) {
                    Some(f) => window.focus(&f, cx),
                    None => window.focus(&self.focus, cx),
                }
            }
            _ => {}
        }
    }

    /// The confirmation dialog: a `Dialog` with its title, one line of body,
    /// 取消 and the action button on the right.
    /// A phone's confirmation of a destructive step (HIG action sheet): the
    /// question small and centred over the red action, 取消 apart below it,
    /// both clear of the home indicator; the scrim cancels.
    fn action_sheet(&self, title: String, body: String, action: &str, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let bottom = f32::from(window.insets().safe_area.bottom).max(8.);
        let card = || div().w_full().flex().flex_col().rounded(px(crate::design::R + 2.)).bg(crate::design::color::popover()).overflow_hidden();
        let row = |id: &'static str| div().id(id).h(px(56.)).w_full().flex().items_center().justify_center().text_size(px(19.)).cursor_pointer();
        let sheet = div().absolute().left(px(8.)).right(px(8.)).bottom(px(bottom)).flex().flex_col().gap(px(8.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(card()
                .child(div().px(px(16.)).py(px(14.)).flex().flex_col().items_center().gap(px(4.)).text_center()
                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::muted_foreground()).child(ui_text(title)))
                    .child(div().text_size(px(13.)).line_height(px(18.)).text_color(crate::design::color::muted_foreground()).child(ui_text(body))))
                .child(div().h(px(0.5)).bg(crate::design::color::border()))
                .child(row("confirm-ok").text_color(crate::design::color::destructive()).child(ui_text(action.to_string()))
                    .on_click(cx.listener(|w, _, window, cx| w.confirm_ok(window, cx)))))
            .child(card().child(row("confirm-cancel").font_weight(FontWeight::SEMIBOLD).text_color(crate::design::color::foreground()).child(crate::l10n::text("取消"))
                .on_click(cx.listener(|w, _, _, cx| w.dismiss_confirm(cx)))));
        deferred(
            crate::design::scrim().id("confirm-mask")
                .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.dismiss_confirm(cx); }))
                .child(sheet),
        ).with_priority(crate::design::layer::DIALOG).into_any_element()
    }

    pub(crate) fn render_confirm(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let title_of = |id: &str| {
            self.entries
                .iter()
                .find(|e| e.id == id)
                .map(|e| display_title(&e.title))
                .or_else(|| self.trash.iter().find(|t| t.id == id).map(|t| display_title(&t.title)))
                .unwrap_or_default()
        };
        let (title, body, action, danger) = match c {
            Confirm::Delete { ids, batch } => (
                if *batch || ids.len() > 1 { crate::localized_count!(ids.len(), "是否删除所选的 {} 项？", "Delete the {} selected item?", "Delete the {} selected items?", ids.len()) } else { crate::localized_format!("是否删除：{}？", "Delete {}?", title_of(&ids[0])) },
                {
                    // A folder goes with what is in it: say how much (备忘录's 「其中的 N 条笔记也会删除」).
                    let m = crate::tree::Tree::new(&self.entries).docs_inside(ids);
                    let body = if m > 0 { crate::localized_count!(m, "包括其中的 {} 篇文档。删除的内容将进入回收站，30 天后自动彻底删除", "This includes the {} document inside. Deleted items will be moved to Trash and permanently deleted after 30 days.", "This includes the {} documents inside. Deleted items will be moved to Trash and permanently deleted after 30 days.", m) }
                    else { crate::l10n::text("删除的内容将进入回收站，30 天后自动彻底删除").to_string() };
                    // A folder that is (or holds) a top-level folder of its own (workspaces.md 2.6): it leaves the sidebar too.
                    let dirs: Vec<std::path::PathBuf> = ids.iter().filter(|id| self.entries.iter().any(|e| e.id == **id && e.meta.folder.is_some())).filter_map(|id| self.store.folder_dir(Some(id))).collect();
                    match self.store.tops_within(&dirs).as_slice() {
                        [] => body,
                        [(_, name)] => format!("{} {}", crate::localized_format!("「{}」也是侧栏里的一个顶层文件夹，会一起从侧栏移除。", "“{}” is also a top-level folder in the sidebar and leaves it too.", name), body),
                        more => format!("{} {}", crate::localized_count!(more.len(), "其中有 {} 个也是侧栏里的顶层文件夹，会一起从侧栏移除。", "{} of them is also a top-level folder in the sidebar and leaves it too.", "{} of them are also top-level folders in the sidebar and leave it too.", more.len()), body),
                    }
                },
                crate::l10n::text("删除"),
                true,
            ),
            Confirm::Restore(_) => (crate::l10n::text("确认恢复？").to_string(), crate::l10n::text("确认后将恢复至原位置").to_string(), crate::l10n::text("恢复"), false),
            Confirm::EmptyTrash => (
                crate::l10n::text("确认清空回收站？").to_string(),
                crate::localized_count!(self.trash.len(), "回收站中的 {} 项将被彻底删除，无法恢复", "The {} item in the Trash will be deleted permanently. This cannot be undone.", "The {} items in the Trash will be deleted permanently. This cannot be undone.", self.trash.len()),
                crate::l10n::text("清空"),
                true,
            ),
            Confirm::EmptyTrashOf(_, name, n) => (
                crate::localized_format!("清空「{}」的回收站？", "Empty the Trash of “{}”?", name),
                format!("{} {}", crate::localized_count!(*n, "回收站中的 {} 项将被彻底删除，无法恢复。", "The {} item in its Trash will be deleted permanently. This cannot be undone.", "The {} items in its Trash will be deleted permanently. This cannot be undone.", *n),
                    crate::l10n::tr("之后会检查哪些图片和附件不再被使用，由你决定是否移除。", "Afterwards, the pictures and attachments nothing uses any more are listed for you to remove.")),
                crate::l10n::tr("清空", "Empty"),
                true,
            ),
            Confirm::Space(a) => { let (t, b, ok, danger) = a.text(); (t, b, ok, danger) }
            Confirm::HistoryOff => (
                // a phone is no computer
                if cfg!(mobile) { crate::l10n::tr("不再在这台设备上保存历史版本？", "Stop keeping versions on this device?") } else { crate::l10n::tr("不再保存本机历史版本？", "Stop keeping versions on this computer?") }.to_string(),
                if cfg!(mobile) { crate::l10n::tr("以后改文档时，这台设备不再记录旧版本。已经保存的版本会留着，可以在这里手动清除。云同步的历史版本照常保存，不受影响。",
                    "From now on, this device won't keep earlier versions of your documents. The versions already kept stay, and you can clear them here. Cloud sync keeps its own history as before.") }
                else { crate::l10n::tr("以后改文档时，这台电脑不再记录旧版本。已经保存的版本会留着，可以在这里手动清除。云同步的历史版本照常保存，不受影响。",
                    "From now on, this computer won't keep earlier versions of your documents. The versions already kept stay, and you can clear them here. Cloud sync keeps its own history as before.") }.to_string(),
                crate::l10n::tr("不再保存", "Stop keeping"),
                false,
            ),
            Confirm::ClearHistory(n, bytes) => (
                if cfg!(mobile) { crate::l10n::tr("清除这台设备上的历史版本？", "Clear the versions on this device?") } else { crate::l10n::tr("清除本机历史版本？", "Clear the versions on this computer?") }.to_string(),
                format!("{} {}", crate::localized_count!(*n, "{} 个版本（{}）将被删除，无法恢复。", "The {} version ({}) will be deleted. This cannot be undone.", "The {} versions ({}) will be deleted. This cannot be undone.", *n, crate::docinfo::format_size(*bytes)),
                    crate::l10n::tr("文档本身和云同步的历史版本不变。", "Your documents and the cloud's history stay.")),
                crate::l10n::tr("清除", "Clear"),
                true,
            ),
            Confirm::Rollback(v) => (
                crate::localized_format!("回滚到 Quiet {}？", "Roll back to Quiet {}?", v),
                format!("{} {} {}",
                    crate::localized_format!("Quiet 会下载 {} 并重启进入这个版本，打开的文档会先保存。", "Quiet downloads {}, saves your open documents and restarts into it.", v),
                    crate::l10n::tr("文档、文件夹和设置都不会丢；这个版本之后才有的功能用不了，用它们记下的内容会留着。", "Your documents, folders and settings stay. Features added after it won't be there, but what you made with them stays."),
                    crate::l10n::tr("自动检查更新会关闭，免得马上又升回来；想再更新时，到「设置 › 关于」打开它。", "Automatic updates are turned off so it doesn't update straight back. To update again, turn them on in Settings › About.")),
                crate::l10n::tr("回滚并重启", "Roll back and restart"),
                false,
            ),
            Confirm::RestoreFolder => (
                crate::l10n::tr("恢复到此版本？", "Restore this version?").to_string(),
                crate::l10n::tr("改过的文件会回到那时的样子，之后新建的文件会留着。这次恢复会记成一次新的改动，可以撤回。", "Changed files go back to how they were. Files made since stay. The restore is kept as a new change you can undo.").to_string(),
                crate::l10n::tr("恢复到此版本", "Restore this version"),
                false,
            ),
            Confirm::Purge(_) => (crate::l10n::text("确认彻底删除？").to_string(), crate::l10n::text("彻底删除后，该页面及其子页面将无法恢复").to_string(), crate::l10n::text("删除"), true),
            Confirm::RemoveUnused(_, files) => (
                crate::l10n::text("清理未使用资源").to_string(),
                crate::localized_format!("{} 个文件（{}）将移到文档库的 .quiet/removed-assets 文件夹，{} 天后自动删除；在此之前可以从那里拖回 .assets。", "{} files ({}) will be moved to .quiet/removed-assets in the library and deleted after {} days; until then they can be dragged back to .assets.",
                    files.len(), crate::docinfo::format_size(files.iter().map(|(_, n)| n).sum()), crate::store::TRASH_DAYS),
                crate::l10n::text("移出"),
                true,
            ),
            Confirm::Refs { show: false, .. } => (
                crate::l10n::text("是否隐藏引用列表？").to_string(),
                crate::l10n::text("选择隐藏后，协作者将无法查看本文的引用列表。如需重新显示，可点击文档右上角的更多按钮“...”，打开“显示引用列表”开关。").to_string(),
                crate::l10n::text("隐藏"),
                false,
            ),
            Confirm::Refs { show: true, .. } => (crate::l10n::text("是否显示引用列表？").to_string(), crate::l10n::text("选择显示后，协作者可再次查看本文的引用列表。").to_string(), crate::l10n::text("显示"), false),
            Confirm::Migrate(reason) => {
                use crate::store::{ConsentReason, DeviceHint, SyncService};
                let why = match reason {
                    ConsentReason::Synced(SyncService::Provider(p)) => crate::localized_format!("文档库在 {p} 同步的文件夹里。", "The library is in a folder synced by {p}. "),
                    ConsentReason::Synced(_) => crate::l10n::tr("文档库在 iCloud 云盘里。", "The library is in iCloud Drive. ").to_string(),
                    ConsentReason::OtherDevice(DeviceHint::MissingFile(p)) => crate::localized_format!("这个文档库可能也在别的电脑上使用（单独打开过的文件 {p} 不在这台电脑上）。", "This library may also be used on another computer (a file opened on its own, {p}, isn't on this one). "),
                    ConsentReason::OtherDevice(DeviceHint::SyncCopy(n)) => crate::localized_format!("这个文档库可能也在别的电脑上使用（同步留下了 {n}）。", "This library may also be used on another computer (sync left {n} behind). "),
                    ConsentReason::Restored => crate::l10n::tr("你之前把文档库恢复成了原来的存放方式。", "You went back to the old layout before. ").to_string(),
                };
                (
                    crate::l10n::tr("把文档库改为真实文件夹？", "Move the library to real folders?").to_string(),
                    why + if cfg!(target_os = "macos") { crate::l10n::tr(
                        "改完后，在访达里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版 Quiet 打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, Finder shows the same folders and files as the sidebar, each file named by its title. Older versions of Quiet on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") }
                    else if cfg!(target_os = "windows") { crate::l10n::tr(
                        "改完后，在文件资源管理器里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版 Quiet 打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, File Explorer shows the same folders and files as the sidebar, each file named by its title. Older versions of Quiet on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") }
                    else { crate::l10n::tr(
                        "改完后，在文件管理器里看到的文件夹和文件就是侧栏里的样子，文件以标题命名。别的电脑上的旧版 Quiet 打不开改过的文档库，请先把它们更新到最新版本。原来的文件会在文档库的 .quiet 文件夹里保留 30 天。",
                        "Afterwards, your file manager shows the same folders and files as the sidebar, each file named by its title. Older versions of Quiet on other computers can't open the moved library, so update them first. The old files are kept in the library's .quiet folder for 30 days.") },
                    crate::l10n::tr("改用文件夹", "Move"),
                    false,
                )
            }
            Confirm::RemoveFolder(_, name) if crate::cloud::sync_first() => (
                crate::localized_format!("移除「{}」？", "Remove “{}”?", name),
                crate::l10n::tr("它会从列表里去掉，文件不会删除，仍可以在「文件」App 的「我的 iPhone › Quiet」里找到。", "It leaves the list; nothing is deleted, and its files stay in the Files app under On My iPhone › Quiet.").to_string(),
                crate::l10n::tr("移除", "Remove"),
                false,
            ),
            Confirm::RemoveFolder(_, name) => (
                crate::localized_format!("从侧栏移除「{}」？", "Remove “{}” from the sidebar?", name),
                crate::l10n::tr("只是从侧栏去掉，文件夹里的文件不会删除。以后重新打开这个文件夹，置顶、历史版本和回收站都还在。", "It only leaves the sidebar; nothing in the folder is deleted. Open the folder again later and its pins, history and Trash are still there.").to_string(),
                crate::l10n::tr("移除", "Remove"),
                false,
            ),
            Confirm::RemoveFromCloud(_, name) if crate::platform::web_client() => (
                crate::localized_format!("从云端删除「{}」？", "Remove “{}” from the cloud?", name),
                crate::l10n::tr("云端的这个文件夹会删除，所有设备都不再同步它，这个浏览器里的副本也会移除；其他设备上已有的文件会保留。30 天内可以在 设置 › 同步 里找回。", "The folder is removed from the cloud and stops syncing on all your devices; the copy in this browser goes too, and files already on your other devices stay. You can restore it in Settings › Sync for 30 days.").to_string(),
                crate::l10n::tr("从云端删除", "Remove from Cloud"),
                true,
            ),
            Confirm::RemoveFromCloud(_, name) if crate::cloud::sync_first() => (
                crate::localized_format!("从云端删除「{}」？", "Remove “{}” from the cloud?", name),
                crate::l10n::tr("云端的这个文件夹会删除，所有设备都不再同步它，这台设备上的副本也会移除；其他设备上已有的文件会保留。30 天内可以在 设置 › 同步 里找回。", "The folder is removed from the cloud and stops syncing on all your devices; the copy on this device goes too, and files already on your other devices stay. You can restore it in Settings › Sync for 30 days.").to_string(),
                crate::l10n::tr("从云端删除", "Remove from Cloud"),
                true,
            ),
            Confirm::RemoveFromCloud(_, name) => (
                crate::localized_format!("从云端删除「{}」？", "Remove “{}” from the cloud?", name),
                crate::l10n::tr("云端的这个文件夹会删除，别的电脑不再收到它的改动；这台电脑上的文件都会保留。30 天内可以在 设置 › 同步 里找回。", "The folder is removed from the cloud and your other computers stop getting its changes; the files on this computer stay. You can restore it in Settings › Sync for 30 days.").to_string(),
                crate::l10n::tr("从云端删除", "Remove from Cloud"),
                true,
            ),
            Confirm::ClearBrowser(files) => {
                let names = files.iter().take(3).cloned().collect::<Vec<_>>().join(crate::l10n::tr("、", ", "));
                let which = if files.len() > 3 { crate::localized_format!("{} 等 {} 个文件", "{} and others, {} files in all", names, files.len()) } else { names };
                (
                    crate::l10n::tr("登录已失效", "You’ve been signed out").to_string(),
                    crate::localized_format!("这个浏览器里有改动还没上传到云端：{}。重新登录会接着上传；也可以先下载这些文件，再清除这个浏览器里的副本。", "Some changes in this browser haven’t reached the cloud: {}. Sign in again to upload them, or download these files and then clear this browser’s copies.", which),
                    crate::l10n::tr("重新登录", "Sign in again"),
                    false,
                )
            }
            Confirm::DeleteAccount(email) if crate::cloud::sync_first() => (
                crate::l10n::tr("注销账号？", "Delete your account?").to_string(),
                crate::localized_format!("{} 的账号和云端的所有文件夹、历史版本会立即删除，无法找回；用 Apple 登录的，也会解除对 Quiet 的授权。这台设备上的文件仍在「文件」App 里。", "The account {} and every folder and version in the cloud are deleted right away and can’t be restored; if you signed in with Apple, Quiet’s access is revoked too. Files on this device stay in the Files app.", email),
                crate::l10n::tr("注销账号", "Delete Account"),
                true,
            ),
            Confirm::DeleteAccount(email) => (
                crate::l10n::tr("注销账号？", "Delete your account?").to_string(),
                crate::localized_format!("{} 的账号和云端的所有文件夹、历史版本会立即删除，无法找回。这台电脑上的文件夹和文件都会保留。", "The account {} and every folder and version in the cloud are deleted right away and can’t be restored. Folders and files on this computer stay.", email),
                crate::l10n::tr("注销账号", "Delete Account"),
                true,
            ),
            Confirm::RotateKey => (
                crate::l10n::tr("更换服务器密钥？", "Change the server key?").to_string(),
                crate::l10n::tr("旧的连接链接会立即失效，已经连接的设备不受影响。新的链接只显示一次。", "The old connection link stops working at once; devices already connected stay connected. The new link is shown only once.").to_string(),
                crate::l10n::tr("更换密钥", "Change Key"),
                false,
            ),
            Confirm::Convert { markdown, losses, .. } => (
                if *markdown { crate::l10n::tr("转换为 Markdown？", "Convert to Markdown?") } else { crate::l10n::tr("转换为 Quiet 文档？", "Convert to a Quiet document?") }.to_string(),
                crate::localized_format!("转换后会丢失：{}。原文件会移到回收站，可以从那里恢复。", "Converting drops {}. The original file goes to the Trash, where you can restore it.",
                    losses.iter().map(|l| crate::docmenu::loss_label(*l)).collect::<Vec<_>>().join(crate::l10n::tr("、", ", "))),
                crate::l10n::tr("转换", "Convert"),
                false,
            ),
            Confirm::Import { what, target } => {
                let place = self.drop_place(target);
                let what_s = match what {
                    crate::shell::DropImport::Files(p) if p.len() == 1 => crate::localized_format!("「{}」", "“{}”", p[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                    crate::shell::DropImport::Files(p) => crate::localized_format!("这 {} 项", "these {} items", p.len()),
                };
                (
                    crate::localized_format!("是否将{}导入到「{}」？", "Import {} into “{}”?", what_s, place),
                    crate::l10n::tr("会复制一份到文档库里，原文件不会改动。", "A copy goes into the library; the original file is left as it is.").to_string(),
                    crate::l10n::tr("导入", "Import"),
                    false,
                )
            }
            Confirm::AddFolder(ask) => {
                let name = ask[0].0.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let why = crate::localized_format!("这个文件夹里有 {} 多个文件。", "This folder holds more than {} files. ", crate::loading::grouped(fdl_core::shown::SURVEY_LIMIT));
                (
                    crate::localized_format!("添加「{}」？", "Add “{}”?", name),
                    // (a vault gets nothing put in it: `library_paths::quiet_dir`)
                    why + if fdl_core::library_paths::apart(&ask[0].0).is_some() { crate::l10n::tr("Quiet 只显示其中的 Markdown 文件和 Quiet 文档，不进入依赖、构建产物和 .gitignore 忽略的文件夹；这是 Obsidian 仓库，添加不会在里面放任何文件。",
                        "Quiet shows only its Markdown files and Quiet documents, and skips dependencies, build output and what .gitignore leaves out. This is an Obsidian vault: adding it puts no files inside.") } else { crate::l10n::tr("Quiet 只显示其中的 Markdown 文件和 Quiet 文档，不进入依赖、构建产物和 .gitignore 忽略的文件夹；添加后，文件夹里会多一个隐藏的 .quiet 文件夹。",
                        "Quiet shows only its Markdown files and Quiet documents, and skips dependencies, build output and what .gitignore leaves out. Adding it puts a hidden .quiet folder inside.") },
                    crate::l10n::tr("添加", "Add"),
                    false,
                )
            }
            Confirm::NewFolder(_) => (
                crate::l10n::tr("新建文件夹", "New Folder").to_string(),
                if matches!(crate::cloud::Cloud::status(cx).account, fdl_core::remote::cloud::status::AccountState::SignedIn { .. }) { crate::l10n::tr("文件夹在云端，登录这个账号的设备都会同步它。", "The folder is in the cloud; every device signed in to this account syncs it.") }
                else { crate::l10n::tr("文件夹只保存在这个浏览器里。", "The folder is kept in this browser only.") }.to_string(),
                crate::l10n::text("新建"),
                false,
            ),
            Confirm::LibraryFailed { at, why, denied } => (
                crate::l10n::tr("无法创建文档库", "Couldn't create your library").to_string(),
                crate::localized_format!("Quiet 无法在 {} 创建文件夹（{}）。", "Quiet couldn't create a folder at {} ({}). ", at.display(), why)
                    + if *denied && cfg!(target_os = "windows") { crate::l10n::tr(
                        "Windows 拒绝了写入，常见原因是 Windows 安全中心的「受控文件夹访问」（病毒和威胁防护 › 勒索软件防护）或杀毒软件。可以在那里允许 Quiet 后重新打开它，或者把文档库放到别的位置。",
                        "Windows refused the write. This is usually Controlled folder access (Windows Security › Virus & threat protection › Ransomware protection) or an antivirus. Allow Quiet there and open it again, or keep your library somewhere else.") }
                    else if *denied { crate::l10n::tr("没有写入权限。可以把文档库放到别的位置。", "There's no permission to write there. You can keep your library somewhere else.") }
                    else { crate::l10n::tr("可以把文档库放到别的位置。", "You can keep your library somewhere else.") },
                crate::l10n::tr("选择其他位置…", "Choose Another Location…"),
                false,
            ),
            Confirm::ChooseLink { vault, paths, .. } => {
                let rows = paths.iter().enumerate().map(|(i, path)| {
                    let label = path.strip_prefix(vault).unwrap_or(path).to_string_lossy().into_owned();
                    crate::design::focus::focusable(div().id(("link-file", i)).w_full().px(px(10.)).py(px(8.)).rounded(px(6.)).cursor_control()
                        .hover(|s| s.bg(crate::design::color::muted())).child(crate::design::ui_text::ui_para(label)), 6.)
                        .on_click(cx.listener(move |w, _, window, cx| {
                            if let Some(Confirm::ChooseLink { paths, anchor, how, .. }) = w.confirm.take() {
                                if let Some(path) = paths.get(i) { w.open_local_path(path, &anchor, how, window, cx); }
                                cx.notify();
                            }
                        }))
                });
                let dialog = Dialog::alert("choose-link")
                    .key_context("Confirm")
                    .map(|d| crate::design::focus::trap(d, &self.confirm_focus))
                    .on_action(cx.listener(|w, _: &ConfirmCancel, _, cx| w.dismiss_confirm(cx)))
                    .on_action(cx.listener(|_, _: &ConfirmOk, window, cx| if crate::design::focus::on_button(window) { cx.propagate() }))
                    .title(crate::l10n::tr("选择要打开的文件", "Choose a file to open"))
                    .child(div().id("link-files").max_h(px((f32::from(window.viewport_size().height) * 0.5).min(360.))).overflow_y_scroll().children(rows))
                    .footer(div().flex().justify_end().child(Button::outline("confirm-cancel").autofocus().label(crate::l10n::text("取消"))
                        .on_click(cx.listener(|w, _, _, cx| w.dismiss_confirm(cx)))));
                return Some(deferred(crate::design::scrim().id("confirm-mask").on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(dialog)).with_priority(crate::design::layer::DIALOG).into_any_element())
            }
            Confirm::RunFile(path) => (
                crate::localized_format!("运行「{}」？", "Run “{}”?", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                format!("{}\n{}", crate::l10n::tr("这是一个程序、脚本或安装包，打开它会在这台电脑上运行。只打开来源可信的文件。",
                    "This is a program, script or installer: opening it runs it on this computer. Only open files from a source you trust."), crate::external_link::shown(&path.to_string_lossy())),
                crate::l10n::tr("运行", "Run"),
                true,
            ),
            Confirm::OpenApp { url, scheme, .. } => (
                crate::l10n::tr("用其他应用打开链接？", "Open the link in another app?").to_string(),
                crate::localized_format!("这个链接会交给这台电脑上处理 {}: 链接的应用：{}", "The link goes to the app on this computer that handles {}: links: {}", scheme, url),
                crate::l10n::tr("打开", "Open"),
                false,
            ),
            Confirm::SaveFailed => (
                crate::l10n::text("文档保存失败").to_string(),
                crate::localized_format!("{}。可以重试或另存副本；重新载入将放弃未保存的修改并载入磁盘内容。", "{}. Retry or save a copy. Reload discards unsaved changes and loads the document from disk.", self.save_error()),
                crate::l10n::text("重试"),
                false,
            ),
        };
        let no_ask = match c {
            Confirm::Refs { show: false, no_ask } => Some(*no_ask),
            Confirm::OpenApp { always, .. } => Some(*always),
            _ => None,
        };
        // A phone confirms a destructive step it started as iOS does: an action sheet up from the bottom.
        if danger && no_ask.is_none() && theme::compact(f32::from(window.viewport_size().width)) {
            return Some(self.action_sheet(title, body, action, window, cx));
        }
        // The focus goes to the button ↩ answers (`autofocus`): 取消 on one that deletes or empties (Radix's
        // AlertDialog focuses Cancel), so a stray ↩ never throws anything away; the action on the others.
        let ok = if danger { Button::destructive("confirm-ok") } else { Button::primary("confirm-ok") }.label(action).relative().children(crate::devtools::anchor_probe("confirm-ok"))
            .when(!danger, |b| b.autofocus());
        // The dialog holds focus while it is up (`sync_confirm_focus`): ↩ and Esc are its own keys, Tab stays inside;
        // ↩ on a button Tab moved to clicks that one.

        let dialog = Dialog::alert("confirm-dialog")
            .key_context("Confirm")
            .map(|d| crate::design::focus::trap(d, &self.confirm_focus))
            .on_action(cx.listener(move |w, _: &ConfirmOk, window, cx| if crate::design::focus::on_button(window) { cx.propagate() } else if danger { w.dismiss_confirm(cx) } else { w.confirm_ok(window, cx) }))
            .on_action(cx.listener(|w, _: &ConfirmCancel, _, cx| w.dismiss_confirm(cx)))
            .w(px({
                let w: f32 = if matches!(c, Confirm::SaveFailed | Confirm::Migrate(_) | Confirm::ClearBrowser(_) | Confirm::LibraryFailed { .. }) { 520. } else { 400. };
                // A phone keeps 16pt clear on each side.
                let vw = f32::from(window.viewport_size().width);
                if theme::compact(vw) { w.min(vw - 32.) } else { w }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .title(title)
            .description(body)
            .when_some(match c { Confirm::NewFolder(f) => Some(f.clone()), _ => None }, |d, f| d.child(crate::design::Field::new("new-folder-name").child(div().flex_1().min_w_0().child(f))))
            .footer(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().children(no_ask.map(|on| {
                        crate::design::focus::focusable(div()
                            .id("confirm-no-ask")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_control()
                            .child(Checkbox::new(on))
                            .child(ui_text(match c { Confirm::OpenApp { scheme, .. } => crate::localized_format!("始终允许 {}: 链接", "Always allow {}: links", scheme).into(), _ => SharedString::from(crate::l10n::text("不再提示")) })), 6.)
                            // a checkbox: space ticks it, ↩ answers the dialog
                            .space_only().kind(crate::design::focus::Kind::Check { on, partial: false }).on_click(cx.listener(|w, _, _, cx| {
                                match &mut w.confirm {
                                    Some(Confirm::Refs { no_ask, .. }) => *no_ask = !*no_ask,
                                    Some(Confirm::OpenApp { always, .. }) => *always = !*always,
                                    _ => {}
                                }
                                cx.notify();
                            }))
                    })))
                    .child(Button::outline("confirm-cancel").label(if matches!(c, Confirm::Migrate(_) | Confirm::LibraryFailed { .. }) { crate::l10n::tr("稍后", "Later") } else { crate::l10n::text("取消") }).when(danger, |b| b.autofocus()).on_click(cx.listener(|w, _, _, cx| {
                        // 稍后 asks again in a week, not at every launch.
                        if matches!(w.confirm, Some(Confirm::Migrate(_))) { crate::prefs::migrate_later(); }
                        w.dismiss_confirm(cx);
                    })))
                    .when(matches!(c, Confirm::ClearBrowser(_)), |d| {
                        d.child(Button::outline("confirm-download").label(crate::l10n::tr("下载这些文件", "Download these files")).on_click(cx.listener(|_, _, _, cx| crate::cloud::Cloud::export_unsynced(cx))))
                        .child(Button::destructive("confirm-clear").label(crate::l10n::tr("清除", "Clear")).on_click(cx.listener(|w, _, _, cx| {
                            w.confirm = None;
                            crate::cloud::Cloud::forget_browser(cx);
                            cx.notify();
                        })))
                    })
                    .when_some(match c { Confirm::RunFile(p) if crate::local_files::can_reveal() => Some(p.clone()), _ => None }, |d, p| {
                        d.child(Button::outline("confirm-reveal").label(crate::local_files::show_in_files()).on_click(cx.listener(move |w, _, _, cx| {
                            w.confirm = None;
                            if crate::devtools::scripted() { eprintln!("devtools: reveal {}", p.display()) } else { cx.reveal_path(&p) }
                            cx.notify();
                        })))
                    })
                    .when(matches!(c, Confirm::SaveFailed), |d| {
                        d.child(Button::outline("confirm-save-copy").label(crate::l10n::tr("另存副本", "Save a copy")).on_click(cx.listener(|w, _, window, cx| {
                            w.save_failed_copy(window, cx);
                        })))
                        .child(Button::destructive("confirm-discard").label(crate::l10n::tr("重新载入", "Reload")).on_click(cx.listener(|w, _, window, cx| {
                            w.confirm = None;
                            w.resolve_save_failed(false, window, cx);
                        })))
                    })
                    .child(ok.on_click(cx.listener(|w, _, window, cx| w.confirm_ok(window, cx)))),
            );
        Some(
            deferred(
                crate::design::scrim()
                    .id("confirm-mask")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(dialog),
            )
            .with_priority(crate::design::layer::DIALOG)
            .into_any_element(),
        )
    }
}

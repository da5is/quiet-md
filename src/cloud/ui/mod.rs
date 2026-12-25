//! Cloud sync's interface (docs/design/cloud-sync.md §0.1, §7): Settings › Sync ([`page`]), the
//! sidebar's status icons and their explanations ([`sidebar`]), a top-level folder's three menu
//! entries, the conflict bar over a document's blocks ([`conflict`]) and cloud versions in the
//! version drawer (`history.rs`).
//!
//! The pieces are built from plain data ([`CloudStatus`] and friends) and report what the person
//! asked for as an [`Act`] through a handler, so the 组件库 panel draws every state from made-up
//! data and [`act`] does what they ask: sync's own work, and what the window does asked of it ([`super::Ask`]).
//! Words follow §0.3: nothing about commits, pushes, branches or device ids — folders, this
//! computer, the cloud.

pub mod act;
pub mod conflicts;
pub mod e2ee;
pub mod email;
pub mod mobile;
pub mod own;
pub mod page;
pub mod sidebar;
pub mod space;

use super::Cloud;
use crate::l10n::tr;
use fdl_core::remote::cloud::status::*;
use gpui::*;
use std::path::PathBuf;
use std::rc::Rc;

/// A pick on a conflict that couldn't be written (`conflict::settle`): nothing changed, and why.
pub fn not_settled(e: &anyhow::Error) -> crate::design::Toast {
    let why = e.to_string();
    crate::design::Toast::new(crate::design::toast::ToastTone::Error, tr("没有处理，文件保持原样", "Not settled; the file is as it was")).description(crate::l10n::diagnostic(why.strip_prefix("this device: ").unwrap_or(&why)))
}

/// What the person asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    SignIn,
    SignInApple,
    /// A code sent to the email (the app's dialog; app.quiet.md's page on the web).
    SignInEmail,
    /// Sign in again after the session ran out, the way the account signed in (Google when unknown).
    SignInAgain,
    /// Add a way to sign in to the account (`google`, `apple`, `email`): its page, sheet or dialog, then the service.
    AddSignIn(String),
    /// Stop waiting for the one being added.
    CancelAdd,
    /// Take a way to sign in away (never the last).
    RemoveSignIn(String),
    CancelSignIn,
    SignOut,
    /// Every device of the account, this one too.
    SignOutEverywhere,
    /// Another device (its session id).
    SignOutDevice(String),
    /// Settings › Sync, where the account's space is (from a folder's full-space message).
    ManageAccount,
    /// Ask, then do (云端空间: clearing history by time or by file, removing or deleting a folder for good).
    Ask(space::Ask),
    /// A ⋯ (or a picker) measured at `at`: its menu, hung off it; its last item in red when `danger`.
    Menu { id: SharedString, at: Bounds<Pixels>, items: Vec<(String, Act)>, danger: bool },
    /// 云端空间: a folder's list opened, or closed when it is open (library id).
    SpaceOpen(String),
    /// The open list shows this list, of this type, in this order.
    SpaceList(fdl_core::remote::cloud::api::SpaceList, Option<fdl_core::remote::cloud::api::SpaceType>, fdl_core::remote::cloud::api::SpaceSort),
    /// 查看全部, then a page more.
    SpaceMore,
    /// Ask, then move a folder's unused pictures and attachments out (library id; what this device found).
    CleanUnused(String),
    /// A deleted file back from its last version in the cloud (library id, path in the folder).
    RestoreFile(String, String),
    /// A document in a top-level folder opened (key, path in it).
    OpenFile(String, String),
    /// Ask, then empty a top-level folder's 回收站 (key, name); its unused assets are checked after.
    EmptyTrashOf(String, String),
    /// A top-level folder's 检查未使用资源 (key).
    CheckUnused(String),
    /// A synced folder's ⋯ › 镜像到 Git 仓库… (desktop): its form under the row.
    #[cfg_attr(any(target_family = "wasm", target_os = "ios", target_os = "android"), allow(dead_code))]
    Mirror(String),
    /// 输入恢复码…: its dialog, the code to type (a folder still end-to-end encrypted, cloud-e2ee-removal.md).
    RecoverWords,
    /// Bring back a folder removed from the cloud (library id).
    Restore(String),
    /// Pack every folder in the cloud into a zip (true: with their older versions).
    StartExport(bool),
    /// Download a ready export (its id).
    DownloadExport(String),
    /// Ask, then delete the account and everything in the cloud.
    DeleteAccount,
    /// Sync on or off for a top-level folder (key).
    Toggle(String, bool),
    /// 设置 › 同步's 云同步 switch (turned off signed in: asked first, `space::Ask::SyncOff`).
    SyncSwitch(bool),
    /// A library from the cloud into a new folder here (library id, its name): pick where.
    /// Pick where, then bring the cloud folder here (a folder that also has files of its own).
    Download(String, String),
    /// Bring the cloud folder here, in 文稿, in one click.
    SyncHere(String, String),
    /// Ask, then remove the folder's library from the cloud (key, name).
    RemoveFromCloud(String, String),
    /// A phone's folder that no longer syncs (key, name): off the list, its files stay in the Files app.
    RemoveHere(String, String),
    /// Pause (true) or resume a first upload or download.
    Pause(String, bool),
    SyncNow(String),
    /// A folder's 复制同步日志: what its sync did lately, for a bug report (no document contents).
    CopyLog(String),
    /// First sync with files on both sides: put the two together.
    Merge(String),
    /// A file in a top-level folder (key, path in it) shown in the file manager.
    Reveal(String, String),
    /// Get the new version of Quiet.
    Update,
    /// Sync with Quiet's service (its account).
    UseOfficial,
    /// Sync with a server of one's own: the one connected before, or connecting to or deploying one.
    UseOwn,
    /// Connect with the link in the box.
    Connect,
    /// Connect with this link (one offered from outside, the person said yes).
    ConnectTo(String),
    /// 部署到 Cloudflare: its token page opened, the token then taken off the clipboard (own::watch).
    StartDeploy,
    /// Cloudflare's page that makes a token with the permissions deploying needs (opened again).
    OpenTokenPage,
    /// 已经有服务器？: the box for a connection link.
    ShowConnect,
    /// 使用自己的域名…: the box for the server's address.
    ShowDomain,
    /// Deploy with the token (and domain) in the boxes.
    Deploy,
    /// A one-time link and QR code for another device.
    PairDevice,
    /// Ask, then make a new server key.
    RotateKey,
    UpgradeServer,
    /// Close a link shown or a failure.
    DismissSetup,
    /// 用 Cloudflare 找回: a new key for the server at this address, made with its Cloudflare account.
    Recover(String),
    /// 重新连接 a server connected before: its session when still here, else where its key comes from.
    Reconnect(String),
    /// 存成文件…: the server's connection link, with how to use it, in a text file picked.
    SaveLink(String),
    /// To one of 设置 › 同步's pages, or back to its home (None).
    Go(Option<page::Sub>),
    /// Open or close one of the home's folded rows.
    Fold(page::Fold),
    /// A folder's 有冲突 (key): its one document opened at the bar, or 待确认的改动.
    Conflicts(String),
    /// A document with a conflict opened and scrolled to its first bar (key, path in the folder).
    OpenConflict(String, String),
    /// A pick made from 待确认的改动 without opening the document (the record).
    Settle(PathBuf, super::Keep),
}

/// Where a piece sends its acts.
pub type OnAct = Rc<dyn Fn(Act, &mut Window, &mut App)>;

/// A click handler that sends `act`.
pub fn send<E>(on: &OnAct, act: Act) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let on = on.clone();
    move |_, window, cx| on(act.clone(), window, cx)
}

// ---- words

/// "just now", "5 minutes ago", "3 hours ago", then the day and time (milliseconds since 1970).
pub fn ago(ms: u64) -> String {
    let secs = ms / 1000;
    let ago = crate::time::now().saturating_sub(secs);
    match ago {
        0..60 => tr("刚刚", "just now").to_string(),
        60..3600 => crate::localized_count!(ago / 60, "{} 分钟前", "{} minute ago", "{} minutes ago", ago / 60),
        3600..86_400 => crate::localized_count!(ago / 3600, "{} 小时前", "{} hour ago", "{} hours ago", ago / 3600),
        _ => crate::ui::format_time(secs),
    }
}

/// A size as people read it: "312 MB", "1.9 GB" (decimal units below a GB are whole).
pub fn size(n: u64) -> String {
    const K: f64 = 1024.;
    let f = n as f64;
    if f < K * K { format!("{:.0} KB", (f / K).max(if n > 0 { 1. } else { 0. })) }
    else if f < K * K * K { format!("{:.0} MB", f / K / K) }
    else { let g = f / K / K / K; if (g - g.round()).abs() < 0.05 { format!("{:.0} GB", g) } else { format!("{:.1} GB", g) } }
}

pub(crate) fn count(n: u64) -> String { crate::loading::grouped(n as usize) }

/// What went wrong with a request to the cloud, in plain words for a toast; the raw message goes to the log.
/// (The web client says its own: it has no `Error`s, only the service's words.)
#[cfg(not(target_family = "wasm"))]
pub fn error_text(e: &fdl_core::remote::Error) -> String {
    use fdl_core::remote::Error as E;
    match e {
        E::Offline(_) => tr("连不上云端，检查网络后再试。", "Couldn’t reach the cloud. Check your connection and try again."),
        E::Auth(_) => tr("登录已失效，重新登录后再试。", "Your sign-in has expired. Sign in again and try once more."),
        e if fdl_core::remote::cloud::api::unsupported(e) => tr("云端服务器还不支持这项操作，等它更新后再试。", "The cloud server doesn’t support this yet. Try again once it’s updated."),
        E::NotFound(_) => tr("云端找不到要处理的内容，可能已经删除了。", "That isn’t in the cloud any more; it may have been removed."),
        E::RateLimited { .. } => tr("操作太频繁了，稍等一会儿再试。", "Too many requests. Wait a moment and try again."),
        E::Quota(_) => tr("云端空间不够了。", "Your cloud storage is full."),
        E::Upgrade => tr("请更新 Quiet 后继续同步。", "Update Quiet to keep syncing."),
        E::Local(_) => tr("这台设备上的文件读写失败。", "Files on this device couldn’t be read or written."),
        E::Locked(_) => tr("这个文件夹是旧版本加密的。把其他设备上的 Quiet 更新到最新版，或输入恢复码，就能继续同步。", "This folder was encrypted by an older version. Update Quiet on your other devices, or enter the recovery code, to keep syncing."),
        E::Rejected | E::Other(_) => tr("云端出了点问题，稍后再试。", "Something went wrong in the cloud. Try again later."),
    }.to_string()
}

/// The line under a folder's name: where its sync stands.
pub fn state_line(f: &FolderSync) -> String {
    let base = match &f.state {
        SyncState::Off => tr("只在这台电脑上", "Only on this computer").to_string(),
        SyncState::Synced { at } => crate::localized_format!("已同步 · {}", "Synced · {}", ago(*at)),
        SyncState::Syncing { phase: Phase::Checking, .. } => tr("正在检查…", "Checking…").to_string(),
        SyncState::Syncing { phase: Phase::Converting, done, total, .. } => crate::localized_format!("正在整理云端文件夹… {}%", "Updating the cloud folder… {}%", (*done * 100 / (*total).max(1)).min(99)),
        // Changes seen, how many not yet counted: no "0 of 0".
        SyncState::Syncing { phase: Phase::Uploading | Phase::FirstUpload, total: 0, bytes: None, .. } => tr("正在上传…", "Uploading…").to_string(),
        SyncState::Syncing { phase, done, total, bytes } => {
            let up = matches!(phase, Phase::Uploading | Phase::FirstUpload);
            // A first upload or download counts files, and says how far by bytes (the bar's);
            // a download of one large file counts bytes.
            let first = matches!(phase, Phase::FirstUpload | Phase::FirstDownload);
            let (a, b) = match bytes { Some((a, b)) if !up && !first => (size(*a), size(*b)), _ => (count(*done), count(*total)) };
            let line = if up { crate::localized_format!("正在上传 {} / {}", "Uploading {} of {}", a, b) } else { crate::localized_format!("正在下载 {} / {}", "Downloading {} of {}", a, b) };
            match bytes { Some((a, b)) if first && *b > 0 => format!("{line} · {}%", (*a as u128 * 100 / *b as u128).min(99)), _ => line }
        }
        // no network, or the service's own trouble (a 5xx): either way it passes and sync goes on
        SyncState::Offline => tr("暂时连不上云端 · 改动稍后自动补传", "Can’t reach the cloud right now · changes upload automatically").to_string(),
        SyncState::Paused { done, total } => crate::localized_format!("已暂停 · {} / {}", "Paused · {} of {}", count(*done), count(*total)),
        SyncState::Attention(Reason::Locked) => tr("本机文件完好 · 暂不能同步", "Local files are safe · can’t sync yet").to_string(),
        SyncState::Attention(_) => tr("需要处理", "Needs attention").to_string(),
    };
    if f.conflicts > 0 && matches!(f.state, SyncState::Synced { .. }) {
        format!("{base} · {}", crate::localized_count!(f.conflicts, "{} 处改动待确认", "{} edit to review", "{} edits to review", f.conflicts))
    } else { base }
}

/// The share of a first upload or download done, while one runs (None otherwise).
pub fn progress(state: &SyncState) -> Option<f32> {
    match state {
        SyncState::Syncing { phase: Phase::Converting, done, total, .. } => Some(*done as f32 / (*total).max(1) as f32),
        SyncState::Syncing { phase: Phase::FirstUpload | Phase::FirstDownload, done, total, bytes } => Some(match bytes { Some((a, b)) => *a as f32 / (*b).max(1) as f32, None => *done as f32 / (*total).max(1) as f32 }),
        SyncState::Paused { done, total } => Some(*done as f32 / (*total).max(1) as f32),
        _ => None,
    }
}

/// A button under a sentence: its words, what it does, whether it is the one to press.
pub struct Fix { pub label: String, pub act: Act, pub primary: bool }

fn fix(label: &str, act: Act, primary: bool) -> Fix { Fix { label: label.to_string(), act, primary } }

/// The file named in a path, for a sentence.
fn file_name(p: &str) -> &str { p.rsplit(['/', '\\']).next().unwrap_or(p) }

/// Why one file didn't come, in a few words.
/// A folder that syncs with a file or a few left out (`Reason::Missing`): orange, not red — red is a folder
/// that stopped (the user, 12-14: 「已同步 · 1 个文件没下载」).
pub fn missing_line(n: usize) -> String {
    format!("{} · {}", tr("已同步", "Synced"), crate::localized_count!(n, "{} 个文件没下载", "{} file not downloaded", "{} files not downloaded", n))
}

pub fn missing_why(w: &fdl_core::remote::engine::Why) -> &'static str {
    use fdl_core::remote::engine::Why;
    match w {
        Why::Gone => tr("云端缺少它的内容", "its contents are missing from the cloud"),
        Why::Unwritable(_) => tr("这台设备写不进这个文件", "this device can’t write it"),
        Why::Failed(_) => tr("下载多次失败", "its download kept failing"),
    }
}

/// Why a folder needs the person, in one plain sentence, and what to do about it (`quota`: the
/// account's space, for the full-space sentence).
pub fn reason(f: &FolderSync, r: &Reason, quota: Option<u64>) -> (String, Vec<Fix>) {
    let key = f.key.clone();
    let again = || fix(tr("再试一次", "Try again"), Act::SyncNow(key.clone()), false);
    match r {
        Reason::QuotaFull => (
            crate::localized_format!("云空间已满（{}），新改动只保存在这台电脑上。", "Cloud storage is full ({}). New changes are kept on this computer only.", size(quota.unwrap_or(2 << 30))),
            vec![fix(tr("管理空间…", "Manage storage…"), Act::ManageAccount, true)],
        ),
        Reason::TooLarge { files } => (
            match files.as_slice() {
                [(p, _)] => crate::localized_format!("「{}」超过 1 GB，没有上传；其他文件照常同步。", "“{}” is larger than 1 GB and isn’t uploaded; everything else syncs.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件超过 1 GB，没有上传；其他文件照常同步。", "{} file is larger than 1 GB and isn’t uploaded; everything else syncs.", "{} files are larger than 1 GB and aren’t uploaded; everything else syncs.", files.len()),
            },
            files.first().filter(|_| crate::local_files::can_reveal()).map(|(p, _)| fix(crate::local_files::show_in_files(), Act::Reveal(key.clone(), p.clone()), false)).into_iter().collect(),
        ),
        Reason::BadNames { files } => (
            match files.as_slice() {
                [p] => crate::localized_format!("「{}」的名字在这台电脑上不能用，没有下载。在另一台电脑上给它改个名字就好。", "“{}” has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", file_name(p)),
                _ => crate::localized_count!(files.len(), "{} 个文件的名字在这台电脑上不能用，没有下载。在另一台电脑上给它们改个名字就好。", "{} file has a name this computer can’t use, so it wasn’t downloaded. Rename it on the other computer.", "{} files have names this computer can’t use, so they weren’t downloaded. Rename them on the other computer.", files.len()),
            },
            vec![again()],
        ),
        Reason::Missing { files } => (
            match files.as_slice() {
                [(p, why)] => crate::localized_format!("「{}」没能下载到这台设备（{}），其他文件照常同步，稍后会自动重试。", "“{}” couldn’t be downloaded to this device ({}). Everything else syncs, and it’s retried automatically.", file_name(p), missing_why(why)),
                _ => crate::localized_count!(files.len(), "{} 个文件没能下载到这台设备，其他文件照常同步，稍后会自动重试。", "{} file couldn’t be downloaded to this device. Everything else syncs, and it’s retried automatically.", "{} files couldn’t be downloaded to this device. Everything else syncs, and they’re retried automatically.", files.len()),
            },
            vec![again(), fix(tr("复制同步日志", "Copy Sync Log"), Act::CopyLog(key.clone()), false)],
        ),
        Reason::Locked => (
            tr("本机文件都完好。这个文件夹是旧版本加密的，这台设备打不开。把其他设备上的 Quiet 更新到最新版并打开一次，它就会转成普通的云端文件夹，这里也能同步；也可以输入当时导出的恢复码。", "Your local files are safe. This folder was encrypted by an older version and this device can’t open it. Update Quiet on your other devices and open it once, and it becomes an ordinary cloud folder that syncs here too; or enter the recovery code you exported then.").to_string(),
            vec![fix(tr("输入恢复码…", "Enter Recovery Code…"), Act::RecoverWords, true), again()],
        ),
        Reason::SignIn => (
            tr("登录已过期。改动先保存在这台电脑上，重新登录后自动补传。", "Your sign-in has expired. Changes stay on this computer and upload once you sign in again.").to_string(),
            vec![fix(tr("重新登录", "Sign in again"), Act::SignIn, true)],
        ),
        Reason::Upgrade => (tr("请更新 Quiet 以继续同步。", "Update Quiet to keep syncing.").to_string(), vec![fix(tr("更新", "Update"), Act::Update, true)]),
        Reason::FirstChoice => (
            tr("这个文件夹和云端的同名文件夹里都有文件。可以把两边合到一起，也可以把云端的下载到一个新文件夹。", "This folder and the one in the cloud with the same name both have files. Put them together, or download the cloud one into a new folder.").to_string(),
            vec![fix(tr("合到一起", "Put them together"), Act::Merge(key.clone()), true),
                fix(tr("下载到新文件夹…", "Download into a new folder…"), Act::Download(f.library.clone().unwrap_or_default(), f.name.clone()), false)],
        ),
        // A phone: the device's copy is all there is of it here; upload it again, restore it, or take it off.
        Reason::LibraryGone if super::sync_first() => (
            tr("这个文件夹已在别的设备上从云端删除，不再同步。这台设备上的副本还在，30 天内也可以从云端找回。", "This folder was removed from the cloud on another device and no longer syncs. The copy on this device is still here, and it can be restored from the cloud for 30 days.").to_string(),
            vec![fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), true), fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), false), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LocalOnly => (
            tr("这个文件夹只在这台设备上，没有同步。上传到云端后，它会出现在你的所有设备上。", "This folder is only on this device and doesn’t sync. Upload it to the cloud and it’s on all your devices.").to_string(),
            vec![fix(tr("上传到云端", "Upload to Cloud"), Act::Toggle(key.clone(), true), true), fix(tr("移除", "Remove"), Act::RemoveHere(key.clone(), f.name.clone()), false)],
        ),
        Reason::LibraryGone => (
            tr("这个文件夹已从云端删除，30 天内可以找回。这台电脑上的文件都还在。", "This folder was removed from the cloud and can be restored for 30 days. The files on this computer are untouched.").to_string(),
            vec![fix(tr("找回", "Restore"), Act::Restore(f.library.clone().unwrap_or_default()), true), fix(tr("重新上传", "Upload again"), Act::Toggle(key.clone(), true), false)],
        ),
        Reason::OtherSync => (
            tr("这个文件夹也在用 GitHub 同步。一个文件夹只能用一种同步方式。", "This folder also syncs with GitHub. A folder can use only one kind of sync.").to_string(),
            vec![fix(tr("停止云同步", "Stop cloud sync"), Act::Toggle(key.clone(), false), false)],
        ),
        Reason::Local { message } => (crate::localized_format!("这台电脑读写不了这个文件夹：{}", "This folder can’t be read or written on this computer: {}", message), vec![again()]),
        // the server's own words aren't for people (they go to the log); it tries again by itself
        Reason::Other { message } => { log::warn!("sync: {message}"); (tr("同步遇到问题，正在自动重试。", "Sync ran into a problem and keeps retrying on its own.").to_string(), vec![again()]) }
    }
}

/// A folder's sentence and fixes when it needs the person.
pub fn attention(f: &FolderSync, quota: Option<u64>) -> Option<(String, Vec<Fix>)> {
    match &f.state { SyncState::Attention(r) => Some(reason(f, r, quota)), _ => None }
}

/// The buttons for `fixes`, sending through `on`.
pub fn fix_buttons(id: &str, fixes: Vec<Fix>, on: &OnAct) -> Vec<AnyElement> {
    use crate::design::{Button, ButtonSize};
    fixes.into_iter().enumerate().map(|(i, f)| {
        let b = if f.primary { Button::primary(SharedString::from(format!("{id}-fix-{i}"))) } else { Button::outline(SharedString::from(format!("{id}-fix-{i}"))) };
        b.sized(ButtonSize::Sm).label(f.label).on_click(send(on, f.act)).into_any_element()
    }).collect()
}

// ---- the app's end

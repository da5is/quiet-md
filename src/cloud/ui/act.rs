//! What the person asked for ([`Act`]), done: sync's own work straight away ([`Cloud`]), the
//! window's asked of the window it was asked in ([`crate::cloud::Ask::In`], `app::cloud::answer`):
//! a page or dialog to open, a confirm, a menu, a file to open.

use super::*;
use crate::cloud::{Ask, Confirm};
use crate::design::{Toast, ToastTone};
use crate::shared_store::SharedStore;

/// The handler every piece of sync's interface sends to: what it asks is done in the window it was clicked in.
pub fn on() -> OnAct { Rc::new(act) }

/// `a` of the window `window`, after what is under way there.
fn ask_window(window: &Window, a: Ask, cx: &mut App) { crate::cloud::ask(Ask::In(window.window_handle(), Box::new(a)), cx); }

/// Top-level folder `key`'s place on this computer.
fn dir_of(key: &str, cx: &App) -> Option<PathBuf> {
    cx.try_global::<SharedStore>()?.top_keys_dirs().into_iter().find(|(k, _)| k == key).map(|(_, d)| d)
}

/// Where a file asked for goes: the one a script picked, else the save panel's (in 文稿 first).
fn save_to(name: &str, cx: &mut App) -> Task<Option<PathBuf>> {
    let picked = crate::devtools::take_pick().and_then(|p| p.into_iter().next());
    let docs = dirs::document_dir().or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Documents"))).unwrap_or_default();
    let prompt = picked.is_none().then(|| cx.prompt_for_new_path(&docs, Some(name)));
    cx.spawn(async move |_| match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked })
}

pub fn act(act: Act, window: &mut Window, cx: &mut App) {
    let toast = |t: Toast, window: &Window, cx: &mut App| crate::design::toast::show(window.window_handle(), t, cx);
    // the explanation and the row's menu it may have come from go
    Cloud::set_pop(None, cx);
    ask_window(window, Ask::Acted, cx);
    match act {
        Act::SignIn => Cloud::sign_in(cx),
        Act::SignInApple => Cloud::sign_in_apple(cx),
        Act::SignInEmail => if crate::platform::web_client() { Cloud::sign_in_with(crate::cloud::Provider::Email, cx) } else { ask_window(window, Ask::SignInEmail { link: false }, cx) },
        Act::SignInAgain => match Cloud::status(cx).sign_ins.first().map(|m| m.provider.clone()).as_deref() {
            Some("apple") => Cloud::sign_in_apple(cx),
            Some("email") => return self::act(Act::SignInEmail, window, cx),
            _ => Cloud::sign_in(cx),
        },
        Act::AddSignIn(p) if p == "email" && !crate::platform::web_client() => ask_window(window, Ask::SignInEmail { link: true }, cx),
        Act::AddSignIn(p) => if let Some(p) = crate::cloud::Provider::parse(&p) { Cloud::add_sign_in(p, cx) },
        Act::CancelAdd => Cloud::cancel_add(cx),
        Act::RemoveSignIn(p) => Cloud::remove_sign_in(&p, cx),
        Act::CancelSignIn => Cloud::cancel_sign_in(cx),
        Act::SyncSwitch(on) => Cloud::set_sync(on, cx),
        Act::SignOut => Cloud::sign_out(cx),
        Act::SignOutEverywhere => Cloud::sign_out_everywhere(cx),
        Act::SignOutDevice(id) => Cloud::revoke_session(&id, cx),
        Act::ManageAccount => ask_window(window, Ask::ShowSync { open: true, sub: Some(page::Sub::Space) }, cx),
        Act::Ask(a) => ask_window(window, Ask::Confirm(Confirm::Space(a)), cx),
        Act::RecoverWords => ask_window(window, Ask::RecoverWords, cx),
        Act::Menu { id, at, items, danger } => ask_window(window, Ask::Menu { id, at, items, danger }, cx),
        Act::SpaceOpen(lib) => {
            let open = Cloud::status(cx).space.as_ref().and_then(|v| v.open.as_ref()).is_some_and(|o| o.library == lib);
            if open { Cloud::close_space_list(cx) } else { Cloud::space_list(&lib, Default::default(), None, Default::default(), false, cx) }
        }
        Act::SpaceList(list, kind, sort) => if let Some(o) = Cloud::status(cx).space.as_ref().and_then(|v| v.open.clone()) { Cloud::space_list(&o.library, list, kind, sort, false, cx) },
        Act::SpaceMore => if let Some(o) = Cloud::status(cx).space.as_ref().and_then(|v| v.open.clone()) { Cloud::space_list(&o.library, o.list, o.kind, o.sort, true, cx) },
        Act::CleanUnused(lib) => {
            let found = Cloud::status(cx).space.as_ref().and_then(|v| v.unused.get(&lib).cloned());
            if let Some((key, files)) = found && let Some(dir) = dir_of(&key, cx) {
                // asked again as it is done (the sweep runs once more before anything moves)
                Cloud::note_unused(&lib, &key, vec![], cx);
                crate::shell::ask(window.window_handle(), crate::shell::Ask::RemoveUnused(dir, files), cx);
            }
        }
        Act::RestoreFile(lib, path) => {
            let task = Cloud::restore_file(&lib, &path, cx);
            let name = space::display_name(&path);
            let at = window.window_handle();
            cx.spawn(async move |cx| {
                let r = task.await;
                cx.update(|cx| crate::design::toast::show(at, match r {
                    Ok(()) => Toast::new(ToastTone::Success, crate::localized_format!("已恢复「{}」", "Restored “{}”", name)),
                    Err(e) => Toast::new(ToastTone::Error, format!("{}{e}", tr("没能恢复：", "Couldn’t restore it: "))),
                }, cx));
            }).detach();
        }
        Act::OpenFile(key, path) => ask_window(window, Ask::OpenFile { key, path }, cx),
        Act::EmptyTrashOf(key, name) => ask_window(window, Ask::Confirm(Confirm::EmptyTrashOf(key, name)), cx),
        Act::Mirror(key) => ask_window(window, Ask::Mirror(key), cx),
        Act::CheckUnused(key) => if let Some(dir) = dir_of(&key, cx) { ask_window(window, Ask::CheckUnused(dir), cx) },
        // signed out, the menu's 同步到云端 leads to signing in first
        Act::Toggle(key, on) => {
            let s = Cloud::status(cx);
            if on && !matches!(s.account, AccountState::SignedIn { .. }) { ask_window(window, Ask::OpenSync, cx) }
            // one the cloud has already (local::pair): joined and put together, nothing asked
            else if let Some(lib) = s.paired.get(&key).filter(|_| on).cloned() { Cloud::join(&key, &format!("+{lib}"), cx) }
            else { Cloud::set_folder(&key, on, cx) }
        }
        Act::SyncHere(lib, name) => {
            // the web client opens it in this browser: nowhere to put it
            let into = if crate::platform::web_client() { PathBuf::new() } else { crate::devtools::take_pick().and_then(|p| p.into_iter().next()).unwrap_or_else(|| crate::cloud::default_place(&name, cx)) };
            Cloud::download(&lib, into, cx);
        }
        Act::Download(lib, name) => {
            let into = save_to(&name, cx);
            cx.spawn(async move |cx| if let Some(into) = into.await { cx.update(|cx| Cloud::download(&lib, into, cx)) }).detach();
        }
        Act::Restore(lib) => Cloud::restore(&lib, cx),
        Act::StartExport(history) => Cloud::start_export(history, cx),
        Act::DownloadExport(id) => Cloud::download_export(&id, cx),
        Act::DeleteAccount => if let AccountState::SignedIn { email, .. } = &Cloud::status(cx).account { let email = email.clone(); ask_window(window, Ask::Confirm(Confirm::DeleteAccount(email)), cx) },
        Act::RemoveFromCloud(key, name) => ask_window(window, Ask::Confirm(Confirm::RemoveFromCloud(key, name)), cx),
        Act::RemoveHere(key, name) => ask_window(window, Ask::Confirm(Confirm::RemoveHere(key, name)), cx),
        Act::Pause(key, paused) => Cloud::pause(&key, paused, cx),
        Act::UseOfficial => Cloud::use_official(cx),
        Act::UseOwn => {
            Cloud::use_own(cx);
            // A connection link copied before choosing this is offered straight away (not on a phone: iOS asks
            // 允许粘贴 for any read the person didn't start with 粘贴; the link goes in the field there).
            if !cfg!(mobile) && crate::cloud::selfhost_entries() && Cloud::status(cx).server.is_none() && let Some(t) = cx.read_from_clipboard().and_then(|c| c.text())
                && fdl_core::app_url::Connection::parse(t.trim()).is_some() { Cloud::offer(t.trim(), cx) }
        }
        Act::ShowConnect => own::open(own::Input::Connect, cx),
        Act::ShowDomain => own::open(own::Input::Domain, cx),
        #[cfg(not(target_family = "wasm"))]
        Act::StartDeploy => {
            let url = fdl_core::remote::cloud::deploy::token_page();
            if crate::devtools::scripted() { eprintln!("devtools: open {url}") } else { cx.open_url(&url) }
            Cloud::await_token(cx);
            own::watch(cx);
        }
        #[cfg(target_family = "wasm")]
        Act::StartDeploy => {}
        Act::Connect => { let t = own::text(own::Input::Connect, cx); if !t.trim().is_empty() { Cloud::connect(&t, cx) } }
        Act::ConnectTo(link) => Cloud::connect(&link, cx),
        #[cfg(not(target_family = "wasm"))]
        Act::OpenTokenPage => { let url = fdl_core::remote::cloud::deploy::token_page(); if crate::devtools::scripted() { eprintln!("devtools: open {url}") } else { cx.open_url(&url) } }
        #[cfg(target_family = "wasm")]
        Act::OpenTokenPage => {}
        Act::Deploy => own::deploy(cx),
        Act::Recover(base) => Cloud::recover(None, &base, cx),
        Act::Reconnect(base) => Cloud::reconnect(&base, cx),
        #[cfg(not(target_family = "wasm"))]
        Act::SaveLink(link) => {
            let base = fdl_core::app_url::Connection::parse(&link).map(|c| c.base).unwrap_or_default();
            let text = own::link_file(&link, &base);
            let name = crate::localized_format!("Quiet 服务器连接链接（{}）.txt", "Quiet server link ({}).txt", own::host(&base));
            let into = save_to(&name, cx);
            let at = window.window_handle();
            cx.spawn(async move |cx| {
                let Some(into) = into.await else { return };
                let t = match std::fs::write(&into, text.as_bytes()) {
                    Ok(()) => Toast::new(ToastTone::Success, crate::localized_format!("已存到 {}", "Saved to {}", into.display())),
                    Err(e) => Toast::new(ToastTone::Error, e.to_string()),
                };
                cx.update(|cx| crate::design::toast::show(at, t, cx));
            }).detach();
        }
        #[cfg(target_family = "wasm")]
        Act::SaveLink(_) => {}
        Act::PairDevice => Cloud::pair_device(cx),
        Act::RotateKey => ask_window(window, Ask::Confirm(Confirm::RotateKey), cx),
        Act::UpgradeServer => Cloud::upgrade_server(cx),
        Act::DismissSetup => Cloud::dismiss_setup(cx),
        Act::SyncNow(key) => Cloud::sync_now(Some(&key), cx),
        Act::CopyLog(key) => {
            cx.write_to_clipboard(ClipboardItem::new_string(Cloud::sync_log(&key, cx)));
            toast(Toast::new(ToastTone::Success, tr("已复制同步日志", "Sync log copied")), window, cx);
        }
        Act::Merge(key) => Cloud::merge_first(&key, cx),
        Act::Go(sub) => ask_window(window, Ask::ShowSync { open: false, sub }, cx),
        Act::Conflicts(key) => {
            let s = Cloud::status(cx);
            match s.pending.get(&key).map(Vec::as_slice) {
                Some([one]) if !one.gone => { let path = one.path.clone(); ask_window(window, Ask::OpenConflict { key, path }, cx) }
                _ => ask_window(window, Ask::ShowSync { open: true, sub: Some(page::Sub::Conflicts) }, cx),
            }
        }
        Act::OpenConflict(key, path) => ask_window(window, Ask::OpenConflict { key, path }, cx),
        Act::Settle(record, keep) => {
            let done = Cloud::resolve(&record, keep, cx);
            ask_window(window, Ask::Settled, cx);
            toast(match &done { Ok(_) => Toast::new(ToastTone::Success, tr("已处理", "Done")), Err(e) => super::not_settled(e) }, window, cx);
        }
        Act::Fold(which) => Cloud::set_view(cx, |v| match which { page::Fold::Elsewhere => v.elsewhere = !v.elsewhere, page::Fold::Deleted => v.deleted = !v.deleted }),
        Act::Reveal(key, path) => {
            if let Some(dir) = dir_of(&key, cx) {
                // a library key's / are the platform's separators (Windows' shell takes no /)
                let p = path.split('/').fold(dir.clone(), |p, c| p.join(c));
                if crate::devtools::scripted() { eprintln!("devtools: reveal {}", p.display()) } else { cx.reveal_path(if p.exists() { &p } else { &dir }); }
            }
        }
        Act::Update => ask_window(window, Ask::Update, cx),
    }
    window.refresh();
}

//! 设置 › 同步's 镜像到 Git 仓库: a synced folder's form, and its mirror's line under its row.
use crate::settings::view::SettingsView;
use crate::cloud::Cloud;
use crate::design::{Button, ButtonSize, Field, FieldSize, color, geo};
use crate::design::Input;
use crate::input::TextFieldEvent;
use crate::l10n::tr;
use fdl_core::mirror::{self, Mirror};
use gpui::prelude::FluentBuilder;
use gpui::*;
use std::collections::HashMap;
use crate::mirror_settings::{Form, Line, Mirrors, line, push, short};

impl SettingsView {
    /// The folder's ⋯ › 镜像到 Git 仓库…: the form under its row, filled with the mirror it has.
    pub(crate) fn open_mirror_form(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let old = Cloud::mirror_place(cx).and_then(|p| p.get(key).map(|m| { let t = p.token(&m.url).is_some(); (m, t) }));
        let has_token = old.as_ref().is_some_and(|o| o.1);
        let mut field = |placeholder: SharedString, text: &str, cx: &mut Context<Self>| cx.new(|cx| { let mut f = Input::new(placeholder, window, cx); f.set_text(text, cx); f });
        let url = field("https://github.com/you/notes".into(), &old.as_ref().map(|o| o.0.url.clone()).unwrap_or_default(), cx);
        let branch = field("main".into(), old.as_ref().map(|o| o.0.branch.as_str()).filter(|b| *b != "main").unwrap_or(""), cx);
        let token = field(if has_token { tr("已保存的令牌，留空不改", "Saved token; leave empty to keep it") } else { "github_pat_…" }.into(), "", cx);
        token.update(cx, |f, _| f.masked = true);
        let k = key.to_string();
        let subs = [&url, &branch, &token].map(|f| { let k = k.clone(); cx.subscribe(f, move |w, _, ev: &TextFieldEvent, cx| match ev {
            TextFieldEvent::Submit => w.save_mirror(&k, cx),
            TextFieldEvent::Cancel => w.close_mirror_form(cx),
            _ => {}
        }) }).into();
        let focus = url.focus_handle(cx);
        cx.default_global::<Mirrors>().form = Some(Form { key: k, url, branch, token, existing: old.is_some(), error: None, _subs: subs });
        cx.defer(move |cx| if let Some(w) = cx.active_window() { let _ = w.update(cx, |_, window, cx| window.focus(&focus, cx)); });
        cx.notify();
    }

    fn close_mirror_form(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<Mirrors>().form = None;
        cx.notify();
    }

    /// 保存并推送: the address made `https://…/name.git`, the token into the keychain, then a push. A
    /// new address or branch starts the local copy over (as `quiet sync mirror URL`).
    fn save_mirror(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(place) = Cloud::mirror_place(cx) else { return };
        let Some(f) = cx.global::<Mirrors>().form.as_ref().filter(|f| f.key == key) else { return };
        let (url, branch, token) = (f.url.read(cx).text.trim().to_string(), f.branch.read(cx).text.trim().to_string(), f.token.read(cx).text.trim().to_string());
        let branch = if branch.is_empty() { "main".to_string() } else { branch };
        let r = (|| -> Result<(), String> {
            let url = mirror::normalize(&url).map_err(|_| tr("要填 https:// 开头的仓库地址。", "Enter the repository’s https:// address.").to_string())?;
            let old = place.get(key);
            // a corrected address keeps the token saved for the old one
            let token = if token.is_empty() && place.token(&url).is_none() { old.as_ref().and_then(|o| place.token(&o.url)).unwrap_or_default() } else { token };
            if token.is_empty() && place.token(&url).is_none() { return Err(tr("要填访问令牌。", "Enter an access token.").into()) }
            if !token.is_empty() { place.set_token(&url, &token).map_err(|e| e.to_string())?; }
            let keep = old.as_ref().is_some_and(|o| o.url == url && o.branch == branch);
            if !keep { let _ = std::fs::remove_dir_all(place.dir.join(key).join("repo.git")); }
            if let Some(o) = old.as_ref().filter(|o| o.url != url) { place.forget_token(&o.url) }
            place.save(key, &Mirror { url, branch, ..old.filter(|_| keep).unwrap_or_default() }).map_err(|e| e.to_string())
        })();
        match r {
            Err(e) => { if let Some(f) = cx.default_global::<Mirrors>().form.as_mut() { f.error = Some(e) } cx.notify() }
            Ok(()) => {
                let st = cx.default_global::<Mirrors>();
                (st.form, _) = (None, st.failed.remove(key));
                push(key, false, cx);
            }
        }
    }

    /// 停止镜像: the settings, the local copy and the token go; the repository is left as it is.
    fn stop_mirror(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(p) = Cloud::mirror_place(cx) && let Err(e) = p.remove(key) { self.show_toast_kind(crate::ui::ToastKind::Error, &e.to_string(), cx) }
        let st = cx.default_global::<Mirrors>();
        st.form = None;
        st.failed.remove(key);
        cx.notify();
    }

    /// What goes under each synced folder's row in Settings › Sync: its form while open, else its mirror's line.
    pub(super) fn mirror_rows(&self, cx: &mut Context<Self>) -> HashMap<String, AnyElement> {
        let Some(place) = Cloud::mirror_place(cx) else { return HashMap::new() };
        let keys: Vec<String> = Cloud::status(cx).folders.iter().filter(|f| f.library.as_deref().is_some_and(|l| !l.is_empty())).map(|f| f.key.clone()).collect();
        let mut out = HashMap::new();
        for key in keys {
            let open = cx.try_global::<Mirrors>().and_then(|m| m.form.as_ref()).is_some_and(|f| f.key == key);
            if open { out.insert(key.clone(), self.mirror_form(cx)); continue }
            if let Some(m) = place.get(&key) { out.insert(key.clone(), self.mirror_line(&key, &m, cx)); }
        }
        out
    }

    fn mirror_line(&self, key: &str, m: &Mirror, cx: &mut Context<Self>) -> AnyElement {
        let st = cx.default_global::<Mirrors>();
        let busy = st.busy.contains(key) || st.waiting.contains(key) && m.pushed_at == 0;
        let shown = Line { place: format!("{} · {}", short(&m.url), m.branch), busy, pushed_at: m.pushed_at, failed: st.failed.get(key).map(|f| (f.text.clone(), f.force)), too_big: st.too_big.get(key).copied().unwrap_or(0) };
        let k = key.to_string();
        line(key, &shown, std::rc::Rc::new(move |force, _, cx| push(&k, force, cx)))
    }

    fn mirror_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let g = geo();
        let Some(f) = cx.global::<Mirrors>().form.as_ref() else { return div().into_any_element() };
        let (key, url, branch, token, existing, error) = (f.key.clone(), f.url.clone(), f.branch.clone(), f.token.clone(), f.existing, f.error.clone());
        // as 网络代理's field: drawn without a window, so no focus ring
        let input = |id: &str, e: &Entity<Input>| Field::new(SharedString::from(format!("mirror-{id}"))).sized(FieldSize::Sm).child(div().flex_1().min_w_0().child(e.clone()));
        let label = |s: &str| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground()).child(s.to_string());
        let (k1, k2) = (key.clone(), key.clone());
        div().w_full().px(px(g.item_px)).pb(px(g.item_py)).child(
            div().w_full().p(px(12.)).rounded(px(crate::design::R)).border_1().border_color(color::border()).flex().flex_col().gap(px(10.))
                .child(div().flex().flex_col().gap(px(2.))
                    .child(div().text_size(px(g.text)).line_height(px(g.text * 1.5)).font_weight(FontWeight::MEDIUM).text_color(color::foreground()).child(tr("镜像到 Git 仓库", "Mirror to a Git repository")))
                    .child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                        .child(crate::ui::ui_para(tr("每次同步后，把这个文件夹的改动推到 Git 仓库，一次改动一个提交。只推过去，不从仓库拉回来。", "After each sync, this folder’s changes go to a Git repository, one commit per change. Nothing comes back from the repository.")))))
                .child(div().flex().flex_col().gap(px(4.)).child(label(tr("仓库地址", "Repository address"))).child(input("url", &url)))
                .child(div().flex().gap(px(8.))
                    .child(div().w(px(120.)).flex().flex_col().gap(px(4.)).child(label(tr("分支", "Branch"))).child(input("branch", &branch)))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(label(tr("访问令牌", "Access token"))).child(input("token", &token))))
                .child(div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::muted_foreground())
                    .child(crate::ui::ui_para(tr("GitHub 上用 Fine-grained token，给这个仓库 Contents 的读写权限。令牌存在这台电脑的钥匙串里。", "On GitHub, use a fine-grained token with read and write access to this repository’s Contents. The token is kept in this computer’s keychain."))))
                .children(error.map(|e| div().text_size(px(g.text_xs)).line_height(px(g.text_xs * 1.5)).text_color(color::destructive()).child(crate::ui::ui_para(e))))
                .child(div().flex().items_center().gap(px(8.))
                    .when(existing, |d| d.child(Button::outline("mirror-stop").sized(ButtonSize::Sm).label(tr("停止镜像", "Stop Mirroring")).on_click(cx.listener(move |w, _, _, cx| w.stop_mirror(&k1, cx)))))
                    .child(div().flex_1())
                    .child(Button::outline("mirror-cancel").sized(ButtonSize::Sm).label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| w.close_mirror_form(cx))))
                    .child(Button::primary("mirror-save").sized(ButtonSize::Sm).label(tr("保存并推送", "Save and Push")).on_click(cx.listener(move |w, _, _, cx| w.save_mirror(&k2, cx))))))
            .into_any_element()
    }
}

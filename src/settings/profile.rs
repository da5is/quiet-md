//! 设置 › 通用 › 你的资料: the picture (picked and cut round here) and the name.
use crate::settings::view::SettingsView;
use crate::design::{color, Avatar, Button, ButtonSize, Dialog};
use crate::design::rows::row; use crate::l10n::tr;
use gpui::*;
#[cfg(not(target_family = "wasm"))]
use crate::profile_ui::AvatarCrop;
use crate::profile_ui::{CIRCLE, VIEW, ZOOM_MAX};

impl SettingsView {
    /// 你的资料's card: 头像 (picked and cut here, or the account's, or the initial) and 昵称.
    pub(crate) fn profile_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = crate::profile::name();
        let own = crate::profile::own_picture();
        let account = crate::profile::account_picture();
        let picture = own.clone().or(account.clone());
        let about = match (&own, &account) {
            (None, Some(_)) => tr("用在评论里。现在用的是云账号的头像。", "Shown on your comments. It’s your cloud account’s picture for now."),
            _ => tr("用在评论里。没有设置时显示名字的首字。", "Shown on your comments. Without one, the first letter of your name."),
        };
        let fallback = crate::profile::account_name().unwrap_or_else(fdl_core::comments::system_author);
        if self.profile_name_field.read(cx).placeholder().as_ref() != fallback {
            let f = fallback.clone();
            self.profile_name_field.update(cx, |t, cx| t.set_placeholder(f, cx));
        }
        let name_about = if crate::profile::account_name().is_some() {
            tr("评论里显示的名字。留空则用云账号的名字。", "The name on your comments. Empty uses your cloud account’s.")
        } else {
            tr("评论里显示的名字。留空则用系统账户的名字。", "The name on your comments. Empty uses your system account’s.")
        };
        // GPUI has no picture picker on iOS yet (nor a file on the web): the account's, or the initial, there
        let can_pick = !cfg!(any(target_os = "ios", target_family = "wasm"));
        let avatar = Avatar::new(&name).tinted(&name).picture(picture).sized(40.);
        let mut pic = div().flex().items_center().gap(px(8.));
        pic = if can_pick {
            pic.child(div().id("profile-avatar").relative().cursor_pointer().rounded_full().child(avatar)
                    .on_click(cx.listener(|w, _, window, cx| w.pick_avatar(window, cx)))
                    .children(crate::devtools::anchor_probe("profile-avatar")))
                .child(Button::outline("profile-pick").sized(ButtonSize::Sm).label(tr("选择图片…", "Choose Picture…"))
                    .on_click(cx.listener(|w, _, window, cx| w.pick_avatar(window, cx))))
        } else { pic.child(avatar) };
        if own.is_some() && can_pick {
            pic = pic.child(div().relative().child(Button::ghost("profile-remove").sized(ButtonSize::Sm).label(tr("移除", "Remove"))
                .on_click(cx.listener(|w, _, _, cx| {
                    w.set_pref(|p| p.profile_avatar.clear(), cx);
                    crate::profile::remove_old(None);
                    cx.notify();
                }))).children(crate::devtools::anchor_probe("profile-remove")));
        }
        vec![
            row(tr("头像", "Picture"), Some(about.into()), pic).into_any_element(),
            row(tr("昵称", "Name"), Some(name_about.into()),
                crate::design::Field::new("pref-profile-name").sized(crate::design::FieldSize::Sm).w(px(200.))
                    .child(div().relative().flex_1().min_w_0().child(self.profile_name_field.clone()).children(crate::devtools::anchor_probe("profile-name")))).into_any_element(),
        ]
    }

    /// 选择图片…: a picture from this computer, then the dialog to cut it round.
    pub(crate) fn pick_avatar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        {
            let picked = crate::devtools::take_pick();
            let exts: Vec<SharedString> = ["png", "jpg", "jpeg", "gif", "webp", "heic", "tiff", "bmp"].map(SharedString::from).to_vec();
            let prompt = picked.is_none().then(|| cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(tr("选择", "Choose").into()), extensions: Some(exts) }));
            cx.spawn_in(window, async move |this, cx| {
                let paths = match prompt { Some(p) => p.await.ok().and_then(Result::ok).flatten(), None => picked };
                let Some(path) = paths.and_then(|p| p.into_iter().next()) else { return };
                let _ = this.update(cx, |w, cx| match crate::profile::image_size(&path) {
                    Some((iw, ih)) => { w.avatar_crop = Some(AvatarCrop::new(path, iw as f32, ih as f32)); cx.notify() }
                    None => w.show_toast_kind(crate::ui::ToastKind::Error, tr("无法读取这张图片", "Couldn’t read this picture"), cx),
                });
            }).detach();
        }
        #[cfg(target_family = "wasm")]
        { let _ = (window, cx); }
    }

    fn save_avatar(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.avatar_crop.take() else { return };
        #[cfg(not(target_family = "wasm"))]
        {
            let (x, y, side) = c.square();
            match crate::profile::save_avatar(&c.path, x, y, side) {
                Ok(name) => self.set_pref(|p| p.profile_avatar = name, cx),
                Err(e) => self.show_toast_kind(crate::ui::ToastKind::Error, &format!("{}: {e}", tr("头像保存失败", "Couldn’t save the picture")), cx),
            }
        }
        #[cfg(target_family = "wasm")]
        let _ = c;
        cx.notify();
    }

    /// The dialog a picked picture is cut round in.
    pub(crate) fn render_avatar_crop(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.avatar_crop.as_ref()?;
        let s = c.scale();
        let (left, top) = (VIEW / 2. - c.cx * s, VIEW / 2. - c.cy * s);
        // the window round the circle dimmed: a ring as wide as the box's corners are far
        let ring = (VIEW * std::f32::consts::SQRT_2 - CIRCLE) / 2. + 2.;
        let me = cx.entity().downgrade();
        let stage = div().id("avatar-stage").relative().size(px(VIEW)).flex_none().overflow_hidden().rounded(px(crate::design::R)).bg(color::muted()).cursor_grab()
            .child(img(c.path.clone()).absolute().left(px(left)).top(px(top)).w(px(c.w * s)).h(px(c.h * s)))
            .child(div().absolute().left(px((VIEW - CIRCLE) / 2. - ring)).top(px((VIEW - CIRCLE) / 2. - ring)).size(px(CIRCLE + 2. * ring)).rounded_full()
                .border(px(ring)).border_color(gpui::black().opacity(0.45)))
            .child(div().absolute().left(px((VIEW - CIRCLE) / 2.)).top(px((VIEW - CIRCLE) / 2.)).size(px(CIRCLE)).rounded_full().border_1().border_color(gpui::white().opacity(0.8)))
            .children(crate::devtools::anchor_probe("avatar-stage"))
            .child(canvas(|_, _, _| {}, move |_, _, window, _| {
                let me = me.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble || ev.pressed_button != Some(MouseButton::Left) { return }
                    let _ = me.update(cx, |w, cx| {
                        let Some(c) = w.avatar_crop.as_mut() else { return };
                        if c.slide {
                            let b = c.slider.get();
                            let t = ((f32::from(ev.position.x - b.left()) - crate::design::control::SLIDER_THUMB / 2.) / (f32::from(b.size.width) - crate::design::control::SLIDER_THUMB).max(1.)).clamp(0., 1.);
                            c.set_zoom(1. + t * (ZOOM_MAX - 1.));
                        } else if let Some((at, x, y)) = c.drag {
                            let s = c.scale();
                            c.cx = x - f32::from(ev.position.x - at.x) / s;
                            c.cy = y - f32::from(ev.position.y - at.y) / s;
                            c.clamp();
                        } else { return }
                        cx.notify();
                    });
                });
            }).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(|w, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if let Some(c) = w.avatar_crop.as_mut() { c.drag = Some((ev.position, c.cx, c.cy)) }
            }))
            .on_scroll(cx.listener(|w, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(16.)).y);
                if let Some(c) = w.avatar_crop.as_mut() { c.set_zoom(c.zoom * (1. + dy * 0.004)); cx.notify() }
            }));
        let bounds = c.slider.clone();
        let t = (c.zoom - 1.) / (ZOOM_MAX - 1.);
        let slider = div().id("avatar-zoom").relative().w(px(VIEW)).py(px(2.))
            .child(crate::design::Slider::new("avatar-zoom-slider", t).keys(0.05, {
                let me = cx.entity().downgrade();
                move |v, _, cx| { let _ = me.update(cx, |w, cx| if let Some(c) = w.avatar_crop.as_mut() { c.set_zoom(1. + v * (ZOOM_MAX - 1.)); cx.notify() }); }
            }))
            .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Left, cx.listener(|w, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let Some(c) = w.avatar_crop.as_mut() else { return };
                c.slide = true;
                let b = c.slider.get();
                let t = ((f32::from(ev.position.x - b.left()) - crate::design::control::SLIDER_THUMB / 2.) / (f32::from(b.size.width) - crate::design::control::SLIDER_THUMB).max(1.)).clamp(0., 1.);
                c.set_zoom(1. + t * (ZOOM_MAX - 1.));
                cx.notify();
            }));
        let release = |w: &mut SettingsView, cx: &mut Context<SettingsView>| if let Some(c) = w.avatar_crop.as_mut() { c.drag = None; c.slide = false; cx.notify() };
        let dialog = Dialog::new("avatar-crop").w(px(VIEW + 48.)).title(tr("设置头像", "Set Picture")).description(tr("拖动图片调整位置，滑块缩放。", "Drag the picture to place it; the slider zooms."))
            .closable(cx.listener(|w, _, _, cx| { w.avatar_crop = None; cx.notify() }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, cx.listener(move |w, _, _, cx| release(w, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |w, _, _, cx| release(w, cx)))
            .child(div().flex().flex_col().items_center().gap(px(16.)).child(stage)
                .child(div().flex().items_center().gap(px(10.)).child(crate::design::icon("image", 14., color::muted_foreground())).child(slider.w(px(VIEW - 52.))).child(crate::design::icon("image", 18., color::muted_foreground()))))
            .footer(div().flex().justify_end().gap(px(8.))
                .child(Button::outline("avatar-cancel").label(tr("取消", "Cancel")).on_click(cx.listener(|w, _, _, cx| { w.avatar_crop = None; cx.notify() })))
                .children(crate::devtools::anchor_probe("avatar-cancel"))
                .child(div().relative().child(Button::primary("avatar-save").label(tr("保存", "Save")).on_click(cx.listener(|w, _, _, cx| w.save_avatar(cx))))
                    .children(crate::devtools::anchor_probe("avatar-save"))));
        Some(deferred(crate::design::scrim().id("avatar-crop-mask")
            .on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| { w.avatar_crop = None; cx.notify() }))
            .child(dialog)).with_priority(crate::design::layer::DIALOG).into_any_element())
    }
}

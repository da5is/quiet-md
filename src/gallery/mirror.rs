//! On the desktop, a Git mirror's line under its folder in Settings › Sync (`mirror_settings`) in each
//! state. Made-up data; a click says what it would do.

use super::*;

type Cx<'a> = Context<'a, Gallery>;

pub fn mirror(_g: &mut Gallery, _w: &mut Window, _cx: &mut Cx) -> Div {
    let body = div().flex().flex_col().gap(px(32.));
    #[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
    let body = body.child(group("设置 › 同步：文件夹的 Git 镜像（推送过、正在推送、还没推送、推送失败、文件太大）", mirrors(_cx)));
    body
}

#[cfg(not(any(target_family = "wasm", target_os = "ios", target_os = "android")))]
fn mirrors(cx: &mut Cx) -> Div {
    use crate::design::{Card, Separator};
    use crate::mirror_settings::{Line, line, sample_failure};
    let me = cx.entity().downgrade();
    let on: crate::mirror_settings::OnPush = std::rc::Rc::new(move |force, _, cx| { let _ = me.update(cx, |g, cx| g.say(if force { "覆盖远端分支" } else { "推送" }, cx)); });
    let now = fdl_core::time::now_ms();
    let place = "github.com/han/notes · main".to_string();
    let lines = [
        Line { place: place.clone(), busy: false, pushed_at: now - 180_000, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: true, pushed_at: now - 180_000, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: 0, failed: None, too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: now - 3_600_000, failed: Some(sample_failure(false)), too_big: 0 },
        Line { place: place.clone(), busy: false, pushed_at: now - 3_600_000, failed: Some(sample_failure(true)), too_big: 0 },
        Line { place, busy: false, pushed_at: now - 60_000, failed: None, too_big: 2 },
    ];
    let n = lines.len();
    let mut c = Card::new("g-mirrors").w(px(640.));
    for (i, l) in lines.iter().enumerate() {
        c = c.child(div().pt(px(crate::design::geo().item_py)).child(line(&format!("g{i}"), l, on.clone())));
        if i + 1 < n { c = c.child(Separator::new()) }
    }
    div().child(c)
}

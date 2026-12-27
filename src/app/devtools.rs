//! The window's side of `devtools` (its `impl Workspace`): moved here from src/devtools.rs,
//! which keeps the feature's own types and logic.
mod priority;
mod board_reload;
mod board_state;

use gpui::*;
use crate::devtools::{CURRENT, FRAME, FRAME_INSTR, MAIN, RECORDING, WINDOWS};
use std::time::Duration;
use web_time::Instant;
use crate::devtools::{BENCHING, CURSOR_LOG, DRAG_AT, FILE_DRAG, FIRST_FRAME, LISTED, MODS, ORIGIN, PICK, POINTER, RENDER_NS, RUNNING, STEP,  ease, emit, epoch_ms, exec_epoch_ms, flush_frames, fps, frame_log, frames_on, held, instructions, nums, park,  probed_anchor, row_bounds, row_center, rows_begin, script_windows, shifted, since_launch};
#[cfg(target_os = "macos")]
use crate::devtools::native;
#[cfg(target_os = "macos")]
use crate::devtools::ns_view_of;

fn log_pointer(x: f32, y: f32, what: &str) {
    use std::io::Write;
    *POINTER.lock().unwrap() = (x, y);
    if let Some((start, f)) = CURSOR_LOG.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{:.4} {x:.1} {y:.1} {what}", start.elapsed().as_secs_f64());
    }
}

/// A window opened beside the main one during a scripted run (a document's
/// own window): parked like it, and reachable with `window <n>`.
pub fn opened(window: &mut Window, cx: &mut App) {
    if std::env::var_os("FDL_SCRIPT").is_none() { return }
    // The first window shown: the script plays here.
    if !RUNNING.load(std::sync::atomic::Ordering::Relaxed) { return start(window, cx) }
    #[cfg(target_os = "macos")]
    let Some(ns_view) = ns_view_of(window) else { return };
    #[cfg(not(target_os = "macos"))]
    let ns_view = 0usize;
    WINDOWS.with(|w| w.borrow_mut().push((window.window_handle(), ns_view)));
    cx.spawn(async move |cx| park(ns_view, cx).await).detach();
}

pub fn start(window: &mut Window, cx: &mut App) {
    let Ok(path) = std::env::var("FDL_SCRIPT") else { return };
    let Ok(script) = std::fs::read_to_string(&path) else {
        eprintln!("devtools: cannot read {path}");
        return;
    };
    let handle = window.window_handle();
    #[cfg(target_os = "macos")]
    let Some(ns_view) = ns_view_of(window) else { return };
    #[cfg(not(target_os = "macos"))]
    let ns_view = 0usize;
    #[cfg(target_os = "macos")]
    native::no_app_nap();
    // One script per run: a window opened later (first launch's pages hand
    // over to the main window) becomes where the rest of it plays.
    CURRENT.with(|c| c.set(Some((handle, ns_view))));
    MAIN.with(|c| c.set(Some((handle, ns_view))));
    if RUNNING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        cx.spawn(async move |cx| park(ns_view, cx).await).detach();
        return;
    }
    cx.spawn(async move |cx| {
        // `FDL_RECORD_START=<file.mp4>`: recording from the window's first frame, before the script starts.
        let mut recording: Option<std::rc::Rc<std::cell::Cell<bool>>> = std::env::var("FDL_RECORD_START").ok().map(|f| start_recording(handle, &f, cx));
        park(ns_view, cx).await;
        // Only leading whitespace is insignificant: `type ab ` types a trailing space.
        for line in script.lines().map(str::trim_start).filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
            let Some((handle, ns_view)) = CURRENT.with(|c| c.get()) else { break };
            let _ = ns_view;
            let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
            // `row` / `rrow` / `hoverrow <title>`, `anchor <name>`: the same step at that row's (or control's)
            // middle, looked up in a fresh frame. Not there: stop rather than click into nothing.
            let resolved;
            let (cmd, rest) = match cmd {
                "row" | "rrow" | "hoverrow" | "anchor" => {
                    let name = rest.trim();
                    let at = handle.update(cx, |root, window, cx| {
                        // This frame's rows only: a sidebar row or menu not drawn since stays out.
                        rows_begin(window);
                        window.refresh();
                        window.draw(cx).clear(cx);
                        if cmd != "anchor" { return row_center(window, name); }
                        let ws = crate::app::ws_in(&root, cx).map_err(|_| "no workspace window".to_string())?;
                        let b = ws.read(cx).folder_page.read(cx).anchor(name).or_else(|| probed_anchor(window, name)).ok_or(format!("no anchor {name:?}"))?;
                        Ok((f32::from(b.center().x).round(), f32::from(b.center().y).round()))
                    }).unwrap_or_else(|e| Err(e.to_string()));
                    match at {
                        Ok((x, y)) => {
                            eprintln!("devtools: {cmd} {name:?} at {x} {y}");
                            resolved = format!("{x} {y}");
                            (match cmd { "rrow" => "rclick", "hoverrow" => "move", _ => "click" }, resolved.as_str())
                        }
                        Err(e) => {
                            eprintln!("devtools: {cmd}: {e}");
                            std::process::exit(3);
                        }
                    }
                }
                "clicktext" | "rclicktext" | "mclicktext" | "droptext" => {
                    let mut needle = rest.trim().to_string();
                    if cmd == "droptext" {
                        let (paths, words) = rest.trim().split_once(' ').unwrap_or_default();
                        *FILE_DRAG.lock().unwrap() = Some(paths.split('|').map(std::path::PathBuf::from).collect());
                        needle = words.to_string();
                    }
                    let at = handle.update(cx, |root, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        ws.read(cx).editor.as_ref()?.read(cx).text_probe(&needle, cx)
                    }).ok().flatten();
                    match at {
                        Some(b) => {
                            // (files go under the line: let go of on its lower half)
                            let (x, y) = (f32::from(b.center().x).round(), if cmd == "droptext" { f32::from(b.bottom()) - 3. } else { f32::from(b.center().y).round() });
                            eprintln!("devtools: {cmd} {needle:?} at {x} {y}");
                            resolved = format!("{x} {y}");
                            (match cmd { "droptext" => "filedrop", "rclicktext" => "rclick", "mclicktext" => "mclick", _ => "click" }, resolved.as_str())
                        }
                        None => { eprintln!("devtools: {cmd}: no {needle:?} in the open page"); std::process::exit(3); }
                    }
                }
                "pin" => {
                    let _ = handle.update(cx, |root, _, cx| if let Ok(ws) = crate::app::ws_in(&root, cx) { ws.update(cx, |w, cx| { let t = w.tabs.front(); w.toggle_tab_pin(t, cx); }) });
                    continue
                }
                "tabbar" => {
                    let want = rest.split_whitespace().collect::<Vec<_>>().join(" ");
                    let have = handle.update(cx, |root, _, cx| crate::app::ws_in(&root, cx).ok().map(|ws| ws.read(cx).tabbar_probe())).ok().flatten().unwrap_or_default();
                    if have == want { eprintln!("devtools: tabbar {have}"); continue }
                    eprintln!("devtools: tabbar: wanted {want:?}, shown {have:?}");
                    std::process::exit(3);
                }
                // `bounds <name>`: logs where a tracked control is drawn in a fresh frame,
                // `devtools: bounds "<name>" <x> <y> <w> <h>` (points), for a script to compare.
                "bounds" => {
                    let name = rest.trim().to_string();
                    let b = handle.update(cx, |_, window, cx| {
                        rows_begin(window);
                        window.refresh();
                        window.draw(cx).clear(cx);
                        probed_anchor(window, &name)
                    }).ok().flatten();
                    match b {
                        Some(b) => eprintln!("devtools: bounds {name:?} {} {} {} {}", f32::from(b.left()), f32::from(b.top()), f32::from(b.size.width), f32::from(b.size.height)),
                        None => eprintln!("devtools: bounds {name:?} none"),
                    }
                    continue
                }
                // `downat` / `dragat` / `upat` / `moveat` / `clickat` / `rclickat <name> [fx fy]`: press,
                // drag, release, move, click or right-click at a point of a tracked control or sidebar row, `fx fy` of its width and height
                // from its top-left (default its middle). Not there: stop, as `anchor` does.
                "downat" | "dragat" | "upat" | "moveat" | "clickat" | "dclickat" | "rclickat" => {
                    let words: Vec<&str> = rest.split_whitespace().collect();
                    let frac = (words.len() >= 3).then(|| (words[words.len() - 2].parse::<f32>().ok(), words[words.len() - 1].parse::<f32>().ok())).and_then(|(x, y)| x.zip(y));
                    let name = if frac.is_some() { words[..words.len() - 2].join(" ") } else { words.join(" ") };
                    let (fx, fy) = frac.unwrap_or((0.5, 0.5));
                    let at = handle.update(cx, |root, window, cx| {
                        rows_begin(window);
                        window.refresh();
                        window.draw(cx).clear(cx);
                        let ws = crate::app::ws_in(&root, cx).map_err(|_| "no workspace window".to_string())?;
                        let b = ws.read(cx).folder_page.read(cx).anchor(&name).or_else(|| probed_anchor(window, &name)).map_or_else(|| row_bounds(window, &name), Ok)?;
                        Ok((f32::from(b.left() + b.size.width * fx).round(), f32::from(b.top() + b.size.height * fy).round()))
                    }).unwrap_or_else(|e| Err(e.to_string()));
                    match at {
                        Ok((x, y)) => {
                            eprintln!("devtools: {cmd} {name:?} at {x} {y}");
                            resolved = format!("{x} {y}");
                            (match cmd { "downat" => "down", "dragat" => "dragto", "upat" => "up", "clickat" => "click", "dclickat" => "dclick", "rclickat" => "rclick", _ => "move" }, resolved.as_str())
                        }
                        Err(e) => { eprintln!("devtools: {cmd}: {e}"); std::process::exit(3); }
                    }
                }
                "origin" => {
                    let at = match rest.trim() {
                        "window" => Ok((0., 0.)),
                        "board" => handle.update(cx, |root, window, cx| {
                            if window.needs_draw() { window.draw(cx).clear(cx); }
                            let ws = crate::app::ws_in(&root, cx).map_err(|_| "no workspace window".to_string())?;
                            let b = ws.read(cx).editor.as_ref().and_then(|e| e.read(cx).board_view()).ok_or("no board open")?.read(cx).bounds.get();
                            Ok((f32::from(b.origin.x).round(), f32::from(b.origin.y).round()))
                        }).unwrap_or_else(|e| Err(e.to_string())),
                        o => Err(format!("unknown origin {o:?}")),
                    };
                    match at {
                        Ok(o) => { eprintln!("devtools: origin {} at {} {}", rest.trim(), o.0, o.1); *ORIGIN.lock().unwrap() = o; continue }
                        Err(e) => { eprintln!("devtools: origin: {e}"); std::process::exit(3); }
                    }
                }
                // `window <n>`: play in that window from here on; `windows <n>`: that many are open.
                "window" | "windows" => {
                    let all = match MAIN.with(|c| c.get()) { Some(main) => script_windows(main, cx), None => vec![] };
                    let n: usize = rest.trim().parse().unwrap_or(usize::MAX);
                    if cmd == "windows" && all.len() == n { eprintln!("devtools: windows {n}"); continue }
                    if cmd == "window" && let Some(w) = all.get(n) {
                        CURRENT.with(|c| c.set(Some(*w)));
                        // Let it draw once before the steps that follow.
                        let _ = w.0.update(cx, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); });
                        eprintln!("devtools: window {n}");
                        continue
                    }
                    eprintln!("devtools: {cmd}: wanted {}, {} open", rest.trim(), all.len());
                    std::process::exit(3);
                }
                // `url <quietmd://…>`: a link handed over as the system hands one (`quiet open`);
                // logs the block selected afterwards, if any.
                "url" => {
                    // `url @file`: the link another process wrote there meanwhile.
                    let link = match rest.trim().strip_prefix('@') { Some(f) => std::fs::read_to_string(f).unwrap_or_default().trim().to_string(), None => rest.trim().to_string() };
                    let picked = handle.update(cx, |root, window, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        ws.update(cx, |w, cx| {
                            w.open_link(&link, window, cx);
                            let ed = w.editor.as_ref()?.read(cx);
                            let id = *ed.core.block_sel_ids().first()?;
                            fdl_core::block_ref::items(&ed.core.doc).into_iter().find(|it| it.block.id == id).map(|it| fdl_core::block_ref::text_of(it.block))
                        })
                    }).ok().flatten();
                    eprintln!("devtools: url selected {picked:?}");
                    continue
                }
                // `aside <quietmd://…>`: a link shown as an agent's `quiet open` shows one (`show_aside`, even
                // though this is a script; run with FDL_NOPARK); `probe` then reads its state.
                "aside" => {
                    let link = rest.trim().to_string();
                    let _ = handle.update(cx, |root, window, cx| {
                        if let Ok(ws) = crate::app::ws_in(&root, cx) { ws.update(cx, |w, cx| w.open_link(&link, window, cx)) }
                        crate::show_aside::present(window, crate::show_aside::On::from_pref(&crate::prefs::prefs().agent_open_on), cx);
                    });
                    continue
                }
                // `probe`: the window's state after `aside` (`show_aside::probe`), as `devtools: probe front=… key=…`.
                "probe" => {
                    #[cfg(target_os = "macos")]
                    { let state = handle.update(cx, |_, window, _| crate::show_aside::probe(window)).unwrap_or_default(); eprintln!("devtools: probe {state}") }
                    continue
                }
                // `openfile <path>`: a file handed over as the Finder's Open With hands one (`on_open_urls`);
                // a moment later it is open (`Incoming::deliver`).
                "openfile" => {
                    let path = std::path::absolute(rest.trim()).unwrap_or_else(|_| rest.trim().into());
                    crate::local_files::hand_over(vec![format!("file://{}", path.display())]);
                    eprintln!("devtools: openfile {}", path.display());
                    continue
                }
                // `tabs <n>`: the window has that many tabs (logged with whether the page's text has
                // the keyboard); else stop as `windows` does.
                "tabs" => {
                    let n: usize = rest.trim().parse().unwrap_or(usize::MAX);
                    let (have, typing) = handle.update(cx, |root, window, cx| crate::app::ws_in(&root, cx).ok().map(|ws| {
                        let w = ws.read(cx);
                        (w.tabs.count(), w.editor.as_ref().is_some_and(|e| e.read(cx).focus.is_focused(window)))
                    })).ok().flatten().unwrap_or((0, false));
                    if have == n { eprintln!("devtools: tabs {n}, typing {typing}"); continue }
                    eprintln!("devtools: tabs: wanted {n}, {have} open");
                    std::process::exit(3);
                }
                // `showing <title>`: the document (or folder page) in front has that title; else stop as `row` does.
                "showing" => {
                    let want = rest.trim();
                    let shown = handle.update(cx, |root, _, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        let w = ws.read(cx);
                        let id = match w.view { crate::shell::View::Doc => w.current.as_deref()?, crate::shell::View::Folder => w.folder_current.as_deref()?, _ => return None };
                        w.entries.iter().find(|e| e.id == id).map(|e| e.title.trim().to_string())
                    }).ok().flatten();
                    if shown.as_deref() == Some(want) { eprintln!("devtools: showing {want:?}"); continue }
                    eprintln!("devtools: showing: wanted {want:?}, in front: {shown:?}");
                    std::process::exit(3);
                }
                // `frame`: logs the window's size and its sidebar (`frame <w> <h> sidebar <open> <width>`).
                "frame" => {
                    let at = handle.update(cx, |root, window, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        let w = ws.read(cx);
                        let s = window.window_bounds().get_bounds().size;
                        Some(format!("{} {} sidebar {} {}", f32::from(s.width).round(), f32::from(s.height).round(), w.sidebar_open, w.sidebar_w(window).round()))
                    }).ok().flatten();
                    eprintln!("devtools: frame {}", at.as_deref().unwrap_or("none"));
                    continue
                }
                // `caret`: logs where the caret's line sits on the page (`caret <y> of <height>`).
                // `sel`: logs the caret's unit, offset, place and goal column (`sel <label> unit …`).
                "sel" => {
                    let at = handle.update(cx, |root, _, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        Some(ws.read(cx).editor.as_ref()?.read(cx).sel_probe())
                    }).ok().flatten();
                    eprintln!("devtools: sel {} {}", rest.trim(), at.unwrap_or_else(|| "none".into()));
                    continue
                }
                // `spot <label>`: logs what the window shows and where (src/restore.rs): `spot <label> view
                // <view> page <title> open [<folder titles>] scroll <top> caret <anchor/head stops and offsets>`.
                "spot" => {
                    let at = handle.update(cx, |root, _, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        let w = ws.read(cx);
                        let title = |id: &str| w.entries.iter().find(|e| e.id == id).map_or_else(|| id.to_string(), |e| e.title.to_string());
                        let page = match w.view { crate::shell::View::Folder => w.folder_current.as_deref().map(title), _ => w.current.as_deref().map(title) };
                        let mut open: Vec<String> = w.sidebar.read(cx).expanded.iter().map(|id| title(id)).collect();
                        open.sort();
                        let ed = w.editor.as_ref().map(|e| e.read(cx));
                        Some(format!("view {:?} page {:?} open {open:?} scroll {:?} caret {:?}", w.view, page.unwrap_or_default(), ed.and_then(|e| e.scroll_top()), ed.and_then(|e| e.caret_place())))
                    }).ok().flatten();
                    eprintln!("devtools: spot {} {}", rest.trim(), at.unwrap_or_else(|| "none".into()));
                    continue
                }
                // `die`: ends the app at once, without 退出's hooks, as a crash or a kill does.
                "die" => { eprintln!("devtools: die"); std::process::exit(0) }
                // `native-cursors`: has the platform make its cursor for every style (GPUI's debug state
                // matches each against the current one) and logs `native-cursors ok`; a cursor the
                // system throws on ends the run instead (#688, tools/harness/board_open_hover.py).
                "native-cursors" => {
                    let s = cx.update(|cx| cx.debug_state());
                    eprintln!("devtools: native-cursors ok {}", s["platform"]["current_cursor_style"]);
                    continue
                }
                // `pointer <x> <y>`: logs the pointer the window asks for there (`pointer <x> <y> <style>`).
                // `pointers <name> [step]`: the pointer at every `step` points (default 4) as a grid in
                // `<FDL_SHOTS>/<name>.pointers`, a letter a point (`.` arrow, `h` hand, `i` I-beam, `g` grab,
                // `G` grabbing, `r` resize, `x` other), for tools/harness/pointer_cursors.py.
                "pointer" | "pointers" => {
                    let code = |c: Option<CursorStyle>| match c {
                        None | Some(CursorStyle::Arrow) => '.', Some(CursorStyle::PointingHand) => 'h', Some(CursorStyle::IBeam | CursorStyle::IBeamCursorForVerticalLayout) => 'i',
                        Some(CursorStyle::OpenHand) => 'g', Some(CursorStyle::ClosedHand) => 'G', Some(c) if format!("{c:?}").starts_with("Resize") => 'r', _ => 'x',
                    };
                    let mut it = rest.split_whitespace();
                    if cmd == "pointer" {
                        let n: Vec<f32> = it.filter_map(|v| v.parse().ok()).collect();
                        if n.len() < 2 { continue }
                        let (ox, oy) = *ORIGIN.lock().unwrap();
                        let c = handle.update(cx, |_, window, _| window.cursor_style_at(point(px(n[0] + ox), px(n[1] + oy)))).ok().flatten();
                        eprintln!("devtools: pointer {} {} {}", n[0], n[1], c.map_or("Arrow".to_string(), |c| format!("{c:?}")));
                        continue
                    }
                    let name = it.next().unwrap_or("pointers").to_string();
                    let step = it.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(4.).max(1.);
                    let grid = handle.update(cx, |_, window, _| {
                        let s = window.viewport_size();
                        let (w, h) = ((f32::from(s.width) / step) as usize, (f32::from(s.height) / step) as usize);
                        let mut out = format!("{step} {w} {h}\n");
                        for r in 0..h {
                            for c in 0..w { out.push(code(window.cursor_style_at(point(px((c as f32 + 0.5) * step), px((r as f32 + 0.5) * step))))); }
                            out.push('\n');
                        }
                        out
                    }).unwrap_or_default();
                    let path = format!("{}/{name}.pointers", std::env::var("FDL_SHOTS").unwrap_or_else(|_| "/tmp".into()));
                    match std::fs::write(&path, grid) { Ok(()) => eprintln!("devtools: saved {path}"), Err(e) => eprintln!("devtools: pointers failed: {e}") }
                    continue
                }
                "selection" => {
                    let selected = handle.update(cx, |root, _, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        Some(ws.read(cx).editor.as_ref()?.read(cx).core.selected_text())
                    }).ok().flatten();
                    let result = selected.ok_or_else(|| std::io::Error::other("no document editor"))
                        .and_then(|text| std::fs::write(rest.trim(), text));
                    if let Err(e) = result {
                        eprintln!("devtools: selection: {e}");
                        std::process::exit(3);
                    }
                    continue
                }
                // `hostrows <title>|<row>|<row>…`: the sidebar's host section (`sidebar_tree::host_rows`), as an
                // app embedding Quiet sets it; a click on a row logs `devtools: host open <row>`. Bare: none.
                "hostrows" => {
                    use crate::sidebar_tree::host_rows::{HostRow, HostSection, set};
                    let mut parts = rest.trim().split('|').map(str::trim).filter(|p| !p.is_empty());
                    let section = parts.next().map(|title| HostSection {
                        title: title.to_string(),
                        rows: parts.map(|t| HostRow { id: t.to_lowercase(), title: t.to_string(), icon: "doc" }).collect(),
                        open: std::rc::Rc::new(|id, _, _| eprintln!("devtools: host open {id}")),
                    });
                    cx.update(|cx| { set(section, cx); });
                    continue
                }
                // `listed`: waits up to 10 minutes for the library's listing (a first read of a big
                // library on Windows), so that what follows finds the parse cache written.
                "listed" => {
                    let end = Instant::now() + Duration::from_secs(600);
                    while Instant::now() < end && !LISTED.load(std::sync::atomic::Ordering::Relaxed) {
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                    }
                    continue
                }
                // `update`: 检查更新 at once, waits up to a minute for the package to be staged, logs
                // `update-restart epoch-ms <ms>` and restarts into it as the 重启 button does
                // (tools/perf/update_restart.py times what follows from outside).
                "update" => {
                    cx.update(|cx| if matches!(crate::update::state(cx), crate::update::State::Idle | crate::update::State::Failed(_)) { crate::update::check(true, cx) });
                    let end = Instant::now() + Duration::from_secs(60);
                    while Instant::now() < end && !cx.update(|cx| matches!(crate::update::state(cx), crate::update::State::Ready(..))) {
                        cx.background_executor().timer(Duration::from_millis(20)).await;
                    }
                    emit(format!("devtools: update-restart epoch-ms {:.1}", epoch_ms()));
                    cx.update(crate::update::install);
                    continue
                }
                // `trace <ms> <label> [<lines> <count> <gap ms>]`: draws a frame every 8 ms for that
                // long, as a 120 Hz display asks while something moves, running what waits for the
                // next frame first (a mouse wheel's glide), and logs where the page in front is
                // scrolled after each: `trace <label> <ms since start> <y>`, the settings page's or the
                // document's offset. With the numbers, `count` notches of `lines` (as `notch`, at the
                // window's middle) go in from the start, `gap` ms apart.
                "trace" => {
                    let mut it = rest.split_whitespace();
                    let ms: u64 = it.next().and_then(|v| v.parse().ok()).unwrap_or(300);
                    let label = it.next().unwrap_or("").to_string();
                    let n: Vec<f32> = it.filter_map(|v| v.parse().ok()).collect();
                    let (lines, count, gap) = (n.first().copied().unwrap_or(0.), n.get(1).copied().unwrap_or(0.) as u32, n.get(2).copied().unwrap_or(50.));
                    let start = Instant::now();
                    let end = start + Duration::from_millis(ms);
                    let mut sent = 0;
                    loop {
                        if sent < count && start.elapsed().as_secs_f32() * 1e3 >= sent as f32 * gap {
                            sent += 1;
                            let _ = handle.update(cx, |_, window, cx| {
                                let s = window.viewport_size();
                                let event = ScrollEvent { position: point(s.width / 2., s.height / 2.), delta: ScrollDelta::Lines(point(0., -lines)), modifiers: held(), ..Default::default() };
                                window.dispatch_event(PlatformInput::Scroll(event), cx);
                            });
                        }
                        if Instant::now() >= end { break }
                        cx.background_executor().timer(Duration::from_millis(8)).await;
                        let y = handle.update(cx, |root, window, cx| {
                            window.run_next_frame_callbacks(cx);
                            if window.needs_draw() { window.draw(cx).clear(cx); }
                            let ws = crate::app::ws_in(&root, cx).ok()?;
                            let w = ws.read(cx);
                            Some(if w.view == crate::shell::View::Settings { -f32::from(w.settings.read(cx).settings_scroll.offset().y) }
                                 else { f32::from(w.editor.as_ref()?.read(cx).list.scroll_px_offset_for_scrollbar().y).abs() })
                        }).ok().flatten();
                        eprintln!("devtools: trace {label} {:.1} {}", start.elapsed().as_secs_f64() * 1e3, y.map_or("none".into(), |y| format!("{y:.1}")));
                    }
                    continue
                }
                "caret" => {
                    let at = handle.update(cx, |root, _, cx| {
                        let ws = crate::app::ws_in(&root, cx).ok()?;
                        ws.read(cx).editor.as_ref()?.read(cx).caret_probe()
                    }).ok().flatten();
                    match at { Some((y, h, top)) => eprintln!("devtools: caret {y:.1} of {h:.1} at {top:.1}"), None => eprintln!("devtools: caret none") }
                    continue
                }
                _ => { resolved = shifted(cmd, rest); (cmd, resolved.as_str()) }
            };
            if cmd == "wait" {
                // Draw invalidated frames ourselves: the display link stops
                // while the screen is locked, and nothing would render.
                let end = Instant::now() + Duration::from_millis(rest.trim().parse().unwrap_or(100));
                // `FDL_CLOCK`: the springs' clock moves only here, a frame at a time (`motion::tick`),
                // so `wait 90` is the same 11 frames in every run; the time between them is real, for
                // whatever else is due.
                if crate::design::motion::fixed() {
                    let ms: u64 = rest.trim().parse().unwrap_or(100);
                    // A frame at the time the step before it left off first: whether the display link
                    // drew one since (a hover's first step, its spring's whole gap since it last moved)
                    // is the machine's to say; drawn here too, a second sees no time pass.
                    let _ = handle.update(cx, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); });
                    for _ in 0..(ms * 120).div_ceil(1000) {
                        cx.background_executor().timer(crate::design::motion::FRAME).await;
                        crate::design::motion::tick();
                        let _ = handle.update(cx, |_, window, cx| { window.refresh(); window.draw(cx).clear(cx); });
                    }
                    flush_frames();
                    continue;
                }
                // `FDL_ANIMATE`: a frame every 16ms, as the display link would
                // draw them for animations, recorded as drawn. Timers can't
                // keep that pace with the display asleep, so the main thread
                // waits between frames itself.
                if std::env::var_os("FDL_ANIMATE").is_some() {
                    let _ = handle.update(cx, |_, window, cx| {
                        while Instant::now() < end {
                            let t = Instant::now();
                            window.refresh();
                            window.draw(cx).clear(cx);
                            RECORDING.with(|r| {
                                if let Some((start, tx)) = &*r.borrow()
                                    && let Ok((w, h, px)) = frame(window, cx)
                                {
                                    let _ = tx.send((start.elapsed().as_secs_f64(), w, h, px));
                                }
                            });
                            // Spinning: a sleep, too, oversleeps several times over.
                            while t.elapsed() < Duration::from_millis(16) && Instant::now() < end {
                                std::thread::yield_now();
                            }
                        }
                    });
                    continue;
                }
                // `FDL_FRAMES`: a frame every 8 ms as a 120 Hz display link would ask while something
                // animates, the main thread free in between for whatever else is due (unlike
                // `FDL_ANIMATE`, which holds it), so the frame log shows what lands among the frames.
                let pace = frames_on();
                while Instant::now() < end {
                    cx.background_executor().timer(Duration::from_millis(if pace { 8 } else { 16 }).min(end - Instant::now())).await;
                    let _ = handle.update(cx, |_, window, cx| {
                        if pace { window.refresh(); }
                        if window.needs_draw() {
                            let t = Instant::now();
                            window.draw(cx).clear(cx);
                            if pace { frame_log(format!("devtools: whole-draw {:.4} {:.2}", since_launch(t), t.elapsed().as_secs_f64() * 1e3)); }
                        }
                    });
                }
                flush_frames();
                continue;
            }
            // `burst name n`: n captures ~8ms apart, to catch transient frames.
            if cmd == "burst" {
                let (name, n) = rest.trim().split_once(' ').unwrap_or((rest.trim(), "10"));
                let dir = std::env::var("FDL_SHOTS").unwrap_or_else(|_| "/tmp".into());
                for i in 0..n.trim().parse().unwrap_or(10) {
                    let path = format!("{dir}/{name}-{i:02}.png");
                    let _ = handle.update(cx, |_, window, cx| capture(window, cx, &path));
                    cx.background_executor().timer(Duration::from_millis(8)).await;
                }
                continue;
            }
            if cmd == "bench" {
                let (n, step) = rest.trim().split_once(' ').unwrap_or((rest.trim(), "noop"));
                let scmd = step.split(' ').next().unwrap_or(step);
                let mut samples = vec![];
                let mut cpu = vec![];
                // `a ; b`: the slowest of a step's parts (each key draws its own frame)
                let mut part_cpu = vec![];
                for _ in 0..n.parse().unwrap_or(20) {
                    // the step, then (its effects and observers through, as
                    // after a real event) the frame
                    let t0 = Instant::now();
                    let c0 = thread_cpu_ms();
                    let _ = handle.update(cx, |root, window, cx| {
                        BENCHING.store(true, std::sync::atomic::Ordering::Relaxed);
                        // `switch`: the next document of the folder the one in front is in (a document switch).
                        if scmd == "switch" && let Ok(ws) = crate::app::ws_in(&root, cx) {
                            ws.update(cx, |w, cx| {
                                let Some(cur) = w.current.clone() else { return };
                                let parent = w.entries.iter().find(|e| e.id == cur).and_then(|e| e.meta.parent.clone());
                                let docs: Vec<String> = w.entries.iter().filter(|e| e.meta.parent == parent && e.meta.folder.is_none() && e.meta.kind.is_doc()).map(|e| e.id.clone()).collect();
                                let at = docs.iter().position(|d| *d == cur).map_or(0, |i| (i + 1) % docs.len());
                                if let Some(next) = docs.get(at).cloned() { w.open(&next, window, cx); }
                            });
                        } else {
                            // `a ; b`: several steps timed as one (a selection, then the key that acts on it)
                            let mut worst = 0f64;
                            for part in step.split(" ; ") {
                                let (c, r) = part.trim().split_once(' ').unwrap_or((part.trim(), ""));
                                let c1 = thread_cpu_ms();
                                run(c, r, window, cx);
                                worst = worst.max(thread_cpu_ms() - c1);
                            }
                            part_cpu.push(worst);
                        }
                        BENCHING.store(false, std::sync::atomic::Ordering::Relaxed);
                    });
                    let t1 = Instant::now();
                    cpu.push(thread_cpu_ms() - c0);
                    let _ = handle.update(cx, |_, window, cx| {
                        RENDER_NS.store(0, std::sync::atomic::Ordering::Relaxed);
                        window.draw(cx).clear(cx);
                        let render = RENDER_NS.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6;
                        samples.push(((t1 - t0).as_secs_f64() * 1e3, t1.elapsed().as_secs_f64() * 1e3, render));
                    });
                    cx.background_executor().timer(Duration::from_millis(10)).await;
                }
                let stat = |f: fn(&(f64, f64, f64)) -> f64| {
                    let mut v: Vec<f64> = samples.iter().map(f).collect();
                    v.sort_by(f64::total_cmp);
                    let at = |q: f64| v.get(((v.len() as f64 - 1.) * q).round() as usize).copied().unwrap_or(0.);
                    format!("p50 {:.2} p95 {:.2} max {:.2}", at(0.5), at(0.95), at(1.))
                };
                let mean = samples.iter().map(|s| s.1).sum::<f64>() / samples.len().max(1) as f64;
                let drops = samples.iter().filter(|s| s.1 > 1000. / 60.).count();
                let drops120 = samples.iter().filter(|s| s.1 > 1000. / 120.).count();
                cpu.sort_by(f64::total_cmp);
                let cq = |q: f64| cpu.get(((cpu.len() as f64 - 1.) * q).round() as usize).copied().unwrap_or(0.);
                part_cpu.sort_by(f64::total_cmp);
                let parts = if step.contains(" ; ") {
                    let pq = |q: f64| part_cpu.get(((part_cpu.len() as f64 - 1.) * q).round() as usize).copied().unwrap_or(0.);
                    format!("; its slowest part's [p50 {:.2} p95 {:.2} max {:.2}] ms", pq(0.5), pq(0.95), pq(1.))
                } else { String::new() };
                eprintln!(
                    "bench {step:?} x{}: frame mean {mean:.2} drops {drops} over 8.3 {drops120}: step [{}] frame [{}] editor render [{}] ms; the step's main-thread cpu [p50 {:.2} p95 {:.2} max {:.2}] ms{parts}",
                    samples.len(),
                    stat(|s| s.0),
                    stat(|s| s.1),
                    stat(|s| s.2),
                    cq(0.5), cq(0.95), cq(1.)
                );
                flush_frames();
                continue;
            }
            if frames_on() && matches!(cmd, "click" | "dclick" | "key") { *STEP.lock().unwrap() = Some((format!("{cmd} {}", rest.trim()), Instant::now())); }
            let quit = cmd == "quit";
            if cmd == "record" || (quit && recording.is_some()) {
                if let Some(stop) = recording.take() {
                    stop.set(true);
                    RECORDING.with(|r| *r.borrow_mut() = None);
                    *CURSOR_LOG.lock().unwrap() = None;
                    // Lets the writer drain and ffmpeg finish the file.
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                }
                if cmd == "record" && rest.trim() != "stop" {
                    recording = Some(start_recording(handle, rest.trim(), cx));
                }
                if !quit {
                    continue;
                }
            }
            if cmd == "caption" {
                let (x, y) = *POINTER.lock().unwrap();
                log_pointer(x, y, &format!("caption {}", rest.trim()));
                continue;
            }
            #[cfg(target_os = "macos")]
            if cmd == "glide" {
                let n = nums(rest);
                if n.len() >= 3 {
                    let (x0, y0) = *POINTER.lock().unwrap();
                    let steps = (n[2] / 16.).max(1.) as usize;
                    for i in 1..=steps {
                        let t = ease(i as f32 / steps as f32);
                        let (x, y) = (x0 + (n[0] - x0) * t, y0 + (n[1] - y0) * t);
                        native::send(ns_view, native::MOVED, x, y, 0);
                        log_pointer(x, y, "move");
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                continue;
            }
            if cmd == "scroll" {
                let n = nums(rest);
                if n.len() >= 4 {
                    let steps = (n[3] / 16.).max(1.) as usize;
                    let mut done = 0.;
                    for i in 1..=steps {
                        let to = n[2] * ease(i as f32 / steps as f32);
                        let event = ScrollEvent {
                            position: point(px(n[0]), px(n[1])),
                            // Positive dy scrolls the content up (reading on).
                            delta: ScrollDelta::Pixels(point(px(0.), px(done - to))),
                            ..Default::default()
                        };
                        done = to;
                        let _ = handle.update(cx, |_, window, cx| {
                            window.dispatch_event(PlatformInput::Scroll(event), cx);
                        });
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                }
                continue;
            }
            #[cfg(target_os = "macos")]
            if cmd == "activate" {
                native::activate(ns_view);
                cx.background_executor().timer(Duration::from_millis(300)).await;
                continue;
            }
            #[cfg(target_os = "macos")]
            if cmd == "nkey" {
                if let Ok(key) = crate::shortcuts::parse_key(rest.trim()) { native::key(ns_view, key) }
                cx.background_executor().timer(Duration::from_millis(120)).await;
                continue;
            }
            #[cfg(target_os = "macos")]
            if cmd == "mark" || cmd == "commit" {
                // A frame first, as one always comes between a click and a
                // person's typing: a click that opens a text field (the
                // board's text tool) gets its input handler when that paints,
                // and text sent before it went nowhere.
                let _ = handle.update(cx, |_, window, cx| {
                    if window.needs_draw() {
                        window.draw(cx).clear(cx);
                    }
                });
                native::ime(ns_view, cmd == "commit", rest);
                cx.background_executor().timer(Duration::from_millis(120)).await;
                continue;
            }
            if cmd == "check-export-safety" {
                cx.update(|cx| {
                    let handle = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)).unwrap();
                    handle.update(cx, |ws, window, cx| ws.check_export_safety(window, cx)).unwrap();
                });
                continue;
            }
            // `filedrag x y a|b`, `filedrop x y`, `fileleave`: files dragged in from the Finder.
            if matches!(cmd, "filedrag" | "filedrop" | "fileleave") {
                let mut it = rest.trim().splitn(3, ' ');
                let x: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.);
                let y: f32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0.);
                let at = point(px(x), px(y));
                if cmd == "filedrag" {
                    let paths: Vec<std::path::PathBuf> = it.next().unwrap_or("").split('|').filter(|p| !p.is_empty()).map(std::path::PathBuf::from).collect();
                    *FILE_DRAG.lock().unwrap() = Some(paths);
                }
                let paths = if cmd == "fileleave" { FILE_DRAG.lock().unwrap().take(); None } else { FILE_DRAG.lock().unwrap().clone() };
                let drop = cmd == "filedrop";
                cx.update(|cx| {
                    let handle = cx.windows().into_iter().find_map(|w| crate::app::Win::of(w, cx)).unwrap();
                    // an open 画板 takes the drop itself (its canvas `on_drop`)
                    let board = handle.update(cx, |ws, _, cx| ws.editor.as_ref().and_then(|e| e.read(cx).board_view())).ok().flatten();
                    if let (Some(b), Some(p), true) = (board.as_ref(), paths.as_ref(), drop) {
                        FILE_DRAG.lock().unwrap().take();
                        let p = p.clone();
                        handle.update(cx, |_, window, cx| b.update(cx, |me, cx| { me.pointer = at; crate::board::tools::image::drop_files(me, p, window, cx) })).unwrap();
                        return;
                    }
                    // An open page (not a folder page) takes it as the editor's drop target does.
                    let page = handle.update(cx, |ws, _, _| (!matches!(ws.view, crate::shell::View::Default | crate::shell::View::Folder)).then(|| ws.editor.clone()).flatten()).ok().flatten();
                    if let (Some(ed), Some(p)) = (page, paths.as_ref()) {
                        let p = p.clone();
                        handle.update(cx, |_, window, cx| ed.update(cx, |e, cx| {
                            e.file_drag_over(at, &p, true, cx);
                            if drop { FILE_DRAG.lock().unwrap().take(); e.drop_file_paths(&p, window, cx); }
                        })).unwrap();
                        return;
                    }
                    handle.update(cx, |ws, window, cx| match paths {
                        // Over the sidebar the tree takes it; otherwise the page.
                        Some(p) if drop => { FILE_DRAG.lock().unwrap().take(); if ws.sidebar_drop_at(at, cx) { ws.sidebar_files_dropped(p, cx); } else { ws.file_drag_at(at, p.clone(), cx); ws.file_drop_paths(p, window, cx); } }
                        Some(p) => { if !ws.sidebar_drop_at(at, cx) { ws.file_drag_at(at, p, cx); } }
                        None => cx.notify(),
                    }).unwrap();
                });
                continue;
            }
            if cmd == "mods" {
                let flag = |w: &str| match w { "shift" => 1u64 << 17, "ctrl" => 1 << 18, "alt" => 1 << 19, "cmd" => 1 << 20, _ => 0 };
                MODS.store(rest.split_whitespace().map(flag).fold(0, |a, b| a | b), std::sync::atomic::Ordering::Relaxed);
                continue;
            }
            if cmd == "check-priority" {
                let ws = cx.update(|cx| crate::app::Win::of(handle, cx)).unwrap();
                ws.update(cx, |ws, window, cx| priority::step(rest, ws, window, cx)).unwrap();
                continue;
            }
            // `board-focus`: the open board's tool, popup, dialogs and where the keys are (for keyboard checks)
            if cmd == "board-focus" {
                let ws = cx.update(|cx| crate::app::Win::of(handle, cx)).unwrap();
                ws.update(cx, |ws, window, cx| {
                    if window.needs_draw() { window.draw(cx).clear(cx); }
                    match ws.editor.as_ref().and_then(|e| e.read(cx).board_view()) {
                        Some(b) => eprintln!("devtools: board-focus {}", crate::board::chrome::devtools_state(&b, window, cx)),
                        None => eprintln!("devtools: board-focus none"),
                    }
                }).unwrap();
                continue;
            }
            if cmd == "check-board-reload" {
                let ws = cx.update(|cx| crate::app::Win::of(handle, cx)).unwrap();
                ws.update(cx, |ws, window, cx| board_reload::step(rest, ws, window, cx)).unwrap();
                continue;
            }
            if cmd == "board-state" {
                let ws = cx.update(|cx| crate::app::Win::of(handle, cx)).unwrap();
                ws.update(cx, |ws, _, cx| board_state::step(rest.trim(), ws, cx)).unwrap();
                continue;
            }
            if cmd == "check-save-safety" {
                crate::app::check_save_safety(rest.trim(), cx).await;
                continue;
            }
            #[cfg(target_os = "macos")]
            let handled = mouse_step(ns_view, cmd, &nums(rest));
            #[cfg(not(target_os = "macos"))]
            let handled = false;
            if !handled {
                let _ = handle.update(cx, |_, window, cx| run(cmd, rest, window, cx));
            }
            if quit {
                cx.update(|cx| cx.quit());
                return;
            }
            // Let the frame settle before the next step.
            cx.background_executor().timer(Duration::from_millis(120)).await;
        }
        // A script that ends without `quit` quits anyway, so no scripted
        // window is left behind; `FDL_KEEP_OPEN` keeps it to look at.
        if std::env::var_os("FDL_KEEP_OPEN").is_none() {
            if let Some(stop) = recording.take() {
                stop.set(true);
                RECORDING.with(|r| *r.borrow_mut() = None);
                *CURSOR_LOG.lock().unwrap() = None;
                cx.background_executor().timer(Duration::from_millis(300)).await;
            }
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// The root's last child: paints after the rest of the window.
pub fn frame_probe() -> Option<AnyElement> {
    if !frames_on() { return None }
    Some(canvas(|_, _, _| {}, |_, _, _, _| FRAME.with(|f| {
        let (Some(t0), last) = f.get() else { return };
        let gap = last.map_or(0., |l| t0.duration_since(l).as_secs_f64() * 1e3);
        let instr = instructions().saturating_sub(FRAME_INSTR.with(|i| i.get())) as f64 / 1e6;
        // The first frame at once, with the wall clock, for timing a launch from outside.
        if FIRST_FRAME.swap(false, std::sync::atomic::Ordering::Relaxed) {
            emit(format!("devtools: first-frame epoch-ms {:.1} draw {:.2} exec epoch-ms {:.1}", epoch_ms(), t0.elapsed().as_secs_f64() * 1e3, exec_epoch_ms()));
        }
        if let Some((step, at)) = STEP.lock().unwrap().take() { frame_log(format!("devtools: step {step} to frame {:.2}", at.elapsed().as_secs_f64() * 1e3)); }
        frame_log(format!("devtools: frame-time {:.4} draw {:.2} gap {gap:.2} minstr {instr:.2}", since_launch(t0), t0.elapsed().as_secs_f64() * 1e3));
        f.set((None, Some(t0)));
    })).absolute().size_0().into_any_element())
}

/// Returns true when the step was a mouse step (handled natively).
#[cfg(target_os = "macos")]
fn mouse_step(view: usize, cmd: &str, n: &[f32]) -> bool {
    use native::*;
    if n.len() >= 2 && matches!(cmd, "move" | "click" | "dclick" | "rclick") {
        log_pointer(n[0], n[1], if cmd == "move" { "move" } else { "click" });
    }
    match cmd {
        "move" if n.len() >= 2 => send(view, MOVED, n[0], n[1], 0),
        "click" if n.len() >= 2 => {
            send(view, MOVED, n[0], n[1], 0);
            send(view, LEFT_DOWN, n[0], n[1], 1);
            send(view, LEFT_UP, n[0], n[1], 1);
        }
        "dclick" if n.len() >= 2 => {
            send(view, LEFT_DOWN, n[0], n[1], 1);
            send(view, LEFT_UP, n[0], n[1], 1);
            send(view, LEFT_DOWN, n[0], n[1], 2);
            send(view, LEFT_UP, n[0], n[1], 2);
        }
        "drag" if n.len() >= 4 => {
            send(view, MOVED, n[0], n[1], 0);
            send(view, LEFT_DOWN, n[0], n[1], 1);
            for i in 1..=8 {
                let t = i as f32 / 8.;
                send(view, LEFT_DRAGGED, n[0] + (n[2] - n[0]) * t, n[1] + (n[3] - n[1]) * t, 1);
            }
            send(view, LEFT_UP, n[2], n[3], 1);
        }
        // Step-by-step drags, so frames render (and shots land) mid-drag. An
        // optional third number is the click count ("down x y 2": a double
        // click's second press, with frames in between).
        "down" if n.len() >= 2 => {
            *DRAG_AT.lock().unwrap() = (n[0], n[1]);
            send(view, MOVED, n[0], n[1], 0);
            send(view, LEFT_DOWN, n[0], n[1], n.get(2).map_or(1, |c| *c as i64));
        }
        "dragto" if n.len() >= 2 => { *DRAG_AT.lock().unwrap() = (n[0], n[1]); send(view, LEFT_DRAGGED, n[0], n[1], 1) }
        // `dragby dx dy`: one drag step from the last `down` / `dragto` /
        // `dragby` point (so `bench 30 dragby 3 0` times a moving drag).
        "dragby" if n.len() >= 2 => {
            let (x, y) = { let mut d = DRAG_AT.lock().unwrap(); d.0 += n[0]; d.1 += n[1]; *d };
            send(view, LEFT_DRAGGED, x, y, 1)
        }
        // `place x y`: the window's top-left at screen point (x, y) of the main
        // display, floating (for desktop shots; see tools/harness/README.md).
        "place" if n.len() >= 2 => place_top_left(view, n[0] as f64, n[1] as f64),
        "up" if n.len() >= 2 => send(view, LEFT_UP, n[0], n[1], n.get(2).map_or(1, |c| *c as i64)),
        // the middle button (the wheel pressed): `mdown`, `mdragto`, `mup`
        "mdown" if n.len() >= 2 => { send(view, MOVED, n[0], n[1], 0); send(view, OTHER_DOWN, n[0], n[1], 1) }
        "mdragto" if n.len() >= 2 => send(view, OTHER_DRAGGED, n[0], n[1], 1),
        "mup" if n.len() >= 2 => send(view, OTHER_UP, n[0], n[1], 1),
        // the right button held down: `rdown`, `rdragto`, `rup`
        "rdown" if n.len() >= 2 => { send(view, MOVED, n[0], n[1], 0); send(view, RIGHT_DOWN, n[0], n[1], 1) }
        "rdragto" if n.len() >= 2 => send(view, RIGHT_DRAGGED, n[0], n[1], 1),
        "rup" if n.len() >= 2 => send(view, RIGHT_UP, n[0], n[1], 1),
        _ => return false,
    }
    true
}

fn run(cmd: &str, rest: &str, window: &mut Window, cx: &mut App) {
    match cmd {
        "move" | "dragto" | "dragby" if cfg!(not(target_os = "macos")) || BENCHING.load(std::sync::atomic::Ordering::Relaxed) => {
            let n = nums(rest);
            if n.len() >= 2 {
                let (x, y) = match cmd {
                    "move" => (n[0], n[1]),
                    "dragto" => { *DRAG_AT.lock().unwrap() = (n[0], n[1]); (n[0], n[1]) }
                    _ => { let mut d = DRAG_AT.lock().unwrap(); d.0 += n[0]; d.1 += n[1]; *d }
                };
                let pressed_button = (cmd != "move").then_some(MouseButton::Left);
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(y)), pressed_button, modifiers: Modifiers::default() }), cx);
            }
        }
        // dispatched as GPUI events where there is no native pointer to drive (a phone: a tap; Linux: a headless X server's)
        #[cfg(not(target_os = "macos"))]
        "click" | "down" | "up" => {
            let n = nums(rest);
            if n.len() >= 2 {
                let position = point(px(n[0]), px(n[1]));
                let modifiers = held();
                let button = MouseButton::Left;
                if cmd != "up" {
                    *DRAG_AT.lock().unwrap() = (n[0], n[1]);
                    window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                    window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }), cx);
                }
                if cmd != "down" {
                    window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }), cx);
                }
            }
        }
        // A finger: `tdown x y`, `tmove x y`, `tup x y`, raw touches through
        // GPUI's gesture recognizer as on iOS (a tap, a pan, a drag a handle claims).
        "tdown" | "tmove" | "tup" => {
            let n = nums(rest);
            if n.len() >= 2 {
                let phase = match cmd { "tdown" => TouchPhase::Started, "tmove" => TouchPhase::Moved, _ => TouchPhase::Ended };
                window.dispatch_event(PlatformInput::Touch(TouchEvent { id: TouchId(1), phase, position: point(px(n[0]), px(n[1])), predicted_position: None, force: None }), cx);
            }
        }
        // Synthesized right-button NSEvents report buttonNumber 0, so GPUI would
        // read them as left clicks; feed the right click to GPUI directly.
        "forget-uploads" => eprintln!("devtools: forgot {} uploads", crate::pictures::forget_uploads(window, cx)),
        "mclick" => {
            let n = nums(rest);
            if n.len() >= 2 {
                let position = point(px(n[0]), px(n[1]));
                let modifiers = Modifiers::default();
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Middle, position, modifiers, click_count: 1, first_mouse: false }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Middle, position, modifiers, click_count: 1 }), cx);
            }
        }
        "rclick" => {
            let n = nums(rest);
            if n.len() >= 2 {
                let position = point(px(n[0]), px(n[1]));
                let modifiers = Modifiers::default();
                window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Right, position, modifiers, click_count: 1, first_mouse: false }),
                    cx,
                );
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Right, position, modifiers, click_count: 1 }), cx);
            }
        }
        // `nav back` / `nav forward`: a navigation (side) button, as a mouse
        // sends it. A synthesized NSEvent cannot carry buttons 3/4, so feed the
        // press to GPUI directly, as `rclick` does for the right button. The
        // pointer first moves to the window's middle, so the root is hovered.
        "nav" => {
            let button = match rest.trim() {
                "back" => MouseButton::Navigate(NavigationDirection::Back),
                "forward" => MouseButton::Navigate(NavigationDirection::Forward),
                other => { eprintln!("devtools: nav: {other:?} is neither back nor forward"); return }
            };
            let size = window.window_bounds().get_bounds().size;
            let position = point(size.width * 0.5, size.height * 0.5);
            let modifiers = Modifiers::default();
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count: 1 }), cx);
        }
        "key" => {
            for k in rest.split_whitespace() {
                match crate::shortcuts::parse_key(k) {
                    Ok(ks) => {
                        let handled = window.dispatch_keystroke(ks.clone(), cx);
                        // and let it go, as a keyboard does: a focused button clicks on the key's release (GPUI's)
                        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: ks }), cx);
                        if std::env::var_os("FDL_TRACE").is_some() {
                            eprintln!("devtools: key {k} handled={handled} focused={:?}", window.focused(cx).is_some());
                        }
                    }
                    Err(e) => eprintln!("devtools: bad keystroke {k}: {e:?}"),
                }
            }
        }
        "type" => {
            // `type @file`: what another process wrote there meanwhile (a code from an email).
            let text = match rest.strip_prefix('@') { Some(f) => std::fs::read_to_string(f.trim()).unwrap_or_default().trim().to_string(), None => rest.to_string() };
            for ch in text.chars() {
                let s = ch.to_string();
                let ks = Keystroke { modifiers: Modifiers::default(), key: if ch == ' ' { "space".into() } else { s.clone() }, key_char: Some(s) };
                window.dispatch_keystroke(ks, cx);
            }
        }
        // `clip html|text|image <file>`: what the next paste reads instead of the
        // system clipboard (`clip text` with HTML keeps its plain fallback).
        "clip" => {
            let (kind, path) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
            let mut fake = crate::clipboard::FAKE_CLIPBOARD.lock().unwrap();
            let cur = fake.get_or_insert_with(Default::default);
            match kind {
                "clear" => *cur = Default::default(),
                // what a copy put there (its text), for the script to check
                "save" => { let _ = std::fs::write(path.trim(), &cur.text); }
                "image" => {
                    let bytes = std::fs::read(path.trim()).expect("clip image file");
                    let format = image::guess_format(&bytes).ok().and_then(|f| ImageFormat::from_mime_type(f.to_mime_type())).expect("clip image format");
                    cur.images.push(Image::from_bytes(format, bytes));
                }
                "html" => cur.html = Some(std::fs::read_to_string(path.trim()).unwrap_or_default()),
                _ => cur.text = std::fs::read_to_string(path.trim()).unwrap_or_default(),
            }
        }
        "pick" => *PICK.lock().unwrap() = Some(rest.trim().split('|').map(std::path::PathBuf::from).collect()),
        // `deskshot name margin`: the window as it sits on screen, with
        // `margin` pt of whatever is below it (a wallpaper backdrop for the
        // 开始指南 screenshots) and the system's own corners and shadow.
        #[cfg(target_os = "macos")]
        "deskshot" => {
            let mut it = rest.split_whitespace();
            let name = it.next().unwrap_or("desk").to_string();
            let margin: f64 = it.next().and_then(|m| m.parse().ok()).unwrap_or(48.);
            let dir = std::env::var("FDL_SHOTS").unwrap_or_else(|_| "/tmp".into());
            let path = format!("{dir}/{name}.png");
            match desk_grab(window, margin).and_then(|(w, h, mut px)| {
                for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2); p[3] = 255; }
                image::save_buffer(&path, &px, w as u32, h as u32, image::ColorType::Rgba8).map_err(Into::into)
            }) {
                Ok(()) => eprintln!("devtools: saved {path}"),
                Err(e) => eprintln!("devtools: capture failed: {e}"),
            }
        }
        // `winshot name`: the window alone as the system composes it, its own corners see-through
        // (alpha kept) and no shadow: what is drawn into a corner against where the corner cuts.
        #[cfg(target_os = "macos")]
        "winshot" => {
            let name = rest.trim().to_string();
            let dir = std::env::var("FDL_SHOTS").unwrap_or_else(|_| "/tmp".into());
            let path = format!("{dir}/{name}.png");
            match grab(window).and_then(|(w, h, mut px)| {
                for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2); }
                image::save_buffer(&path, &px, w as u32, h as u32, image::ColorType::Rgba8).map_err(Into::into)
            }) {
                Ok(()) => eprintln!("devtools: saved {path}"),
                Err(e) => eprintln!("devtools: capture failed: {e}"),
            }
        }
        // iOS: what a tap on the status bar does (the simulator cannot be tapped there from a script).
        "shake" => { crate::platform::SHAKEN.store(true, std::sync::atomic::Ordering::Relaxed); window.refresh(); }
        "statustap" => { crate::platform::TO_TOP.store(true, std::sync::atomic::Ordering::Relaxed); window.refresh(); }
        "shot" => {
            let name = rest.trim().to_string();
            let dir = std::env::var("FDL_SHOTS").unwrap_or_else(|_| "/tmp".into());
            let path = format!("{dir}/{name}.png");
            match capture(window, cx, &path) {
                Ok(()) => eprintln!("devtools: saved {path}"),
                Err(e) => eprintln!("devtools: capture failed: {e}"),
            }
        }
        "wheel" => {
            let n = nums(rest);
            if n.len() >= 3 {
                let event = ScrollEvent {
                    position: point(px(n[0]), px(n[1])),
                    // An optional fourth number is a sideways component, as a
                    // trackpad swipe carries; positive reveals content on the right.
                    delta: ScrollDelta::Pixels(point(px(-n.get(3).copied().unwrap_or(0.)), px(-n[2]))),
                    modifiers: held(),
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            }
        }
        // `notch x y n`: a mouse wheel's notch, n lines (positive reveals what is below), as a
        // wheel without precise deltas sends them; `wheelglide on|off`: whether notches glide in.
        "notch" => {
            let n = nums(rest);
            if n.len() >= 3 {
                let event = ScrollEvent { position: point(px(n[0]), px(n[1])), delta: ScrollDelta::Lines(point(0., -n[2])), modifiers: held(), ..Default::default() };
                window.dispatch_event(PlatformInput::Scroll(event), cx);
            }
        }
        "wheelglide" => gpui::set_wheel_glide(rest.trim() != "off"),
        "pinch" => {
            let n = nums(rest);
            if n.len() >= 3 {
                let event = PinchEvent { position: point(px(n[0]), px(n[1])), delta: n[2], modifiers: held(), ..Default::default() };
                window.dispatch_event(PlatformInput::Pinch(event), cx);
            }
        }
        "resize" => {
            let n = nums(rest);
            if n.len() >= 2 {
                window.resize(size(px(n[0]), px(n[1])));
            }
        }
        "noop" => window.refresh(),
        "quit" => {}
        _ => eprintln!("devtools: unknown step {cmd} {rest}"),
    }
}

/// The window's content as tightly packed BGRA, rendered offscreen so it
/// works even while the window doesn't (occluded, screen locked). Falls back
/// to the window server's copy, which also has the system-drawn traffic lights.
fn frame(window: &mut Window, cx: &mut App) -> anyhow::Result<(usize, usize, Vec<u8>)> {
    if std::env::var_os("FDL_WINDOW_CAPTURE").is_none()
        && let Ok(image) = window.render_offscreen(cx)
    {
        let (w, h) = (image.width() as usize, image.height() as usize);
        let mut px = image.into_raw();
        // RGBA → BGRA, as the window server's capture has it.
        for p in px.as_chunks_mut::<4>().0 { p.swap(0, 2); }
        return Ok((w, h, px));
    }
    grab(window)
}

#[cfg(target_os = "macos")]
fn capture(window: &mut Window, cx: &mut App, path: &str) -> anyhow::Result<()> {
    let (w, h, mut px) = frame(window, cx)?;
    // The offscreen frame has no system glass or desktop behind the clear
    // sidebar: lay it on the window colour full screen uses, not on black.
    let bg = Rgba::from(crate::theme::ca(crate::theme::craft::WINDOW, 1.));
    let bg = [bg.r, bg.g, bg.b].map(|c| c * 255.);
    for p in px.as_chunks_mut::<4>().0 {
        // BGRA (little-endian premultiplied first) → opaque RGBA.
        p.swap(0, 2);
        let rest = 1. - p[3] as f32 / 255.;
        for i in 0..3 { p[i] = (p[i] as f32 + bg[i] * rest).round().min(255.) as u8; }
        p[3] = 255;
    }
    image::save_buffer(path, &px, w as u32, h as u32, image::ColorType::Rgba8)?;
    Ok(())
}

/// The screen around the window (`margin` pt each side): the window and
/// everything below it, as tightly packed BGRA.
#[cfg(target_os = "macos")]
fn desk_grab(window: &Window, margin: f64) -> anyhow::Result<(usize, usize, Vec<u8>)> {
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use core_graphics::window::{create_image, kCGWindowImageBestResolution, kCGWindowListOptionIncludingWindow, kCGWindowListOptionOnScreenBelowWindow};
    use objc::{class, msg_send, sel, sel_impl};
    let view = ns_view_of(window).ok_or_else(|| anyhow::anyhow!("not an AppKit window"))? as *mut objc::runtime::Object;
    let (number, frame, screen_h): (isize, CGRect, f64) = unsafe {
        let win: *mut objc::runtime::Object = msg_send![view, window];
        let list: *mut objc::runtime::Object = msg_send![class!(NSScreen), screens];
        let main: *mut objc::runtime::Object = msg_send![list, objectAtIndex: 0usize];
        let screen: CGRect = msg_send![main, frame];
        (msg_send![win, windowNumber], msg_send![win, frame], screen.size.height)
    };
    let top = screen_h - frame.origin.y - frame.size.height;
    let rect = CGRect::new(&CGPoint::new(frame.origin.x - margin, top - margin), &CGSize::new(frame.size.width + 2. * margin, frame.size.height + 2. * margin));
    let img = create_image(rect, kCGWindowListOptionOnScreenBelowWindow | kCGWindowListOptionIncludingWindow, number as u32, kCGWindowImageBestResolution)
        .ok_or_else(|| anyhow::anyhow!("CGWindowListCreateImage returned null"))?;
    let (w, h, stride) = (img.width(), img.height(), img.bytes_per_row());
    let data = img.data();
    let bytes = data.bytes();
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        out.extend_from_slice(&bytes[y * stride..y * stride + w * 4]);
    }
    Ok((w, h, out))
}

/// The window's pixels as tightly packed BGRA.
#[cfg(target_os = "macos")]
fn grab(window: &Window) -> anyhow::Result<(usize, usize, Vec<u8>)> {
    use core_graphics::geometry::{CGPoint, CGRect, CGSize};
    use core_graphics::window::{create_image, kCGWindowImageBoundsIgnoreFraming, kCGWindowListOptionIncludingWindow};
    use objc::{msg_send, sel, sel_impl};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let RawWindowHandle::AppKit(h) = HasWindowHandle::window_handle(window).map_err(|e| anyhow::anyhow!("{e:?}"))?.as_raw() else { anyhow::bail!("not an AppKit window") };
    let view = h.ns_view.as_ptr() as *mut objc::runtime::Object;
    let number: isize = unsafe {
        let ns_window: *mut objc::runtime::Object = msg_send![view, window];
        msg_send![ns_window, windowNumber]
    };
    let img = create_image(CGRect::new(&CGPoint::new(f64::INFINITY, f64::INFINITY), &CGSize::new(0., 0.)), kCGWindowListOptionIncludingWindow, number as u32, kCGWindowImageBoundsIgnoreFraming)
        .ok_or_else(|| anyhow::anyhow!("CGWindowListCreateImage returned null"))?;
    let (w, h, stride) = (img.width(), img.height(), img.bytes_per_row());
    let data = img.data();
    let bytes = data.bytes();
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        out.extend_from_slice(&bytes[y * stride..y * stride + w * 4]);
    }
    Ok((w, h, out))
}

/// Starts capturing frames into ffmpeg; set the returned flag to stop.
fn start_recording(handle: AnyWindowHandle, path: &str, cx: &mut AsyncApp) -> std::rc::Rc<std::cell::Cell<bool>> {
    let stop = std::rc::Rc::new(std::cell::Cell::new(false));
    let start = Instant::now();
    *CURSOR_LOG.lock().unwrap() = std::fs::File::create(format!("{path}.cursor")).ok().map(|f| (start, f));
    let (x, y) = *POINTER.lock().unwrap();
    log_pointer(x, y, "move");
    let (tx, rx) = std::sync::mpsc::channel::<(f64, usize, usize, Vec<u8>)>();
    let out = path.to_string();
    let fps = fps();
    // Encoding runs off the main thread; frames that arrive late are repeated
    // so the video keeps wall-clock time.
    std::thread::spawn(move || {
        use std::io::Write;
        let mut ffmpeg: Option<std::process::Child> = None;
        let mut next = 0u64;
        while let Ok((t, w, h, mut px)) = rx.recv() {
            let enc = ffmpeg.get_or_insert_with(|| {
                let mut c = std::process::Command::new("ffmpeg");
                c.args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
                    .args(["-c:v", "libx264", "-preset", "ultrafast", "-crf", "6", "-pix_fmt", "yuv444p", &out])
                    .stdin(std::process::Stdio::piped());
                #[cfg(target_os = "windows")]
                { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
                c.spawn().expect("ffmpeg")
            });
            for p in px.as_chunks_mut::<4>().0 {
                p[3] = 255;
            }
            let stdin = enc.stdin.as_mut().unwrap();
            while next as f64 <= t * fps {
                if stdin.write_all(&px).is_err() {
                    return;
                }
                next += 1;
            }
        }
        if let Some(mut enc) = ffmpeg {
            drop(enc.stdin.take());
            let _ = enc.wait();
        }
        eprintln!("devtools: recorded {out} ({next} frames)");
    });
    RECORDING.with(|r| *r.borrow_mut() = Some((start, tx.clone())));
    let flag = stop.clone();
    cx.spawn(async move |cx| {
        while !flag.get() {
            let t = start.elapsed().as_secs_f64();
            if let Ok(Ok((w, h, px))) = handle.update(cx, |_, window, cx| frame(window, cx)) {
                let _ = tx.send((t, w, h, px));
            }
            cx.background_executor().timer(Duration::from_millis(12)).await;
        }
    })
    .detach();
    stop
}

// iOS: the simulator's host takes the picture (`xcrun simctl io <device> screenshot`)
// when it reads this line in the console, status bar and keyboard included; the
// pause gives it the time to.
#[cfg(target_os = "ios")]
fn capture(_: &mut Window, _: &mut App, path: &str) -> anyhow::Result<()> {
    eprintln!("devtools: shot {path}");
    std::thread::sleep(Duration::from_millis(1200));
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn capture(window: &mut Window, cx: &mut App, path: &str) -> anyhow::Result<()> {
    window.render_offscreen(cx)?.save(path)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn grab(_: &Window) -> anyhow::Result<(usize, usize, Vec<u8>)> {
    anyhow::bail!("capture is only implemented on macOS")
}

/// This thread's CPU time (`bench`: a step's own work, apart from the waits around it).
fn thread_cpu_ms() -> f64 {
    #[cfg(target_os = "macos")]
    {
        // <time.h>: CLOCK_THREAD_CPUTIME_ID is 16 there
        unsafe extern "C" { fn clock_gettime(clock: u32, t: *mut [i64; 2]) -> i32; }
        let mut t = [0i64; 2];
        if unsafe { clock_gettime(16, &mut t) } == 0 { return t[0] as f64 * 1e3 + t[1] as f64 / 1e6 }
    }
    0.
}

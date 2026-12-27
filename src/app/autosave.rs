//! The autosave, written off the window's thread. A million-character page took the window
//! 54–83 ms a save (copying it, serializing, writing, reading the file back): typing stuttered
//! every few seconds. Here the window hands over how to copy the page (`Core::copy`: the undo
//! history's newest step or the last save's copy, and the text typed since) and the library what
//! the save needs (`Store::save_job`); another thread makes the copy and looks through it; the
//! window looks up the few ids it found (`Store::save_job_ready`); another thread writes; the
//! result lands back in the window (`Store::save_done`) as a save made there does
//! (`Workspace::after_saving`). The window drives it (`Workspace::autosave`); its state is here.
//!
//! One job at a time: what is typed while one is on its way is saved once it lands, from the page
//! as it is then. `flush_in_use`, the save that must be on disk before what follows (another
//! page, 关闭, 退出, a sync round), waits for the job (or finishes it itself). A Markdown file, a
//! 本机文件, the old layout, nested top-level folders, and a page found changed outside are saved
//! in the window as before (`flush_in_use`), which merges.
use crate::editor::view::Editor;
use crate::model::Document;
use crate::shared_store::SharedStore;
use crate::store::{Meta, SaveJob, SavedRow, Written};
use fdl_core::editor::core::{Copying, DocCopy, SlowCopy};
use fdl_core::markdown::{Near, Since};
use gpui::*;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// How long a save waits for a key to start its copy from, before copying the page a slice at a time…
const SLOW_COPY_AFTER: Duration = Duration::from_millis(1500);
/// … each slice this long.
const SLICE: Duration = Duration::from_millis(2);

/// Where a job is: made and looked through (`Prepared`), then written (`Written`).
enum Hop { Preparing, Prepared(SaveJob), Writing, Written(Written) }

/// The job's state, set on its threads and taken on the window's (`Autosave::land` waits on it).
type Slot = Arc<(Mutex<Hop>, Condvar)>;

fn set(slot: &Slot, hop: Hop) {
    *slot.0.lock().unwrap_or_else(|e| e.into_inner()) = hop;
    slot.1.notify_all();
}

/// Which job a hop's word is about (`Autosave::is`): one taken back meanwhile is passed by.
#[derive(Clone)]
pub(crate) struct Ticket(Slot);

/// A save of the open page on its way.
struct Running {
    id: String,
    ed: Entity<Editor>,
    /// The editor's `generation` when the save was taken: typed in since, the page is still unsaved.
    generation: u64,
    slot: Slot,
}

/// The window's autosave: the job on its way and the copies the next starts from.
#[derive(Default)]
pub(crate) struct Autosave {
    job: Option<Running>,
    /// The page as the last job wrote it, at the editor's generation then (`Core::copy`), and where its
    /// text can be cut (a big Markdown page's: `Near`).
    copy: Option<(Entity<Editor>, u64, Document, Option<Near>)>,
    /// A copy made a slice at a time, when there is none to start from (`Core::copy_some`).
    slow: Option<(Entity<Editor>, SlowCopy)>,
}

/// What `Autosave::copy` came to.
pub(crate) enum Copied {
    /// A copy to hand over, of the page at this generation, and what the last job left with what may
    /// have changed since (`SaveJob::since`).
    Copy(DocCopy, u64, Option<(Near, Since)>),
    /// None to start from (a block split or a paste with no typing since), and a whole one of a
    /// million characters took 30 ms at once on the window's thread: asked again after this long
    /// (a key typed meanwhile, whose undo step is one, puts it off), then copied a slice at a time.
    Later(Duration),
}

/// A job taken back (`Autosave::land`).
pub(crate) struct Landed {
    pub id: String,
    pub ed: Entity<Editor>,
    /// Still the open page…
    pub here: bool,
    /// … and nothing typed in since it was taken.
    pub clean: bool,
    /// What it did (`Store::save_done`), with the lists' row; None: not as it was when taken
    /// (changed outside, moved, a 数据表 to bring up to date), to be saved in the window.
    pub done: Option<(SavedRow, anyhow::Result<(Meta, bool)>)>,
}

/// A copy of the page no longer wanted, freed on another thread: a million characters took 10 ms on the window's.
fn off_thread(doc: Option<Document>, cx: &App) {
    if let Some(d) = doc { cx.background_spawn(async move { drop(d) }).detach(); }
}

impl Autosave {
    pub(crate) fn busy(&self) -> bool { self.job.is_some() }
    pub(crate) fn is(&self, t: &Ticket) -> bool { self.job.as_ref().is_some_and(|j| Arc::ptr_eq(&j.slot, &t.0)) }

    /// How to copy `ed`'s page for a save; `slowly`: a slice of a copy made here if it must be.
    pub(crate) fn copy(&mut self, ed: &Entity<Editor>, slowly: bool, cx: &App) -> Copied {
        let (mut usable, near, stale) = match self.copy.take() { Some((e, g, d, n)) if e == *ed => (Some((g, d)), n, None), o => (None, None, o.map(|o| o.2)) };
        let core = &ed.read(cx).core;
        let (copy, generation) = (core.copy(&mut usable, false), core.generation);
        off_thread(stale, cx);
        if let Some(copy) = copy {
            off_thread(self.slow.take().map(|(_, s)| s.into_doc()), cx);
            // Made from the last job's page, only what was typed differs from it; else (a block split, a
            // paste) that page goes along, to be compared with on the job's thread.
            let since = match usable {
                None => copy.typed().map(Since::Blocks),
                Some((_, d)) if near.is_some() => Some(Since::Page(d)),
                Some((_, d)) => { off_thread(Some(d), cx); None }
            };
            return Copied::Copy(copy, generation, near.zip(since))
        }
        // (kept for the copy to come, where it will be compared with)
        match usable { Some((g, d)) if near.is_some() => self.copy = Some((ed.clone(), g, d, near)), u => off_thread(u.map(|u| u.1), cx) }
        if !slowly { return Copied::Later(SLOW_COPY_AFTER) }
        let slow = match self.slow.take() {
            Some((e, s)) if e == *ed => s,
            other => { off_thread(other.map(|(_, s)| s.into_doc()), cx); core.start_copy() }
        };
        match core.copy_some(slow, SLICE) {
            Copying::Done(copy) => Copied::Copy(copy, generation, self.copy.take().and_then(|(_, _, d, n)| Some((n?, Since::Page(d))))),
            Copying::More(s) => { self.slow = Some((ed.clone(), s)); Copied::Later(Duration::ZERO) }
            // the page changed otherwise meanwhile: copied again from the start
            Copying::Changed(d) => { off_thread(Some(d), cx); Copied::Later(Duration::ZERO) }
        }
    }

    /// `job` (of `id`, shown in `ed` at `generation`) on its way: made and looked through on
    /// another thread (the task), then `ready`.
    pub(crate) fn start(&mut self, id: String, ed: Entity<Editor>, generation: u64, mut job: SaveJob, cx: &App) -> (Ticket, Task<()>) {
        let slot: Slot = Arc::new((Mutex::new(Hop::Preparing), Condvar::new()));
        let filled = slot.clone();
        let task = cx.background_spawn(async move { job.prepare(); set(&filled, Hop::Prepared(job)); });
        self.job = Some(Running { id, ed, generation, slot: slot.clone() });
        (Ticket(slot), task)
    }

    /// The job made and looked through: what it found looked up, then written on another thread
    /// (the task; `land` once it is done). None when it can't be (a copy not made, a 数据表 to
    /// bring up to date): the job is dropped, the page to be saved in the window.
    pub(crate) fn ready(&mut self, store: &SharedStore, cx: &App) -> Option<Task<()>> {
        let j = self.job.as_ref()?;
        let Hop::Prepared(mut job) = std::mem::replace(&mut *j.slot.0.lock().unwrap_or_else(|e| e.into_inner()), Hop::Writing) else { return None };
        if !store.with(Some(&j.id), |s| Ok(s.save_job_ready(&mut job))).unwrap_or(false) { self.job = None; return None }
        let filled = j.slot.clone();
        Some(cx.background_spawn(async move { let w = job.run(); set(&filled, Hop::Written(w)); }))
    }

    /// The page as the job just landed wrote it (`land`), when its editor is still in front.
    pub(crate) fn wrote(&self) -> Option<&Document> { self.copy.as_ref().map(|c| &c.2) }

    /// The job on its way, waited for (or written here, when it is between its threads) and taken
    /// back: what it did, for the window open on `current` in `editor` to follow.
    pub(crate) fn land(&mut self, store: &SharedStore, current: Option<&str>, editor: Option<&Entity<Editor>>, cx: &App) -> Option<Landed> {
        let j = self.job.take()?;
        let hop = {
            let (lock, filled) = &*j.slot;
            let mut hop = lock.lock().unwrap_or_else(|e| e.into_inner());
            while matches!(*hop, Hop::Preparing | Hop::Writing) { hop = filled.wait(hop).unwrap_or_else(|e| e.into_inner()); }
            std::mem::replace(&mut *hop, Hop::Writing)
        };
        let Running { id, ed, generation, .. } = j;
        let here = current == Some(id.as_str()) && editor == Some(&ed);
        let clean = here && ed.read(cx).core.generation == generation;
        let written = match hop {
            Hop::Written(w) => Some(w),
            // between its threads: what was taken is written here (left to the window when it can't be)
            Hop::Prepared(mut job) => store.with(Some(&id), |s| Ok(s.save_job_ready(&mut job))).unwrap_or(false).then(|| job.run()),
            Hop::Preparing | Hop::Writing => None,
        };
        let done = written.and_then(|mut w| {
            let (row, copy, near) = (w.take_row(), w.take_doc(), w.take_near());
            if here { self.copy = copy.map(|d| (ed.clone(), generation, d, near)); } else { off_thread(copy, cx); }
            let r = store.with(Some(&id), |s| s.save_done(w));
            row.zip(r.transpose())
        });
        Some(Landed { id, ed, here, clean, done })
    }
}

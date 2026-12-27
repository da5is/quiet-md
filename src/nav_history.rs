//! 前往 › 后退 / 前进: the documents a window has shown, in order, like a
//! browser's history. `Workspace::try_open` reports each document it shows
//! (`visit`); 后退 / 前进 open the previous / next one still in the library.
//! Where each was scrolled to comes back through 阅读位置 as on any open.
//! On the web the browser's own history follows along (`web`): each new page
//! is a step of it, so its back and forward buttons walk the same visits.

use gpui::*;

use crate::shell::{GoBack, GoForward, GoNextDay, GoPrevDay, GoToday, GoUp};

/// Entries kept behind the current document.
pub(crate) const MAX: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir { Back, Forward }

/// Focus contexts of the layers that hold the keyboard while open (a dialog, a menu, a popover with
/// keys of its own): 后退 / 前进 wait for them to close rather than change the page behind.
pub(crate) const LAYERS: [&str; 7] = ["Dialog", "Menu", "Confirm", "CountdownDialog", "ReminderPopover", "ButtonPanel", "Lightbox"];

/// The direction a navigation mouse button stands for: the back / forward side
/// buttons, as a browser treats them. Any other button (a click, the wheel's
/// middle) means nothing to the history.
pub fn dir_for(button: MouseButton) -> Option<Dir> {
    match button {
        MouseButton::Navigate(NavigationDirection::Back) => Some(Dir::Back),
        MouseButton::Navigate(NavigationDirection::Forward) => Some(Dir::Forward),
        _ => None,
    }
}

#[derive(Default)]
pub struct NavHistory {
    pub(crate) back: Vec<String>,
    pub(crate) forward: Vec<String>,
    pub(crate) at: Option<String>,
    /// A 后退 / 前进 under way: the direction and the document it opens.
    pub(crate) going: Option<(Dir, String)>,
}

/// The 前往 menu.
pub fn menu() -> Menu {
    use crate::l10n::tr;
    Menu {
        name: tr("前往", "Go").into(),
        items: vec![MenuItem::action(tr("后退", "Back"), GoBack), MenuItem::action(tr("前进", "Forward"), GoForward), MenuItem::action(tr("上层文件夹", "Enclosing Folder"), GoUp), MenuItem::separator(),
            MenuItem::action(tr("今天的日记", "Today’s Note"), GoToday), MenuItem::action(tr("前一篇日记", "Previous Daily Note"), GoPrevDay), MenuItem::action(tr("后一篇日记", "Next Daily Note"), GoNextDay), MenuItem::separator(),
            MenuItem::action(tr("关系图", "Graph"), crate::shell::OpenGraph), MenuItem::action(tr("当前笔记的关系图", "Graph of This Note"), crate::shell::OpenLocalGraph)],
        disabled: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{dir_for, Dir, NavHistory};

    fn all(_: &str) -> bool { true }

    #[test]
    fn back_and_forward_walk_the_visits() {
        let mut h = NavHistory::default();
        for id in ["a", "b", "c"] { h.visit(id); }
        assert!(!h.can_go(Dir::Forward));
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("b"));
        h.visit("b");
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("a"));
        h.visit("a");
        assert!(!h.can_go(Dir::Back));
        assert_eq!(h.target(Dir::Back, all), None);
        assert_eq!(h.target(Dir::Forward, all).as_deref(), Some("b"));
        h.visit("b");
        assert_eq!(h.target(Dir::Forward, all).as_deref(), Some("c"));
        h.visit("c");
        assert!(!h.can_go(Dir::Forward));
        // Reopening what is on screen adds nothing.
        h.visit("c");
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("b"));
    }

    #[test]
    fn a_new_page_drops_what_was_ahead() {
        let mut h = NavHistory::default();
        for id in ["a", "b", "c"] { h.visit(id); }
        h.target(Dir::Back, all);
        h.visit("b");
        h.visit("d");
        assert!(!h.can_go(Dir::Forward));
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("b"));
    }

    /// A step that never opened (the save before it failed, or something
    /// else opened instead) is a plain visit; the history stays put.
    #[test]
    fn a_step_counts_only_once_open() {
        let mut h = NavHistory::default();
        for id in ["a", "b"] { h.visit(id); }
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("a"));
        h.visit("x");
        assert!(!h.can_go(Dir::Forward));
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("b"));
        h.visit("b");
        assert_eq!(h.target(Dir::Back, all).as_deref(), Some("a"));
    }

    #[test]
    fn documents_gone_are_skipped() {
        let mut h = NavHistory::default();
        for id in ["a", "b", "a", "c"] { h.visit(id); }
        // `b` was deleted; `a` twice in a row once it goes collapses.
        let live = |id: &str| id != "b";
        assert_eq!(h.target(Dir::Back, live).as_deref(), Some("a"));
        h.visit("a");
        assert_eq!(h.target(Dir::Back, live), None);
        assert!(!h.can_go(Dir::Back));
        assert_eq!(h.target(Dir::Forward, live).as_deref(), Some("c"));
    }

    #[test]
    fn history_is_bounded() {
        let mut h = NavHistory::default();
        for i in 0..250 { h.visit(&i.to_string()); }
        let mut n = 0;
        while let Some(id) = h.target(Dir::Back, all) { h.visit(&id); n += 1; }
        assert_eq!(n, super::MAX);
    }

    #[test]
    fn side_buttons_mean_back_and_forward() {
        use gpui::{MouseButton, NavigationDirection};
        assert_eq!(dir_for(MouseButton::Navigate(NavigationDirection::Back)), Some(Dir::Back));
        assert_eq!(dir_for(MouseButton::Navigate(NavigationDirection::Forward)), Some(Dir::Forward));
        for b in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] { assert_eq!(dir_for(b), None); }
    }
}

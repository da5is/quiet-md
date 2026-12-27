mod agent_note;
pub(crate) mod attach;
mod board;
mod datatable;
pub(crate) mod days;
mod button;
mod caption;
pub use caption::code_name;
pub(crate) mod catalogue;
pub mod conflict_bar;
mod countdown;
mod cover;
pub mod comments;
mod comment_peek;
pub use comments::when as comment_when;
mod ctxmenu;
pub use fdl_core::editor::core;
mod drag;
pub mod emoji;
mod embed;
mod emoji_picker;
mod file;
pub(crate) use file::{format_size, type_icon};
mod find;
mod gap;
mod grid;
pub mod image;
pub mod keymap;
mod link;
pub(crate) mod linked;
pub(crate) mod lint;
pub mod links;
pub mod menus;
pub(crate) mod overlays;
mod numbering;
mod painter;
mod place;
#[cfg(not(any(mobile, target_family = "wasm")))]
pub(crate) mod picgo;
mod proof;
pub(crate) mod props;
mod reading;
mod scrollbar;
pub mod reminder;
mod html_preview;
mod render;
pub(crate) use render::equation_numbers;
mod subpages;
pub mod vim;
pub mod table;
mod table_rows;
pub use fdl_core::editor::table_ops;
mod toc;
pub(crate) mod topic;
pub(crate) mod touch;
pub mod view;

/// What an editor asks of the window it is in, which it doesn't hold (`app::editor_host`, given
/// at the start): a board's link out followed there, and the document the window shows.
pub struct Host {
    /// `quietmd://`, or relative to the window's document.
    pub open_link: fn(gpui::AnyWindowHandle, String, &mut gpui::App),
    pub current: fn(gpui::AnyWindowHandle, &gpui::App) -> Option<String>,
}
pub static HOST: std::sync::OnceLock<Host> = std::sync::OnceLock::new();

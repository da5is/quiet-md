//! Quiet's document engine, free of any UI: the block model, DocxXML
//! reading and writing, the editing core with undo, the library on disk,
//! and Markdown / HTML import plus Markdown export.

// std calls that panic in a browser (clippy.toml); natively web_time is std, so only here.
#![cfg_attr(target_family = "wasm", deny(clippy::disallowed_methods))]

pub mod app_dirs;
pub mod app_settings;
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub mod proxy;
pub mod app_url;
pub mod asset_users;
pub mod block_ref;
pub mod board;
pub mod board_model;
pub mod changes;
pub mod clip_html;
pub mod comment_sidecar;
pub mod comments;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod control;
pub mod data_images;
pub mod device;
pub mod diagram;
pub mod diff;
pub mod disk;
pub mod doc_stats;
pub mod drop_later;
pub mod docxml;
pub mod feishu_link;
pub mod doc_kind;
pub mod editor;
pub mod emoji;
pub mod file_ids;
pub mod file_diff;
#[cfg(not(target_family = "wasm"))]
pub mod git_export;
#[cfg(not(target_family = "wasm"))]
pub mod history_ops;
#[cfg(not(target_family = "wasm"))]
pub mod git_push;
#[cfg(test)]
mod format_fuzz_tests;
pub mod guides;
pub mod highlight;
pub mod html_page;
pub mod lang;
pub mod markdown;
pub mod merge;
pub mod merge_file;
pub mod conflict_record;
pub mod recovery;
pub mod library_files;
pub mod links;
#[cfg(not(target_family = "wasm"))]
pub mod mirror;
pub mod objects;
pub mod order_key;
pub mod model;
pub mod natural;
pub mod palette;
pub mod paths;
pub mod perf;
pub mod pins;
pub mod proofing;
pub mod props;
pub mod provenance;
pub mod paste;
pub mod picture;
pub mod remote;
pub mod search;
pub mod shown;
pub mod siyuan;
pub mod spacing;
pub mod spell;
pub mod store;
pub mod sync_base;
pub mod table;
pub mod table_model;
pub mod template;
pub mod time;
pub mod versions;
pub mod image_bytes;
pub mod hash;
pub mod object_model;
pub mod journal;
pub mod library_paths;
pub mod vfs;
pub mod api;
pub mod writers;
pub mod whiteboard;
pub mod top_folders;
pub mod vault;
#[cfg(not(target_family = "wasm"))]
pub mod zip_export;

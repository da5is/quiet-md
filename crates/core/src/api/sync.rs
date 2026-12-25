//! Sync and history, item by item: a remote and its transport (`remote`), the sync engine
//! (`engine`), Quiet Cloud (`cloud`), a library's history and its undo, git export and push, a
//! file's diff between versions, mirrors, and the running app (`control`, desktop only).

pub mod remote {
    pub use crate::remote::{Error, Http, Request, Response, Result, SyncRemote};
    #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
    pub use crate::remote::{Gh, GhStatus, UreqHttp};
}
pub mod engine { pub use crate::remote::engine::{BATCH_BYTES, BATCH_COUNT, BATCH_SMALL, Dir, FORMAT_FILE, Folder, Local, Outcome, State, attachment, synced, take_order, unsynced}; }
#[cfg(not(any(target_family = "wasm", target_os = "ios")))]
pub mod proxy { pub use crate::remote::proxy::{Source, refresh}; }
pub mod cloud {
    pub use crate::remote::cloud::{Ahead, FakeCloud, QuietCloud, now};
    /// The service's requests and answers.
    pub mod api { pub use crate::remote::cloud::api::{CLOSED_BETA, ClearHistory, EMAIL_CODE_EXPIRED, EMAIL_CODE_WRONG, H_APP, H_PROTOCOL, Library, LibrarySpace, SpaceType, PROTOCOL, SpaceList, SpaceSort, Usage, User, decode_batch}; }
    /// What an end-to-end encrypted folder of an older build needs to be read (its fixtures for tests).
    pub mod e2ee {
        pub mod account {
            pub use crate::remote::cloud::e2ee::account::DeviceKeys;
            #[cfg(any(test, feature = "e2ee-fixtures"))]
            pub use crate::remote::cloud::e2ee::account::setup;
        }
        pub mod recovery { pub use crate::remote::cloud::e2ee::recovery::RecoveryKey; }
    }
    pub mod conflict { pub use crate::remote::cloud::conflict::{Conflict, Pick, count, from_found, load, pending, save, settle, Settled}; }
    #[cfg(not(target_family = "wasm"))]
    pub mod deploy { pub use crate::remote::cloud::deploy::{API, Options, Step, Storage, deploy, recover, token_page, upgrade, worker_name}; }
    #[cfg(not(target_family = "wasm"))]
    pub mod history { pub use crate::remote::cloud::history::CloudHistory; }
    pub mod local {
        pub use crate::remote::cloud::local::{Api, Device, Done, Home, Link, Run, address_only, app_header, clean_code, connect, connect_in, download_to, empty_dest, folder_state, merge_into, official_base, qr_text, rename_library, retry_at, select, selected, set_switch, sign_in, sign_in_code, sign_in_email, sign_out, switched_off, sync_folder, sync_in, turn_off, turn_on, version, web_base};
        #[cfg(not(any(target_family = "wasm", target_os = "ios")))]
        pub use crate::remote::cloud::local::http_for;
        #[cfg(any(test, feature = "e2ee-fixtures"))]
        pub use crate::remote::cloud::local::encrypt_folder;
        /// The browser keeps the sign-in (the web build).
        #[cfg(target_family = "wasm")]
        pub use crate::remote::cloud::local::{set_web_keychain, web_keychain_seed};
    }
    #[cfg(not(target_family = "wasm"))]
    pub mod signin { pub use crate::remote::cloud::signin::{begin, device_flow, test_id_token}; }
    pub mod status { pub use crate::remote::cloud::status::{AccountState, CloudStatus, FolderSync, OwnServer, Phase, Reason, SyncState}; }
}
pub mod file_diff { pub use crate::file_diff::{FileDiff, Status}; }
pub mod merge_file { pub use crate::merge_file::{FileMerge, Kind, merge_file, parse_doc}; }
pub mod object_model { pub use crate::object_model::FileVersion; }
pub mod objects { pub use crate::objects::settle; }
#[cfg(not(target_family = "wasm"))]
pub mod git_export { pub use crate::git_export::{Commit, Options, OtherHistory, Source, export}; }
#[cfg(not(target_family = "wasm"))]
pub mod git_push { pub use crate::git_push::{Diverged, Pushed}; }
#[cfg(not(target_family = "wasm"))]
pub mod history_ops { pub use crate::history_ops::{Hist, Past, Problem, Undo, first_line, under, when, who, with_ext, write}; }
#[cfg(not(target_family = "wasm"))]
pub mod mirror { pub use crate::mirror::{MIN_INTERVAL_MS, Mirror, Place, normalize, place_in}; }
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub mod control { pub use crate::control::{Instance, ask, forget, instances}; }

use crate::remote::cloud::conflict::{self, Conflict, Pending, Pick};
use std::path::{Path, PathBuf};

/// 待确认的改动 of a top-level folder at `root` (`key` its cloud library's id): the conflict records sync
/// left in this process's app data, each on its file as it is now.
pub fn conflicts(key: &str, root: &Path) -> Vec<Pending> { conflict::pending(&crate::app_dirs::local_data_dir(), key, root) }

/// A document's conflict records (`path` in the folder), each with what it kept and the other side's
/// blocks: the bars over it.
pub fn conflicts_of(key: &str, path: &str) -> Vec<(PathBuf, Conflict)> { conflict::load(&crate::app_dirs::local_data_dir(), key, path) }

/// A pick on record `record` of the folder at `root` (mine, theirs, both): applied to the file, the record gone.
pub fn settle(root: &Path, record: &Path, pick: Pick) -> crate::remote::Result<conflict::Settled> { conflict::settle(root, record, pick) }

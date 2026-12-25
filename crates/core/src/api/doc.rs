//! A document as data: blocks and rich text (`model`), properties, block references, comments;
//! line diffs of text. Item by item.

pub use crate::model::{Block, BlockId, BlockKind, Document, RichText};

pub mod model { pub use crate::model::{Align, Block, BlockId, BlockKind, ColorName, Cover, Document, InlineDocLink, InlineKind, Marks, RichText, Thread, BUTTON_DEFAULT_COLOR, UNTITLED, ButtonAction, Countdown, FileBlock, FileView, Inline, InlineButton, InlineReminder, display_title, set_untitled, untitled}; }
pub mod block_ref { pub use crate::block_ref::{Item, fingerprint, items, kind_name, pin, pin_of, text_of}; }
pub mod comments { pub use crate::comments::{Span, anchored, iso, marks_text, reactions_of, spans, system_author, valid_reaction}; }
pub mod diff { pub use crate::diff::{Kind, Line, diff}; }
pub mod emoji { pub use crate::emoji::is_emoji; }
pub mod props { pub use crate::props::{Kind, LIST_KEYS, Value, free_key, get, is_empty, move_to, parse, remove, rename, set}; }

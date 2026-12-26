//! What a library file holds, by its name: a document (DocxXML or Markdown; an HTML page and an
//! Obsidian Base, read only), a 画板 or a 数据表. The one list the store, a folder's list and sync go by.

use serde::{Deserialize, Serialize};

/// What a library file holds. Whatever is not a document still lives in the
/// tree like one (index, folders, moves, 回收站); it has its own file format
/// and editor. The kind follows from the extension, the one place below.
#[derive(Default, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    #[default]
    Doc,
    /// 画板: a `.excalidraw` file (Excalidraw's own JSON).
    Board,
    /// 数据表: a `.sqlite` file (`table::sqlite`). Read and written by the
    /// table itself; the store only knows it as a page holding one 数据表 block.
    Table,
}

impl DocKind {
    pub fn is_doc(&self) -> bool { *self == DocKind::Doc }

    /// The file extension (a document's is `md` when it is Markdown).
    pub fn ext(self, markdown: bool) -> &'static str {
        match self {
            DocKind::Doc => if markdown { "md" } else { "xml" },
            DocKind::Board => "excalidraw",
            DocKind::Table => "sqlite",
        }
    }

    /// A library file's kind and whether it is Markdown, by its name, in any
    /// case (`LIBRARY_FILES`). `None`: not a library file (older builds
    /// skip `.excalidraw` the same way). By name only: `shown::ours` looks inside.
    pub fn of_name(name: &str) -> Option<(DocKind, bool)> { kind_of_name(name) }
}

/// A file name nothing here writes, only reads: an `.html` page, an Obsidian `.base`.
pub fn read_only_name(name: &str) -> bool {
    name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).is_some_and(|(_, e)| ["html", "htm", "base"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// The files a folder lists, by extension in any case: their kind, and whether Markdown.
pub const LIBRARY_FILES: [(&str, DocKind, bool); 10] = [
    ("xml", DocKind::Doc, false),
    ("md", DocKind::Doc, true), ("markdown", DocKind::Doc, true), ("mdown", DocKind::Doc, true),
    // MDX (Mintlify, Docusaurus, Nextra docs): Markdown whose JSX and `import` lines are kept as they are.
    ("mdx", DocKind::Doc, true),
    // An HTML page, read and never written (`html_page`, #438).
    ("html", DocKind::Doc, false), ("htm", DocKind::Doc, false),
    // An Obsidian Base: a folder's pages as a table, its views read and never written (`table::obsidian_base`, #498).
    ("base", DocKind::Doc, false),
    ("excalidraw", DocKind::Board, false),
    ("sqlite", DocKind::Table, false),
];

/// A file's kind and whether it is Markdown, by its name (`DocKind::of_name`).
pub fn kind_of_name(name: &str) -> Option<(DocKind, bool)> {
    let ext = name.rsplit_once('.').filter(|(s, _)| !s.is_empty())?.1;
    LIBRARY_FILES.iter().find(|(e, ..)| e.eq_ignore_ascii_case(ext)).map(|&(_, k, md)| (k, md))
}

/// The files that are no page and no picture: what an `![[…]]` of one shows is a card
/// that opens it in its own app. By name, so that `![[Dr. No]]` and `![[v1.2]]` stay pages.
const FILES: [&str; 66] = ["docx", "doc", "docm", "dotx", "rtf", "odt", "pages", "xlsx", "xls", "xlsm", "xlsb", "ods", "numbers", "csv", "tsv", "pptx", "ppt", "pptm", "ppsx", "odp", "key", "pdf", "html", "htm", "mht", "mhtml", "txt", "log",
    "json", "xml", "yaml", "yml", "epub", "msg", "eml", "ics", "vcf", "zip", "7z", "rar", "tar", "gz", "svg", "tif", "tiff", "heic", "avif", "ico", "psd", "ai", "drawio", "vsdx", "one", "mp3", "m4a", "wav", "ogg", "flac", "aac", "mp4", "mov", "m4v", "mkv", "webm", "avi", "sqlite"];

/// A file by whose name no list of documents or pictures has it (`library_files::others_in`).
pub fn names_other_file(name: &str) -> bool {
    kind_of_name(name).is_none() && name.rsplit_once('.').is_some_and(|(s, e)| !s.is_empty() && FILES.iter().any(|f| f.eq_ignore_ascii_case(e)))
}

/// The file `![[name]]` or `[[name]]` names, when its extension says it is one no page is (`FILES`, a picture).
pub fn names_file(name: &str) -> bool {
    let ext = name.trim().rsplit_once('.').filter(|(s, _)| !s.is_empty()).map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    FILES.contains(&ext.as_str()) || matches!(ext.as_str(), "jpeg" | "jpg" | "png" | "gif" | "webp" | "bmp")
}

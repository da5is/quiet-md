//! `quiet routes` and `quiet vault check` over a copy of the made-up vault (crates/core/tests/fixtures/
//! vault-routing): what they say, and that not a byte of it changes.

use fdl_core::api::util::vfs::TestDir;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Output};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() { copy(&src, &dst) } else { std::fs::copy(&src, &dst).unwrap(); }
    }
}
fn tree(dir: &Path, out: &mut BTreeMap<std::path::PathBuf, Vec<u8>>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() { out.insert(p.clone(), vec![]); tree(&p, out) } else { out.insert(p.clone(), std::fs::read(&p).unwrap()); }
    }
}
fn all(dir: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> { let mut out = BTreeMap::new(); tree(dir, &mut out); out }

/// A copy of the vault, and beside it a home of its own for what Quiet keeps on this computer.
fn vault() -> (TestDir, std::path::PathBuf) {
    let dir = TestDir::inside("quiet-cli-vault", "vault");
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/tests/fixtures/vault-routing"), &dir);
    let home = dir.with_file_name("home");
    std::fs::create_dir_all(&home).unwrap();
    (dir, home)
}
fn quiet(home: &Path, args: &[&str]) -> Output { Command::new(env!("CARGO_BIN_EXE_quiet")).env("QUIET_NO_TELEMETRY", "1").env("QUIET_MD_HOME", home).args(args).output().unwrap() }
fn text(o: &Output) -> String { String::from_utf8_lossy(&o.stdout).into_owned() }

#[test]
fn routes_lists_what_is_sent_to_a_page_and_changes_nothing() {
    let (dir, home) = vault();
    let before = all(&dir);
    let lib = dir.to_str().unwrap();
    let o = quiet(&home, &["--library", lib, "routes", "Alpha", "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!((v["path"].as_str(), v["routed"].as_array().unwrap().len(), v["mentions"].as_array().unwrap().len(), v["embeds"].as_array().unwrap().len()), (Some("topics/Alpha.md"), 15, 4, 1));
    let c = &v["routed"][3];
    assert_eq!((c["source"].as_str(), c["date"].as_str(), c["lines"].to_string(), c["level"].as_u64()), (Some("dailynotes/2026-01/2026-01-05.md"), Some("2026-01-05"), "[15,19]".into(), Some(2)));
    assert_eq!((c["text"].as_str(), c["under"].to_string(), c["with"].to_string()), (Some("Alpha - Beta Plan"), "[\"2026-01-05\"]".into(), "[\"topics/Beta Plan.md\"]".into()));
    let o = text(&quiet(&home, &["--library", lib, "routes", "topics/Alpha.md"]));
    assert!(o.contains("sent here: 15\n") && o.contains("  2026-01-05  dailynotes/2026-01/2026-01-05.md:15-19  2026-01-05 › ## Alpha - Beta Plan  (with topics/Beta Plan.md)\n"), "{o}");
    let o = text(&quiet(&home, &["--library", lib, "routes", "topics/Same.md"]));
    assert!(o.contains("(ambiguous: pages/Same.md, topics/Same.md)"), "{o}");
    let o = quiet(&home, &["--library", lib, "run", "-e", "return lib.doc('topics/Alpha.md').routes().routed.length"]);
    assert_eq!(text(&o).trim(), "15", "{}", String::from_utf8_lossy(&o.stderr));
    assert!(before == all(&dir));
}

#[test]
fn routes_are_a_vaults_only() {
    let dir = TestDir::inside("quiet-cli-vault", "plain");
    let mut s = fdl_core::api::library::Store::open_at(dir.to_path_buf()).unwrap();
    s.create_markdown_in(&Default::default(), "", None).unwrap();
    let page = s.list()[0].meta.rel.clone();
    let o = quiet(&dir.with_file_name("home"), &["--library", dir.to_str().unwrap(), "routes", &page]);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("no_vault"), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn vault_check_reports_and_writes_no_file() {
    let (dir, home) = vault();
    let before = all(&dir);
    let lib = dir.to_str().unwrap();
    let o = quiet(&home, &["vault", "check", lib]);
    let t = text(&o);
    assert_eq!(o.status.code(), Some(1), "{t}");
    assert!(t.contains("problems: 3\n") && t.contains("conflict copy   dailynotes/2026-01/2026-01-05-LAPTOP.md  of dailynotes/2026-01/2026-01-05.md\n") && t.contains("ambiguous link  pages/Syntax.md:26  [[twin.png]]: attachments/twin.png, pages/attachments/twin.png\n"), "{t}");
    assert!(t.contains("no such file    pages/Syntax.md:26  [[SKILL]]\n"), "{t}");
    let v: serde_json::Value = serde_json::from_slice(&quiet(&home, &["vault", "check", dir.join("pages").to_str().unwrap(), "--json"]).stdout).unwrap();
    assert_eq!((v["problems"].as_u64(), v["vaults"][0]["issues"][0]["code"].as_str(), v["vaults"][0]["issues"][0]["problem"].as_bool()), (Some(3), Some("conflict_copy"), Some(true)));
    assert!(before == all(&dir));
    assert!(all(&home).keys().all(|p| p.is_dir()), "nor a file about it in this computer's data");
    // What is left without the problems: a link to a page not made yet is none.
    std::fs::remove_file(dir.join("dailynotes/2026-01/2026-01-05-LAPTOP.md")).unwrap();
    std::fs::remove_file(dir.join("pages/Same.md")).unwrap();
    std::fs::remove_file(dir.join("attachments/twin.png")).unwrap();
    let o = quiet(&home, &["--library", lib, "vault", "check"]);
    assert!(o.status.success() && text(&o).contains("problems: 0\nto know: 1\n"), "{}", text(&o));
    assert_eq!(quiet(&home, &["vault", "check", home.to_str().unwrap()]).status.code(), Some(1), "no vault");
    assert_eq!(quiet(&home, &["vault", "fix"]).status.code(), Some(2));
}

/// `quiet lint`: a diff by default, nothing written until `--apply`, then only that note and only how it is written.
#[test]
fn lint_shows_before_it_writes() {
    let (dir, home) = vault();
    let page = dir.join("pages/Loose.md");
    std::fs::write(&page, "# Loose\nwords \n\n\n\n* one\n#### [[Alpha]]\nhttps://e.com").unwrap();
    let lib = dir.to_str().unwrap();
    let before = all(&dir);
    let run = |args: &[&str]| quiet(&home, &[&["--library", lib, "lint", "pages/Loose.md"], args].concat());
    let o = run(&[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = text(&o);
    assert!(t.contains("-words \n+\n+words\n") && t.contains("+<https://e.com>\n") && t.contains("trailing-spaces") && t.contains("pages/Loose.md:7  heading level 4") && t.ends_with("would change; --apply writes it\n"), "{t}");
    let o = run(&["--check"]);
    assert!(o.status.code() == Some(1) && !text(&o).contains("+words"), "{}", text(&o));
    let v: serde_json::Value = serde_json::from_slice(&run(&["--levels", "--json"]).stdout).unwrap();
    assert_eq!((v["changed"].as_bool(), v["applied"].as_bool(), v["rules"]["header-increment"].as_u64()), (Some(true), Some(false), Some(1)));
    for bad in [&["--check", "--apply"][..], &["pages/Plan.md"]] { assert_eq!(run(bad).status.code(), Some(2)); }
    assert!(!quiet(&home, &["--library", lib, "lint", "pages", "--apply"]).status.success(), "a folder");
    assert!(before == all(&dir), "nothing is written by looking");

    assert!(text(&run(&["--apply"])).contains("linted"));
    let now = std::fs::read_to_string(&page).unwrap();
    assert_eq!(now, "# Loose\n\nwords\n\n* one\n\n#### [[Alpha]]\n\n<https://e.com>\n");
    assert!(run(&["--check"]).status.success());
    assert!(run(&["--levels", "--apply"]).status.success());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), now.replace("####", "##"));
    let mut after = all(&dir);
    after.insert(page.clone(), before[&page].clone());
    assert!(before == after, "that note and no other file");
    // An empty topic stays empty.
    assert!(quiet(&home, &["--library", lib, "lint", "topics/Alpha.md", "--apply"]).status.success());
    assert_eq!(std::fs::metadata(dir.join("topics/Alpha.md")).unwrap().len(), 0);
}

/// Where notes name a page without linking to it, and what a link there would make of the line; no file changes.
#[test]
fn mentions_are_shown_and_nothing_is_linked() {
    let (dir, home) = vault();
    let lib = dir.to_str().unwrap();
    std::fs::write(dir.join("pages/Loose.md"), "# Loose ends\n\nAsk ALPHA about it, not [[Alpha]] or `Alpha`.\n\n- alpha again\n").unwrap();
    let before = all(&dir);
    let o = quiet(&home, &["--library", lib, "mentions", "Alpha", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&text(&o)).unwrap();
    let at: Vec<_> = v["places"].as_array().unwrap().iter().filter(|p| p["source"].as_str().unwrap().contains("Loose")).map(|p| (p["line"].as_u64().unwrap(), p["linked"].as_str().unwrap().to_string(), p["role"].as_str().unwrap().to_string())).collect();
    assert_eq!(at, [(3, "Ask [[Alpha|ALPHA]] about it, not [[Alpha]] or `Alpha`.".into(), "mention".into()), (5, "- [[Alpha|alpha]] again".to_string(), "item".to_string())]);
    assert!(text(&quiet(&home, &["--library", lib, "mentions", "topics/Alpha.md"])).contains("(linked, it sends the item)"));
    assert!(before == all(&dir));
}

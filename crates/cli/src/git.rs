//! A synced folder's changes as Git (docs/design/history-and-sync.md §6):
//! `quiet export --git DEST [--in FOLDER]` and `quiet sync mirror`, from the commits the
//! cloud keeps. Run again on the same DEST, it appends what is new.

use std::path::{Path, PathBuf};

use fdl_core::api::sync::git_export::{self, Options, Source};
use fdl_core::api::sync::git_push::Pushed;
use fdl_core::api::sync::mirror;
use fdl_core::api::sync::cloud::history::CloudHistory;
use fdl_core::api::sync::cloud::local::{self, Home};
use fdl_core::api::sync::remote::{Gh, GhStatus};
use fdl_core::api::library::top_folders::TopFolders;
use serde_json::{Value, json};

use crate::Args;
use crate::fail::{R, fail};
use crate::sync::{api, name_of, run};

fn io(e: anyhow::Error) -> crate::fail::Fail { crate::fail::Fail::from(e) }

/// What gh said, as an error an agent can act on; never the token.
fn gh_err(e: fdl_core::api::sync::remote::Error) -> crate::fail::Fail { fail("gh", format!("{e}")).hint("`gh auth status` shows what gh thinks") }

/// `NAME` or `OWNER/NAME` as the account's own `owner/name` and its push address. A repository of
/// another account is refused: gh mirrors to what the person signed in owns.
fn own_repo(login: &str, repo: &str) -> R<(String, String)> {
    let full = if repo.contains('/') { repo.to_string() } else { format!("{login}/{repo}") };
    let (owner, name) = full.split_once('/').ok_or_else(|| bad_repo(&full))?;
    // Nothing that is not an ordinary repository name: no second path, no leading dash, no dots alone.
    let plain = |s: &str| !s.is_empty() && s.len() <= 100 && !matches!(s, "." | "..") && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    if !plain(owner) || !plain(name) { return Err(bad_repo(&full)) }
    if owner != login { return Err(fail("bad_args", format!("{full} is not under {login}")).hint("gh mirrors to a repository of the account signed in")) }
    let url = mirror::normalize(&format!("https://github.com/{owner}/{name}")).map_err(|e| fail("bad_args", e.to_string()))?;
    Ok((format!("{owner}/{name}"), url))
}

fn bad_repo(full: &str) -> crate::fail::Fail { fail("bad_args", format!("not a repository: {full:?}")).hint("--repo OWNER/NAME, or a bare NAME under your own account") }

/// A folder's commits: the cloud's ("cloud").
fn source_for(home: &Home, key: &str, path: &Path) -> R<(&'static str, Box<dyn Source>)> {
    let Some(l) = home.load().folders.into_iter().find(|l| l.key == key) else {
        return Err(fail("not_synced", format!("{} doesn't sync: there are no commits to export", name_of(path))).hint("`quiet sync on FOLDER` syncs it; they start then"))
    };
    let r = run(home)?;
    Ok(("cloud", Box::new(CloudHistory::new(&r, api(home), &l.library, Some(l.path.clone())).map_err(|e| fail("locked", e.to_string()))?)))
}

fn export_one(home: &Home, key: &str, path: &Path, dest: &Path) -> R<Value> {
    let (from, src) = source_for(home, key, path)?;
    let o = git_export::export(&*src, dest, &Options::default()).map_err(io)?;
    Ok(json!({ "folder": name_of(path), "from": from, "to": dest, "added": o.added, "incomplete": o.incomplete.len(), "head": o.head, "kept": o.kept }))
}

/// The top-level folders `--in` names (all without it): (key, path).
fn picked(only: Option<&str>) -> R<Vec<(String, PathBuf)>> {
    let (entries, _) = TopFolders::entries();
    let v: Vec<(String, PathBuf)> = entries.into_iter().filter(|e| only.is_none_or(|o| e.key == o || name_of(&e.path).eq_ignore_ascii_case(o.trim_end_matches(['/', '\\'])))).map(|e| (e.key, e.path)).collect();
    if v.is_empty() { return Err(fail("not_found", format!("no folder {:?}", only.unwrap_or(""))).hint("`quiet folders` lists them")) }
    Ok(v)
}

fn place(home: &Home) -> mirror::Place { mirror::place_in(&home.dir(), home.keychain()) }

/// Push `key`'s mirror now; a line for the output.
fn mirror_one(home: &Home, key: &str, path: &Path, force: bool) -> R<Value> {
    let p = place(home);
    let m = p.get(key).ok_or_else(|| fail("not_found", format!("{} has no mirror", name_of(path))).hint("`quiet sync mirror URL --in FOLDER` sets one"))?;
    let (_, src) = source_for(home, key, path)?;
    let http = local::http_for(&m.url, None);
    let r = p.run(key, &*src, &*http, force).map_err(|e| {
        if e.downcast_ref::<fdl_core::api::sync::git_push::Diverged>().is_some() { fail("diverged", format!("{e}")).hint("someone else pushed to that branch: `--branch NAME` mirrors to another one, `--force` overwrites it") } else if e.downcast_ref::<fdl_core::api::sync::git_export::OtherHistory>().is_some() { fail("other_history", format!("{} now has another history than the one mirrored ({e})", name_of(path))).hint("`--force` starts the mirror over and overwrites the remote branch; `--branch NAME` mirrors to another one") } else { io(e) }
    })?;
    let pushed = match &r.pushed { Pushed::UpToDate => json!("up to date"), Pushed::Moved { objects, bytes, .. } => json!({ "objects": objects, "bytes": bytes }) };
    Ok(json!({ "folder": name_of(path), "url": m.url, "branch": m.branch, "added": r.added, "incomplete": r.incomplete, "too_big": r.too_big, "pushed": pushed }))
}

fn mirror_line(v: &Value) -> String {
    let mut s = format!("{}\t{} ({})\t", v["folder"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""), v["branch"].as_str().unwrap_or(""));
    s += &match &v["pushed"] { Value::String(t) => t.clone(), p => if v["added"].as_u64().unwrap_or(0) > 0 { format!("pushed {} new commits ({} objects)", v["added"], p["objects"]) } else { format!("pushed ({} objects)", p["objects"]) } };
    s += "\n";
    for b in v["too_big"].as_array().into_iter().flatten() { s += &format!("  left out (over 100 MB): {}\n", b[0].as_str().unwrap_or("")); }
    s
}

/// After `quiet sync now`: each synced folder with a mirror pushes, at most every 10 seconds.
pub fn mirror_after_sync(home: &Home, keys: &[String], out: &mut String) {
    let p = place(home);
    for (key, path) in picked(None).unwrap_or_default() {
        if !keys.contains(&key) { continue }
        let Some(m) = p.get(&key) else { continue };
        if fdl_core::api::util::time::now_ms().saturating_sub(m.pushed_at) < mirror::MIN_INTERVAL_MS { continue }
        match mirror_one(home, &key, &path, false) {
            Ok(v) => *out += &mirror_line(&v),
            Err(f) => *out += &format!("{}\tmirror: {}\n", name_of(&path), f.message),
        }
    }
}

/// `quiet sync mirror [URL] [--in FOLDER] [--branch B] [--token -] [--repo OWNER/NAME] [--create NAME] [--now] [--off] [--force]`.
pub fn mirror(home: &Home, a: &Args, out: &mut String) -> R<()> {
    let p = place(home);
    let json_out = a.has("json");
    let url = a.pos.get(1);
    if a.has("off") {
        let mut gone = vec![];
        for (key, path) in picked(a.get("in"))? { if p.get(&key).is_some() { p.remove(&key).map_err(io)?; gone.push(name_of(&path)) } }
        *out += &if json_out { format!("{}\n", json!({ "off": gone })) } else if gone.is_empty() { "no mirror to turn off\n".into() } else { format!("stopped mirroring {} (the remote is left as it is)\n", gone.join(", ")) };
        return Ok(())
    }
    // `--repo` / `--create`: the GitHub CLI names the repository and keeps the credential.
    let by_gh = a.get("repo").is_some() || a.get("create").is_some();
    if url.is_some() && by_gh { return Err(fail("usage", "say the repository once: a URL, or --repo / --create").hint("`quiet sync mirror --in FOLDER --repo me/notes`")) }
    if !by_gh && url.is_none() && a.get("token").is_some() { return Err(fail("usage", "--token goes with the repository: URL --token -").hint("`quiet sync mirror URL --in FOLDER --token -`")) }
    if by_gh {
        let folders = picked(a.get("in"))?;
        if folders.len() > 1 { return Err(fail("usage", "say which folder: --in FOLDER").hint("one remote repository per folder")) }
        let (key, path) = &folders[0];
        let gh = Gh::system();
        // The credential is gh's; a URL or --token beside it would ask for a second one.
        match (gh.status().map_err(gh_err)?, a.get("token")) {
            (GhStatus::Missing, _) => return Err(fail("gh_missing", "GitHub CLI (gh) is not installed").hint("`quiet sync mirror URL --in FOLDER --token -` mirrors without it; https://cli.github.com installs it")),
            (GhStatus::SignedOut, _) => return Err(fail("gh_signed_out", "gh is not signed in to github.com").hint("`gh auth login --hostname github.com --git-protocol https --web`, then run this again")),
            (GhStatus::Ready, Some(_)) => return Err(fail("bad_args", "gh signs in for you: --token would be a second credential").hint("drop --token, or drop --repo / --create")),
            (GhStatus::Ready, None) => {}
        }
        // The name is checked before anything is created, so a bad one leaves no repository behind.
        let login = gh.login().map_err(gh_err)?;
        let asked = a.get("repo").or(a.get("create")).ok_or_else(|| fail("usage", "say one of --repo and --create"))?;
        if a.get("repo").is_some() && a.get("create").is_some() { return Err(fail("usage", "say one of --repo and --create").hint("--repo takes one you have, --create makes a new private one")) }
        let (full, url) = own_repo(&login, asked)?;
        if a.get("create").is_some() { gh.create_private(asked).map_err(gh_err)?; }
        // gh can give a token now; each push asks it again, so none is copied (a kept one for this address goes).
        gh.token().map_err(gh_err)?;
        p.forget_token(&url);
        let branch = a.get("branch").unwrap_or("main").to_string();
        let old = p.get(key);
        let keep = old.as_ref().is_some_and(|o| o.url == url && o.branch == branch);
        if !keep { let _ = std::fs::remove_dir_all(home.dir().join("mirrors").join(key).join("repo.git")); }
        p.save(key, &mirror::Mirror { url: url.clone(), branch, gh: true, ..old.filter(|_| keep).unwrap_or_default() }).map_err(io)?;
        let v = mirror_one(home, key, path, a.has("force"))?;
        *out += &if json_out { format!("{}\n", json!({ "gh": login, "repo": full, "mirror": v })) } else { format!("gh: {full} (as {login})\n") + &mirror_line(&v) };
        return Ok(())
    }
    if let Some(url) = url {
        let url = mirror::normalize(url).map_err(|e| fail("bad_args", e.to_string()))?;
        let folders = picked(a.get("in"))?;
        if folders.len() > 1 { return Err(fail("usage", "say which folder: --in FOLDER").hint("one remote repository per folder")) }
        let (key, path) = &folders[0];
        // The token: from stdin (`--token -`) or QUIET_MIRROR_TOKEN, never on the command line.
        let token = match a.get("token") {
            Some("-") => { let mut t = String::new(); std::io::stdin().read_line(&mut t).map_err(|e| fail("io", e.to_string()))?; Some(t.trim().to_string()) }
            Some(_) => return Err(fail("bad_args", "--token takes - (read it from stdin), not the token itself").hint("echo \"$TOKEN\" | quiet sync mirror URL --token -, or set QUIET_MIRROR_TOKEN")),
            None => std::env::var("QUIET_MIRROR_TOKEN").ok().filter(|t| !t.is_empty()),
        };
        if let Some(t) = token { p.set_token(&url, &t).map_err(io)?; }
        let branch = a.get("branch").unwrap_or("main").to_string();
        let old = p.get(key);
        let keep = old.as_ref().is_some_and(|o| o.url == url && o.branch == branch);
        if !keep { let _ = std::fs::remove_dir_all(home.dir().join("mirrors").join(key).join("repo.git")); }
        p.save(key, &mirror::Mirror { url: url.clone(), branch, gh: false, ..old.filter(|_| keep).unwrap_or_default() }).map_err(io)?;
        let v = mirror_one(home, key, path, a.has("force"))?;
        *out += &if json_out { format!("{v}\n") } else { mirror_line(&v) };
        return Ok(())
    }
    if a.has("now") {
        let mut all = vec![];
        for (key, path) in picked(a.get("in"))? { if p.get(&key).is_some() { all.push(mirror_one(home, &key, &path, a.has("force"))?) } }
        *out += &if json_out { format!("{}\n", json!(all)) } else if all.is_empty() { "no folder has a mirror (`quiet sync mirror URL --in FOLDER`)\n".into() } else { all.iter().map(mirror_line).collect() };
        return Ok(())
    }
    let names: std::collections::HashMap<String, String> = picked(None).unwrap_or_default().into_iter().map(|(k, p)| (k, name_of(&p))).collect();
    let list: Vec<Value> = p.all().into_iter().map(|(k, m)| json!({ "folder": names.get(&k).cloned().unwrap_or(k), "url": m.url, "branch": m.branch, "pushed_at": m.pushed_at, "head": m.head })).collect();
    if json_out { *out += &format!("{}\n", json!(list)); return Ok(()) }
    if list.is_empty() { *out += "no folder has a mirror (`quiet sync mirror URL --in FOLDER`)\n"; }
    for v in list { *out += &format!("{}\t{} ({})\n", v["folder"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""), v["branch"].as_str().unwrap_or("")); }
    Ok(())
}

pub fn export_git(a: &Args, out: &mut String) -> R<()> {
    let dest = PathBuf::from(a.get("git").unwrap_or_default());
    let dest = std::path::absolute(&dest).map_err(|e| fail("bad_args", e.to_string()))?;
    let home = Home::new();
    let picked = picked(a.get("in"))?;
    // One folder: DEST is its repository; several: one repository each, DEST/<name>.
    let mut done = vec![];
    let mut failed = vec![];
    for (key, path) in &picked {
        let to = if picked.len() == 1 { dest.clone() } else { dest.join(name_of(path)) };
        match export_one(&home, key, path, &to) {
            Ok(v) => done.push(v),
            Err(f) if picked.len() > 1 => failed.push(json!({ "folder": name_of(path), "error": f.message })),
            Err(f) => return Err(f),
        }
    }
    if a.has("json") { *out += &format!("{}\n", json!({ "exported": done, "failed": failed })); return Ok(()) }
    for v in &done {
        let skipped = v["incomplete"].as_u64().unwrap_or(0);
        *out += &format!("{}\t{}\t{} new commits{}\n", v["folder"].as_str().unwrap_or(""), v["to"].as_str().unwrap_or(""), v["added"], if skipped > 0 { format!(" ({skipped} older versions left out: their contents are gone)") } else { String::new() });
        for k in v["kept"].as_array().into_iter().flatten() { *out += &format!("  kept as you changed it: {}\n", k.as_str().unwrap_or("")); }
    }
    for f in &failed { *out += &format!("{}\tnot exported: {}\n", f["folder"].as_str().unwrap_or(""), f["error"].as_str().unwrap_or("")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::own_repo;

    /// A bare name lands under the account signed in; an owner of one's own is taken as is.
    #[test]
    fn a_bare_name_is_under_the_account_signed_in() {
        let (full, url) = own_repo("octocat", "notes").unwrap();
        assert_eq!(full, "octocat/notes");
        assert_eq!(url, "https://github.com/octocat/notes.git");
        assert_eq!(own_repo("octocat", "octocat/notes").unwrap(), (full, url));
    }

    /// Only what the person signed in owns: nothing else is a mirror target.
    #[test]
    fn another_accounts_repository_is_refused() {
        let e = own_repo("octocat", "torvalds/linux").unwrap_err();
        assert_eq!(e.code, "bad_args");
        assert!(e.message.contains("torvalds/linux"), "{}", e.message);
    }

    /// Not a repository name at all: no address is made of it.
    #[test]
    fn a_malformed_name_makes_no_address() {
        for name in ["", "/notes", "octocat/", "a/b/c", "-x"] {
            assert!(own_repo("octocat", name).is_err(), "{name:?}");
        }
    }
}

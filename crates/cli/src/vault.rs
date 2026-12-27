//! An Obsidian vault from the command line: `quiet routes PAGE`, what is sent to a page and where it
//! is mentioned, and `quiet vault check`. Both only read (docs/design/obsidian-vault.md, 4 and 6.5).
//! `quiet lint PAGE` shows what the vault's Linter would change in one note, and writes it only when told to (6.4).

use std::path::{Path, PathBuf};

use fdl_core::api::library::library_paths::vault_of;
use fdl_core::api::library::lint::{fix_levels, follow, unified};
use fdl_core::api::library::top_folders::TopFolders;
use fdl_core::api::library::vault::{Card, Code, Report, Role, check};
use serde_json::{Value, json};

use crate::Args;
use crate::fail::{R, fail};
use crate::session::Session;

impl Session {
    pub(crate) fn routes(&mut self, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let Some(id) = self.docs[i].id.clone() else { return Err(fail("not_found", format!("{} is not written yet: nothing is sent to it", self.docs[i].path))) };
        let t = self.lib_of(&id)?.topic(&id).ok_or_else(|| fail("no_vault", "links send sections to a page only in an Obsidian vault (a folder with `.obsidian/`), and only to a Markdown page").hint("`quiet links DOC` shows the mentions of any document"))?;
        // A page of the vault as the other commands name it; one that is not in this library, by its path in the vault.
        let name = |p: &String| t.ids.get(p).and_then(|i| self.entry_by_id(i)).map_or_else(|| p.clone(), |e| self.label(e));
        let names = |l: &[String]| l.iter().map(name).collect::<Vec<_>>();
        let card = |c: &Card| {
            let (role, level) = match c.route.role { Role::Heading { level } => ("heading", Some(level)), Role::Item => ("item", None), Role::Mention => ("mention", None), Role::Embed => ("embed", None) };
            let r = &c.route;
            json!({ "source": name(&c.source), "date": c.date.map(|d| d.to_string()), "role": role, "level": level, "text": r.scope.text, "under": r.scope.crumbs, "lines": [r.lines.0, r.lines.1],
                "anchor": r.anchor, "alias": r.alias, "with": names(&c.with), "ambiguous": names(&c.ambiguous) })
        };
        let cards = |l: &[Card]| l.iter().map(card).collect::<Vec<_>>();
        Ok(json!({ "path": name(&t.path), "vault": t.vault.display().to_string(), "routed": cards(&t.topic.routed), "mentions": cards(&t.topic.mentions), "embeds": cards(&t.topic.embeds), "unread": t.unread, "whole": t.whole }))
    }

    /// Where the vault's notes name the page without a link, and each line as linking it would make it. Nothing is written.
    pub(crate) fn mentions(&mut self, a: &Value) -> R<Value> {
        let i = self.doc_arg(a)?;
        let Some(id) = self.docs[i].id.clone() else { return Err(fail("not_found", format!("{} is not written yet", self.docs[i].path))) };
        let store = self.lib_of(&id)?;
        let m = store.links_job(&id).and_then(|j| j.unlinked()).ok_or_else(|| fail("no_vault", "a page's name is looked for only in an Obsidian vault (a folder with `.obsidian/`), and only a Markdown page's"))?;
        let linked: Vec<_> = m.places.iter().map(|p| store.preview_link(&id, p)).collect();
        let name = |p: &str, id: &str| self.entry_by_id(id).map_or_else(|| p.to_string(), |e| self.label(e));
        let places: Vec<Value> = m.places.iter().zip(&linked).map(|(p, l)| json!({ "source": name(&p.source, &p.id), "date": p.date.map(|d| d.to_string()), "line": p.spot.line, "text": p.spot.text, "words": &p.spot.text[p.spot.at.clone()],
            "linked": l.as_ref().map(|l| &l.after), "role": l.as_ref().map(|l| match l.role { Role::Heading { .. } => "heading", Role::Item => "item", _ => "mention" }) })).collect();
        Ok(json!({ "path": name(&m.path, &id), "name": m.name, "places": places, "unread": m.unread }))
    }
}

/// `quiet lint PAGE [--check | --diff | --apply] [--levels]`: one note, never a folder of them.
pub fn lint(s: &mut Session, a: &Args, out: &mut String) -> R<()> {
    let (check, apply) = (a.has("check"), a.has("apply"));
    if a.pos.len() != 1 || [check, apply, a.has("diff")].iter().filter(|f| **f).count() > 1 { return Err(fail("usage", "quiet lint PAGE [--check | --diff | --apply] [--levels] [--json]").hint("one page at a time: read the diff, then --apply")) }
    let i = s.doc_arg(&json!({ "doc": a.pos[0] }))?;
    let (path, id) = (s.docs[i].path.clone(), s.docs[i].id.clone());
    let id = id.ok_or_else(|| fail("not_found", format!("{path} is not written yet")))?;
    let doc = s.docs[i].doc.clone();
    let store = s.lib_of(&id)?;
    if let Err(e) = store.lint_settings(&id) { return Err(fail("linter_settings", format!("{e}; nothing was linted")).hint("they may be cut short by a sync: open the Linter's settings in Obsidian, or try again later")) }
    let job = store.lint_job(&id, true, &[]).ok_or_else(|| fail("no_vault", format!("{path} is not a Markdown page of an Obsidian vault its Linter covers")).hint("a vault is a folder with `.obsidian/` in it; `foldersToIgnore` in the Linter's settings leaves folders out"))?;
    let mut l = job.run();
    if let Some(why) = l.refused { return Err(fail("refused", format!("{path}: linted, it would {}; nothing was changed", if json!(why) == "routes" { "send other sections to other pages" } else { "read differently" }))) }
    let mut diff = unified(job.text().trim_start_matches('\u{feff}'), &l.changes, 3);
    let mut by: std::collections::BTreeMap<String, usize> = Default::default();
    for r in l.changes.iter().flat_map(|c| &c.rules) { *by.entry(r.id().into()).or_default() += 1; }
    if a.has("levels") {
        let f = fix_levels(&l.text);
        if !f.changes.is_empty() {
            // (after the rest: its lines are the linted note's)
            diff += &unified(l.text.trim_start_matches('\u{feff}'), &f.changes, 0);
            by.insert("header-increment".into(), f.changes.len());
            l.changes.extend(f.changes);
            l.text = f.text;
        }
    }
    let changed = l.text != job.text();
    if apply && changed {
        let blocks = follow(&doc.blocks, job.text(), &l.text).ok_or_else(|| fail("refused", format!("{path}: linted, it would read differently; nothing was changed")))?;
        let store = s.lib_of(&id)?;
        store.respell(&id, &l.text);
        store.save_editor(&id, &fdl_core::api::doc::model::Document { blocks, ..doc }).map_err(|e| crate::fail::Fail::at(e, &path))?;
    }
    if a.has("json") {
        *out += &format!("{}\n", json!({ "path": path, "changed": changed, "applied": apply && changed, "rules": by, "changes": l.changes, "jumps": l.jumps, "diff": diff }));
    } else {
        if !check && !diff.is_empty() { *out += &format!("--- {path}\n+++ {path}\n{diff}"); }
        for (r, n) in &by { *out += &format!("{r:<40} {n}\n"); }
        if !a.has("levels") { for j in &l.jumps { *out += &format!("{path}:{}  heading level {} under one it should be {} under: {}\n", j.line, j.level, j.to, j.text); } }
        *out += &match (changed, apply) { (false, _) => format!("{path}: nothing to change\n"), (true, true) => format!("{path}: linted\n"), (true, false) => format!("{path}: would change; --apply writes it\n") };
    }
    if check && changed { return Err(fail("problems", format!("{path} is not as its vault's Linter has notes"))) }
    Ok(())
}

/// The vaults to look through: the one PATH (or `--library`) is in, else those of the folders Quiet has open.
fn vaults(a: &Args) -> R<Vec<PathBuf>> {
    let of = |p: &str| {
        let p = Path::new(p).canonicalize().map(fdl_core::api::util::vfs::plain).map_err(|e| fail("not_found", format!("{p}: {e}")))?;
        vault_of(&p).ok_or_else(|| fail("no_vault", format!("{} is in no Obsidian vault", p.display())).hint("a vault is a folder with `.obsidian/` in it"))
    };
    if let Some(p) = a.pos.get(1).map(String::as_str).or(a.get("library")) { return Ok(vec![of(p)?]) }
    let mut all: Vec<PathBuf> = TopFolders::entries().0.iter().filter_map(|e| vault_of(&e.path)).collect();
    all.sort();
    all.dedup();
    if all.is_empty() { return Err(fail("no_vault", "none of the folders Quiet has open is in an Obsidian vault").hint("quiet vault check PATH looks through one that is not open")); }
    Ok(all)
}

/// `quiet vault check [PATH]`: opens no library, so nothing about the vault is written anywhere.
pub fn vault(a: &Args, out: &mut String) -> R<()> {
    match a.pos.first().map(String::as_str) {
        Some("check") if a.pos.len() <= 2 => {}
        _ => return Err(fail("usage", "quiet vault check [PATH] [--json]")),
    }
    let reports: Vec<Report> = vaults(a)?.iter().map(|v| check(v)).collect();
    let problems: usize = reports.iter().map(Report::problems).sum();
    if a.has("json") {
        let v: Vec<Value> = reports.iter().map(|r| {
            let mut v = json!(r);
            v["problems"] = json!(r.problems());
            for (j, i) in v["issues"].as_array_mut().into_iter().flatten().zip(&r.issues) { j["problem"] = json!(i.code.is_problem()); }
            v
        }).collect();
        *out += &format!("{}\n", json!({ "vaults": v, "problems": problems }));
    } else { for r in &reports { *out += &text(r); } }
    if problems > 0 { return Err(fail("problems", format!("{problems} problem{} in the vault", if problems == 1 { "" } else { "s" })).hint("nothing was changed; `quiet help vault` says what each is")); }
    Ok(())
}

fn text(r: &Report) -> String {
    let mut o = format!("{}\n{} notes of {} files; {} sections and items sent to a page, {} mentions\n", r.vault.display(), r.notes, r.files, r.routes, r.mentions);
    for (problem, title) in [(true, "problems"), (false, "to know")] {
        let of: Vec<_> = r.issues.iter().filter(|i| i.code.is_problem() == problem).collect();
        o += &format!("{title}: {}\n", of.len());
        for i in of {
            let at = if i.line > 0 { format!("{}:{}", i.path, i.line) } else { i.path.clone() };
            let others = i.others.join(", ");
            o += &match i.code {
                Code::ConflictCopy => format!("  conflict copy   {at}  of {others}\n"),
                Code::AmbiguousLink => format!("  ambiguous link  {at}  [[{}]]: {others}\n", i.what),
                Code::Unreadable => format!("  unreadable      {at}  {}\n", i.what),
                Code::OnlineOnly => format!("  online only     {at}\n"),
                Code::NotByteForByte => format!("  not kept as is  {at}\n"),
                Code::Incomplete => format!("  not all seen    {}\n", i.what),
                Code::MaybeCopy => format!("  maybe a copy    {at}  of {others}\n"),
                Code::SameName => format!("  same name       {at}, {others}\n"),
                Code::UnresolvedLink => format!("  no such file    {at}  [[{}]]\n", i.what),
            };
        }
    }
    o
}

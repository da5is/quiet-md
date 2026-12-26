//! An Obsidian vault from the command line: `quiet routes PAGE`, what is sent to a page and where it
//! is mentioned, and `quiet vault check`. Both only read (docs/design/obsidian-vault.md, 4 and 6.5).

use std::path::{Path, PathBuf};

use fdl_core::api::library::library_paths::vault_of;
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

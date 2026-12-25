//! 思源's 数据库 (attribute views, `storage/av/<id>.json`; kernel/av in
//! siyuan-note/siyuan) as 数据表: each database a table, databases related to
//! each other one file (a 关联 points within its file), a row bound to an
//! imported document a 笔记 to it. Fields, options, views (columns, widths,
//! 筛选, 排序, 分组, 统计) carry over where Quiet has the same thing; what
//! has none is the nearest one and is counted in [`Report::table_losses`].

use super::Report;
use crate::table::{self, field, Attachment, Base, Cond, DateFmt, DateRef, Field, FieldId, FieldOpts, FieldType, FilterOp, NumberStyle, RecId, Record, RowHeight, SelectOption, SortBy, Stat, Table, View, ViewKind, ViewOpts};
use crate::vfs::PathExt;
use serde_json::Value as Json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// One database file as read.
pub(super) struct Raw {
    pub id: String,
    pub json: Json,
}

/// Every database in `dirs` that `wanted` names, and those they relate to, in that order.
pub(super) fn load(dirs: &[PathBuf], wanted: &[String]) -> Vec<Raw> {
    let mut out: Vec<Raw> = vec![];
    let mut queue: Vec<String> = wanted.to_vec();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(id) = (!queue.is_empty()).then(|| queue.remove(0)) {
        if !seen.insert(id.clone()) { continue }
        let Some(json) = dirs.iter().map(|d| d.join(format!("{id}.json"))).find(|p| p.fs_is_file())
            .and_then(|p| crate::vfs::read(p).ok()).and_then(|b| serde_json::from_slice::<Json>(&b).ok()) else { continue };
        for k in keys(&json) { if let Some(to) = k["key"]["relation"]["avID"].as_str().filter(|s| !s.is_empty()) { queue.push(to.to_string()); } }
        out.push(Raw { id, json });
    }
    out
}

/// The databases in groups that relate to each other, each group in `raws`' order.
pub(super) fn groups(raws: &[Raw]) -> Vec<Vec<usize>> {
    let at: HashMap<&str, usize> = raws.iter().enumerate().map(|(i, r)| (r.id.as_str(), i)).collect();
    let mut group: Vec<usize> = (0..raws.len()).collect();
    fn root(g: &mut [usize], i: usize) -> usize { let mut r = i; while g[r] != r { r = g[r]; } g[i] = r; r }
    for (i, r) in raws.iter().enumerate() {
        for k in keys(&r.json) {
            if let Some(&j) = k["key"]["relation"]["avID"].as_str().and_then(|to| at.get(to)) {
                let (a, b) = (root(&mut group, i), root(&mut group, j));
                group[a.max(b)] = a.min(b);
            }
        }
    }
    let mut out: Vec<Vec<usize>> = vec![];
    let mut of: HashMap<usize, usize> = HashMap::new();
    for i in 0..raws.len() {
        let r = root(&mut group, i);
        match of.get(&r) { Some(&g) => out[g].push(i), None => { of.insert(r, out.len()); out.push(vec![i]); } }
    }
    out
}

/// Where a database went: its table's name, and its views' names by 思源 view id.
#[derive(Clone, Debug, Default)]
pub(super) struct Placed {
    pub table: String,
    pub views: HashMap<String, String>,
    /// The view the database showed last (`viewID`).
    pub current: String,
}

/// What the conversion needs from the import.
pub(super) struct Env<'a> {
    /// A bound row's document, by its 思源 id: (title, path from the library's top), if imported.
    pub doc: &'a dyn Fn(&str) -> Option<(String, String)>,
    /// A 思源 asset path (`assets/…`) copied into the library: its path from the library's top.
    pub asset: &'a mut dyn FnMut(&str) -> Option<String>,
    /// Where the file will be, from the library's top (笔记 cells are relative to it).
    pub file: String,
    /// The column naming a row's document.
    pub note: String,
    /// The column holding a date's end, after the date's name.
    pub end: String,
    /// The column holding an 附件 field's web links, after its name.
    pub links: String,
}

fn keys(json: &Json) -> &[Json] { json["keyValues"].as_array().map(Vec::as_slice).unwrap_or_default() }
fn s<'v>(v: &'v Json, k: &str) -> &'v str { v[k].as_str().unwrap_or_default() }

/// Local wall-clock milliseconds (what a 数据表 date holds) of unix milliseconds.
fn wall(ms: i64) -> i64 { ms + crate::time::local_offset() * 1000 }

fn lose(report: &mut Report, what: &str) { *report.table_losses.entry(what.to_string()).or_default() += 1; }

/// 思源's option colours `"1"`…`"14"` as slots of the ten tag colours.
fn slot(color: &str) -> u8 { color.parse::<u8>().ok().filter(|c| *c > 0).map_or(0, |c| (c - 1) % 10) }

/// A number format: plain, thousands, percent, or a currency (its symbol).
fn number_format(f: &str) -> (NumberStyle, Option<&'static str>) {
    let cur = match f {
        "USD" | "usDollar" => "$", "CNY" | "yuan" => "¥", "EUR" | "euro" => "€", "GBP" | "pound" => "£", "JPY" | "yen" => "¥", "RUB" | "ruble" => "₽",
        "INR" | "rupee" => "₹", "KRW" | "won" => "₩", "TRY" | "turkishLira" => "₺", "CAD" | "canadianDollar" => "C$", "CHF" | "franc" => "CHF",
        "THB" => "฿", "AUD" => "A$", "HKD" => "HK$", "TWD" => "NT$", "MOP" => "MOP$", "SGD" => "S$", "NZD" => "NZ$", "ILS" => "₪", "SKK" => "Sk",
        "commas" => return (NumberStyle::Thousands, None),
        "percent" => return (NumberStyle::Percent, None),
        _ => return (NumberStyle::Plain, None),
    };
    (NumberStyle::Thousands, Some(cur))
}

/// How the 数据表 kind of a 思源 field reads.
fn kind(key: &Json) -> FieldType {
    match s(key, "type") {
        "block" | "text" | "template" | "location" => FieldType::Text,
        "number" => if number_format(s(key, "numberFormat")).1.is_some() { FieldType::Currency } else { FieldType::Number },
        "date" => FieldType::Date,
        "select" => FieldType::SingleSelect,
        "mSelect" => FieldType::MultiSelect,
        "url" => FieldType::Url,
        "email" => FieldType::Email,
        "phone" => FieldType::Phone,
        "mAsset" => FieldType::Attachment,
        "created" => FieldType::CreatedTime,
        "updated" => FieldType::ModifiedTime,
        "checkbox" => FieldType::Checkbox,
        "relation" => FieldType::Link,
        "rollup" => FieldType::Lookup,
        "lineNumber" => FieldType::AutoNumber,
        _ => FieldType::Text,
    }
}

/// One table being made: the database it is, its fields by 思源 key id, its records by row id.
struct Draft {
    av: usize,
    t: usize,
    fields: HashMap<String, FieldId>,
    /// A date field's end column, by the date's key id; an 附件 field's links column.
    ends: HashMap<String, FieldId>,
    links: HashMap<String, FieldId>,
    note: Option<FieldId>,
    rows: HashMap<String, RecId>,
}

/// The databases `raws[group]` as one file's tables (in that order), each placed.
pub(super) fn build(raws: &[Raw], group: &[usize], env: &mut Env, report: &mut Report) -> (Base, HashMap<String, Placed>) {
    let mut base = Base::default();
    let now = field::now();
    let mut drafts: Vec<Draft> = vec![];
    // First every table with its fields and records, so 关联 and 查找引用 can name the others'.
    for &i in group {
        let json = &raws[i].json;
        let name = Some(s(json, "name").trim()).filter(|n| !n.is_empty()).unwrap_or("数据库");
        let tname = base.free_table_name(name, None);
        let mut t = Table { id: base.new_id(), name: tname, next_auto: 1, ..Default::default() };
        let mut d = Draft { av: i, t: base.tables.len(), fields: HashMap::new(), ends: HashMap::new(), links: HashMap::new(), note: None, rows: HashMap::new() };
        // The primary key leads (a table's first field is its title).
        let mut ks: Vec<&Json> = keys(json).iter().collect();
        ks.sort_by_key(|k| s(&k["key"], "type") != "block");
        let order: Vec<&str> = json["keyIDs"].as_array().map(|a| a.iter().filter_map(Json::as_str).collect()).unwrap_or_default();
        if !order.is_empty() { ks.sort_by_key(|k| (s(&k["key"], "type") != "block", order.iter().position(|o| *o == s(&k["key"], "id")).unwrap_or(usize::MAX))); }
        for k in &ks {
            let key = &k["key"];
            let ty = kind(key);
            let mut opts = field::default_opts(ty);
            let (style, cur) = number_format(s(key, "numberFormat"));
            if matches!(ty, FieldType::Number | FieldType::Currency) { opts.style = style; if let Some(c) = cur { opts.currency = c.into(); opts.style = NumberStyle::Plain; } }
            if ty.select() {
                for o in key["options"].as_array().into_iter().flatten() {
                    let n = s(o, "name");
                    if !n.is_empty() && !opts.options.iter().any(|x: &SelectOption| x.name == n) { opts.options.push(SelectOption { id: fresh(&mut base, &t), name: n.into(), color: slot(s(o, "color")) }); }
                }
            }
            if ty == FieldType::Date || ty.is_date() {
                opts.date = DateFmt::Dash;
                let vals = k["values"].as_array().into_iter().flatten();
                opts.time = match s(key, "type") {
                    "created" => key["created"]["includeTime"].as_bool().unwrap_or(true),
                    "updated" => key["updated"]["includeTime"].as_bool().unwrap_or(true),
                    _ => vals.clone().any(|v| v["date"]["isNotEmpty"].as_bool() != Some(false) && v["date"]["isNotTime"].as_bool() == Some(false)),
                };
            }
            match s(key, "type") {
                "template" => { lose(report, "template"); }
                "location" => { lose(report, "location"); }
                _ => {}
            }
            let fname = t.free_field_name(Some(s(key, "name").trim()).filter(|n| !n.is_empty()).unwrap_or("字段"), None);
            let desc = match s(key, "type") { "template" => s(key, "template").to_string(), _ => s(key, "desc").to_string() };
            let f = Field { id: fresh(&mut base, &t), name: fname.clone(), ty, opts, desc };
            d.fields.insert(s(key, "id").to_string(), f.id);
            t.fields.push(f);
            // A date with an end: the end in a column of its own, after it.
            if s(key, "type") == "date" && k["values"].as_array().into_iter().flatten().any(|v| v["date"]["hasEndDate"].as_bool() == Some(true)) {
                let mut eo = field::default_opts(FieldType::Date);
                eo.date = DateFmt::Dash;
                eo.time = t.fields.last().is_some_and(|f| f.opts.time);
                let e = Field { id: fresh(&mut base, &t), name: t.free_field_name(&format!("{fname}{}", env.end), None), ty: FieldType::Date, opts: eo, desc: String::new() };
                d.ends.insert(s(key, "id").to_string(), e.id);
                t.fields.push(e);
                lose(report, "date-range");
            }
            // Web links in an 附件 field: a 超链接 column after it (an attachment is a file).
            if s(key, "type") == "mAsset" && k["values"].as_array().into_iter().flatten().flat_map(|v| v["mAsset"].as_array().into_iter().flatten()).any(|a| s(a, "content").contains("://")) {
                let l = Field { id: fresh(&mut base, &t), name: t.free_field_name(&format!("{fname}{}", env.links), None), ty: FieldType::Text, opts: FieldOpts::default(), desc: String::new() };
                d.links.insert(s(key, "id").to_string(), l.id);
                t.fields.push(l);
                lose(report, "asset-link");
            }
        }
        // Rows: the database's own order (its current view's), then any it leaves out.
        let primary = ks.first().filter(|k| s(&k["key"], "type") == "block");
        let mut rows: Vec<String> = vec![];
        let view = current(json);
        for id in view.map(item_ids).unwrap_or_default() { if !rows.contains(&id) { rows.push(id); } }
        for v in primary.and_then(|k| k["values"].as_array()).into_iter().flatten() { let b = s(v, "blockID"); if !b.is_empty() && !rows.iter().any(|r| r == b) { rows.push(b.to_string()); } }
        // Rows only some other field knows of are no rows in 思源 either: the primary key lists them all.
        if primary.is_none() { for k in &ks { for v in k["values"].as_array().into_iter().flatten() { let b = s(v, "blockID"); if !b.is_empty() && !rows.iter().any(|r| r == b) { rows.push(b.to_string()); } } } }
        // A row bound to an imported document: a 笔记 column to it.
        fn bound(v: &Json) -> Option<&str> { (v["isDetached"].as_bool() != Some(true)).then(|| s(&v["block"], "id")).filter(|b| !b.is_empty()) }
        if primary.and_then(|k| k["values"].as_array()).into_iter().flatten().filter_map(bound).any(|b| (env.doc)(b).is_some()) {
            let n = Field { id: fresh(&mut base, &t), name: t.free_field_name(&env.note, None), ty: FieldType::Note, opts: FieldOpts::default(), desc: String::new() };
            d.note = Some(n.id);
            t.fields.insert(1.min(t.fields.len()), n);
        }
        let mut ids = base.take_ids();
        for (row, ord) in rows.iter().zip(table::order::keys_between(None, None, rows.len())) {
            // Made when its id says (思源 ids start with the time), else now.
            let made = super::time(row).map_or(now, |secs| wall(secs as i64 * 1000));
            let r = Record { id: ids.fresh(), created: made, modified: made, auto: t.next_auto, ord, ..Default::default() };
            t.next_auto += 1;
            d.rows.insert(row.clone(), r.id);
            t.records.push(r);
        }
        base.ids = ids;
        base.tables.push(t);
        drafts.push(d);
    }
    // Then the cells and the views.
    let by_av: HashMap<&str, usize> = drafts.iter().enumerate().map(|(n, d)| (raws[d.av].id.as_str(), n)).collect();
    let mut placed = HashMap::new();
    for n in 0..drafts.len() {
        let json = &raws[drafts[n].av].json;
        // 关联 and 查找引用 settings, now that every table has its fields.
        for k in keys(json) {
            let key = &k["key"];
            let Some(&fid) = drafts[n].fields.get(s(key, "id")) else { continue };
            match s(key, "type") {
                "relation" => {
                    let to = by_av.get(s(&key["relation"], "avID")).copied();
                    let back = to.and_then(|m| key["relation"]["isTwoWay"].as_bool().filter(|b| *b).and(drafts[m].fields.get(s(&key["relation"], "backKeyID")).copied()));
                    let tid = to.map(|m| base.tables[drafts[m].t].id);
                    let f = base.tables[drafts[n].t].field_mut(fid).expect("made above");
                    match tid {
                        Some(tid) => { f.opts.link_table = Some(tid); f.opts.back = back; }
                        None => { f.ty = FieldType::Text; f.opts = FieldOpts::default(); lose(report, "relation-missing"); }
                    }
                }
                "rollup" => {
                    let r = &key["rollup"];
                    let via = drafts[n].fields.get(s(r, "relationKeyID")).copied();
                    let other = keys(json).iter().find(|k| s(&k["key"], "id") == s(r, "relationKeyID")).and_then(|k| by_av.get(s(&k["key"]["relation"], "avID")).copied());
                    let target = other.and_then(|m| drafts[m].fields.get(s(r, "keyID")).copied());
                    let (fold, exact) = rollup(s(&r["calc"], "operator"));
                    if !exact { lose(report, &format!("rollup:{}", s(&r["calc"], "operator"))); }
                    let f = base.tables[drafts[n].t].field_mut(fid).expect("made above");
                    match (via, target) {
                        (Some(via), Some(target)) => { f.opts.via = Some(via); f.opts.target = Some(target); f.opts.rollup = fold; }
                        _ => { f.ty = FieldType::Text; f.opts = FieldOpts::default(); lose(report, "rollup-missing"); }
                    }
                }
                _ => {}
            }
        }
        // Cells.
        let d = &drafts[n];
        let mut ids = base.take_ids();
        for k in keys(json) {
            let key = &k["key"];
            let ty = s(key, "type");
            let Some(&fid) = d.fields.get(s(key, "id")) else { continue };
            for v in k["values"].as_array().into_iter().flatten() {
                let Some(&rid) = d.rows.get(s(v, "blockID")) else { continue };
                let rows_of = |av: &str, bids: &[&str]| -> Vec<RecId> { by_av.get(av).map(|&m| bids.iter().filter_map(|b| drafts[m].rows.get(*b).copied()).collect()).unwrap_or_default() };
                let t = &mut base.tables[d.t];
                let mut extra: Vec<(FieldId, table::Value)> = vec![];
                let mut stamp: Option<(bool, i64)> = None;
                let value = match ty {
                    "block" => {
                        let b = &v["block"];
                        let doc = (v["isDetached"].as_bool() != Some(true)).then(|| s(b, "id")).filter(|i| !i.is_empty()).and_then(|i| (env.doc)(i));
                        if let (Some(note), Some((_, rel))) = (d.note, &doc) { extra.push((note, table::Value::Text(field::note_href(&env.file, rel)))); }
                        if doc.is_none() && v["isDetached"].as_bool() != Some(true) && !s(b, "id").is_empty() { lose(report, "bound-block"); }
                        if let Some(c) = b["created"].as_i64().filter(|c| *c > 0) { stamp = Some((true, wall(c))); }
                        let text = Some(s(b, "content").trim().to_string()).filter(|c| !c.is_empty()).or_else(|| doc.map(|(title, _)| title)).unwrap_or_default();
                        table::Value::Text(text)
                    }
                    "text" | "url" | "email" | "phone" | "template" => table::Value::Text(s(&v[ty], "content").to_string()),
                    "location" => table::Value::Text(v["location"]["address"].as_str().or(v["location"]["content"].as_str()).unwrap_or_default().to_string()),
                    "number" => if v["number"]["isNotEmpty"].as_bool() == Some(false) { table::Value::Empty } else { v["number"]["content"].as_f64().map_or(table::Value::Empty, table::Value::Number) },
                    "date" => {
                        let o = &v["date"];
                        if let (Some(&end), true, Some(ms)) = (d.ends.get(s(key, "id")), o["hasEndDate"].as_bool() == Some(true) && o["isNotEmpty2"].as_bool() != Some(false), o["content2"].as_i64()) { extra.push((end, table::Value::Date(wall(ms)))); }
                        if o["isNotEmpty"].as_bool() == Some(false) { table::Value::Empty } else { o["content"].as_i64().map_or(table::Value::Empty, |ms| table::Value::Date(wall(ms))) }
                    }
                    "created" | "updated" => {
                        let ms = v[ty]["content"].as_i64().filter(|m| *m > 0).or_else(|| v[if ty == "created" { "createdAt" } else { "updatedAt" }].as_i64().filter(|m| *m > 0));
                        if let Some(ms) = ms { stamp = Some((ty == "created", wall(ms))); }
                        table::Value::Empty
                    }
                    "select" | "mSelect" => {
                        let f = t.field_mut(fid).expect("made above");
                        let mut picked = vec![];
                        for o in v["mSelect"].as_array().or(v["select"].as_array()).into_iter().flatten() {
                            let name = s(o, "content").trim();
                            if name.is_empty() { continue }
                            let id = match f.option_named(name) { Some(x) => x.id, None => { let id = ids.fresh(); f.opts.options.push(SelectOption { id, name: name.into(), color: slot(s(o, "color")) }); id } };
                            if !picked.contains(&id) { picked.push(id); }
                        }
                        if f.ty == FieldType::SingleSelect { picked.truncate(1); }
                        table::Value::Select(picked)
                    }
                    "checkbox" => table::Value::Bool(v["checkbox"]["checked"].as_bool() == Some(true)),
                    "mAsset" => {
                        let mut files = vec![];
                        let mut web = vec![];
                        for a in v["mAsset"].as_array().into_iter().flatten() {
                            let c = s(a, "content");
                            let name = Some(s(a, "name").trim()).filter(|n| !n.is_empty());
                            if c.contains("://") { web.push(c.to_string()); continue }
                            match (env.asset)(c) {
                                Some(path) => { let n = name.map(str::to_string).unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path).to_string()); files.push(Attachment { path, name: n }); }
                                None => report.missing_assets.push(c.to_string()),
                            }
                        }
                        if let Some(&l) = d.links.get(s(key, "id")) && !web.is_empty() { extra.push((l, table::Value::Text(web.join("\n")))); }
                        table::Value::Files(files)
                    }
                    "relation" => {
                        let to = s(&key["relation"], "avID");
                        let bids: Vec<&str> = v["relation"]["blockIDs"].as_array().into_iter().flatten().filter_map(Json::as_str).collect();
                        if t.field(fid).is_some_and(|f| f.ty == FieldType::Link) { table::Value::Links(rows_of(to, &bids)) } else {
                            table::Value::Text(v["relation"]["contents"].as_array().into_iter().flatten().map(|c| s(&c["block"], "content").to_string()).filter(|c| !c.is_empty()).collect::<Vec<_>>().join(", "))
                        }
                    }
                    _ => table::Value::Empty,
                };
                let r = t.record_mut(rid).expect("made above");
                // The row changed when its latest value did.
                if let Some(ms) = v["updatedAt"].as_i64().filter(|m| *m > 0) { r.modified = r.modified.max(wall(ms)); }
                r.set(fid, value);
                for (f, x) in extra { r.set(f, x); }
                match stamp { Some((true, ms)) => r.created = ms, Some((false, ms)) => r.modified = ms, None => {} }
            }
        }
        base.ids = ids;
        // A created / updated column with no time of its own takes the row's.
        let t = &mut base.tables[d.t];
        for r in &mut t.records { if r.modified < r.created { r.modified = r.created; } }
        // Views.
        let mut names: HashMap<String, String> = HashMap::new();
        let list = json["views"].as_array().map(Vec::as_slice).unwrap_or_default();
        for sv in list {
            let mut v = view(&base, d, sv, report);
            v.name = base.tables[d.t].free_view_name(&v.name);
            v.id = base.new_id();
            names.insert(s(sv, "id").to_string(), v.name.clone());
            base.tables[d.t].views.push(v);
        }
        if base.tables[d.t].views.is_empty() {
            let id = base.new_id();
            base.tables[d.t].views.push(View { id, name: "表格视图".into(), kind: ViewKind::Grid, opts: ViewOpts::default() });
        }
        let current = current(json).and_then(|v| names.get(s(v, "id")).cloned()).unwrap_or_else(|| base.tables[d.t].views[0].name.clone());
        placed.insert(raws[d.av].id.clone(), Placed { table: base.tables[d.t].name.clone(), views: names, current });
    }
    (base, placed)
}

/// A fresh id for a field or option of `t`, a table not yet in `base`.
fn fresh(base: &mut Base, t: &Table) -> u64 {
    loop { let id = base.new_id(); if !t.all_ids().any(|x| x == id) { return id } }
}

/// The view the database showed last, else its first.
fn current(json: &Json) -> Option<&Json> {
    let views = json["views"].as_array()?;
    views.iter().find(|v| !s(json, "viewID").is_empty() && s(v, "id") == s(json, "viewID")).or(views.first())
}

/// A view's row order (`itemIds`; older files keep it as the layout's `rowIds` / `cardIds`).
fn item_ids(v: &Json) -> Vec<String> {
    let layout = layout(v);
    v["itemIds"].as_array().or(layout.and_then(|l| l["rowIds"].as_array())).or(layout.and_then(|l| l["cardIds"].as_array()))
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The view's layout settings (`table`, `gallery`, `kanban`, …).
fn layout(v: &Json) -> Option<&Json> {
    let ty = s(v, "type");
    let named = if ty.is_empty() || ty == "map" { "table" } else { ty };
    v.get(named).filter(|l| l.is_object()).or_else(|| v.as_object()?.values().find(|x| x.get("columns").or(x.get("fields")).is_some()))
}

/// A 查找引用's fold for a 思源 rollup operator, and whether it is the same one.
fn rollup(op: &str) -> (table::Rollup, bool) {
    use table::Rollup::*;
    match op {
        "" => (Values, true),
        "Unique values" => (Unique, true),
        "Count all" => (CountAll, true),
        "Count values" | "Count not empty" => (Count, true),
        "Sum" => (Sum, true),
        "Average" => (Average, true),
        "Min" | "Earliest" => (Min, op == "Min"),
        "Max" | "Latest" => (Max, op == "Max"),
        _ => (Values, false),
    }
}

/// A column's 统计 for a 思源 calc operator.
fn stat(op: &str) -> Option<Stat> {
    Some(match op {
        "Count all" => Stat::Count, "Count values" | "Count not empty" => Stat::Filled, "Count empty" => Stat::Empty, "Count unique values" => Stat::Unique,
        "Percent not empty" => Stat::PercentFilled, "Percent empty" => Stat::PercentEmpty, "Sum" => Stat::Sum, "Average" => Stat::Average,
        "Min" => Stat::Min, "Max" => Stat::Max, "Earliest" => Stat::Earliest, "Latest" => Stat::Latest, "Checked" => Stat::Checked, "Unchecked" => Stat::Unchecked,
        _ => return None,
    })
}

/// One 思源 view as a 数据表 view of the draft's table.
fn view(base: &Base, d: &Draft, sv: &Json, report: &mut Report) -> View {
    let t = &base.tables[d.t];
    let lay = layout(sv);
    let ty = s(sv, "type");
    let mut opts = ViewOpts::default();
    let mut kind = match ty { "kanban" => ViewKind::Kanban, "calendar" => ViewKind::Calendar, _ => ViewKind::Grid };
    if matches!(ty, "gallery" | "list") { lose(report, &format!("view:{ty}")); opts.row_height = if ty == "gallery" { RowHeight::Tall } else { RowHeight::Short }; }
    // Columns: their order, hidden ones, widths, the pinned ones at the front, 统计.
    let cols = lay.and_then(|l| l["columns"].as_array().or(l["fields"].as_array())).map(Vec::as_slice).unwrap_or_default();
    let mut pinned = 0;
    for (i, c) in cols.iter().enumerate() {
        let Some(&f) = d.fields.get(s(c, "id")) else { continue };
        opts.order.push(f);
        // The columns made beside a field follow it.
        for extra in [d.ends.get(s(c, "id")), d.links.get(s(c, "id"))].into_iter().flatten() { opts.order.push(*extra); }
        if i == 0 && let Some(n) = d.note { opts.order.push(n); }
        if c["hidden"].as_bool() == Some(true) { opts.hidden.insert(f); }
        if let Some(w) = s(c, "width").trim_end_matches("px").trim().parse::<f32>().ok().filter(|w| *w > 0.) { opts.widths.insert(f, w.max(table::MIN_WIDTH)); }
        if c["pin"].as_bool() == Some(true) && pinned == i { pinned += 1; }
        let op = s(&c["calc"], "operator");
        if !op.is_empty() { match stat(op) { Some(st) => { opts.stats.insert(f, st); } None => lose(report, &format!("calc:{op}")) } }
    }
    opts.frozen = pinned;
    // 筛选: one level of conditions joined by 且 or 或 (思源 nests groups since spec 5).
    let filters = &sv["filters"];
    let filters = if filters.is_null() { lay.map_or(&Json::Null, |l| &l["filters"]) } else { filters };
    let (all, leaves) = flatten(filters, report);
    opts.filter.all = all;
    for f in leaves {
        let Some(&fid) = d.fields.get(s(f, "column")) else { continue };
        let Some(field) = t.field(fid) else { continue };
        match cond(field, f) { Some(c) => opts.filter.conds.extend(c), None => lose(report, &format!("filter:{}", s(f, "operator"))) }
    }
    // 排序.
    let sorts = if sv["sorts"].is_null() { lay.map_or(&Json::Null, |l| &l["sorts"]) } else { &sv["sorts"] };
    for so in sorts.as_array().into_iter().flatten() {
        if let Some(&f) = d.fields.get(s(so, "column")) { opts.sorts.push(SortBy { field: f, desc: s(so, "order") == "DESC" }); }
    }
    // 分组: by value only; a 看板's columns are its 单选.
    let g = &sv["group"];
    if let Some(&f) = d.fields.get(s(g, "field")) {
        if g["method"].as_u64().unwrap_or(0) != 0 { lose(report, "group-method"); }
        let single = t.field(f).is_some_and(|x| x.ty == FieldType::SingleSelect);
        if kind == ViewKind::Kanban && single { opts.stack = Some(f); } else { opts.groups.push(SortBy { field: f, desc: g["order"].as_u64() == Some(1) }); }
    }
    if kind == ViewKind::Kanban && opts.stack.is_none() {
        // A 看板 needs a 单选 for its columns: the first, else it is a 表格 grouped as it was.
        match t.fields.iter().find(|f| f.ty == FieldType::SingleSelect) {
            Some(f) if opts.groups.is_empty() => opts.stack = Some(f.id),
            _ => { kind = ViewKind::Grid; lose(report, "view:kanban"); }
        }
    }
    if kind == ViewKind::Calendar {
        opts.date = t.fields.iter().find(|f| f.ty == FieldType::Date).map(|f| f.id);
        opts.end = opts.date.and_then(|start| d.ends.iter().find(|(k, _)| d.fields.get(*k) == Some(&start)).map(|(_, e)| *e));
        if opts.date.is_none() { kind = ViewKind::Grid; lose(report, "view:calendar"); }
    }
    if !sv["conditionalColors"].as_array().is_none_or(Vec::is_empty) { lose(report, "conditional-colors"); }
    let name = Some(s(sv, "name").trim()).filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| kind.label().into());
    View { id: 0, name, kind, opts }
}

/// A filter tree as one level: whether its conditions are all needed, and the conditions.
/// Groups within groups joined the same way are lifted; one joined the other way is left out.
fn flatten<'j>(f: &'j Json, report: &mut Report) -> (bool, Vec<&'j Json>) {
    match f {
        Json::Array(list) => (true, list.iter().collect()),
        Json::Object(_) if f["filters"].is_array() => {
            let all = s(f, "combination") != "or";
            let mut out = vec![];
            fn walk<'j>(f: &'j Json, all: bool, out: &mut Vec<&'j Json>, report: &mut Report) {
                for x in f["filters"].as_array().into_iter().flatten() {
                    if x["filters"].is_array() {
                        if (s(x, "combination") != "or") == all || x["filters"].as_array().is_some_and(|a| a.len() <= 1) { walk(x, all, out, report) } else { lose(report, "filter:group") }
                    } else { out.push(x); }
                }
            }
            walk(f, all, &mut out, report);
            (all, out)
        }
        Json::Object(_) if !s(f, "column").is_empty() => (true, vec![f]),
        _ => (true, vec![]),
    }
}

/// A 思源 condition on `field` as 数据表 conditions (`Is between` is two).
fn cond(field: &Field, f: &Json) -> Option<Vec<Cond>> {
    let op = s(f, "operator");
    let v = &f["value"];
    let date = field.ty.is_date();
    let mk = |op: FilterOp, value: String| Cond { field: field.id, op, value, date: DateRef::Exact };
    // The condition's value as text the field parses.
    let text = |v: &Json, second: bool| -> String {
        match s(v, "type") {
            "number" => v["number"]["content"].as_f64().map(field::plain_number).unwrap_or_default(),
            "date" | "created" | "updated" => {
                let o = &v[s(v, "type")];
                o[if second { "content2" } else { "content" }].as_i64().map(|ms| field::iso(wall(ms), false)).unwrap_or_default()
            }
            "select" | "mSelect" => v["mSelect"].as_array().or(v["select"].as_array()).into_iter().flatten().map(|o| s(o, "content").to_string()).collect::<Vec<_>>().join(","),
            "checkbox" => (v["checkbox"]["checked"].as_bool() == Some(true)).to_string(),
            "block" => s(&v["block"], "content").to_string(),
            t if !t.is_empty() => v[t]["content"].as_str().map(str::to_string).unwrap_or_default(),
            _ => String::new(),
        }
    };
    let relative = |r: &Json| -> Option<DateRef> {
        if r.is_null() { return None }
        let (count, unit, dir) = (r["count"].as_i64().unwrap_or(1), r["unit"].as_i64().unwrap_or(0), r["direction"].as_i64().unwrap_or(0));
        Some(match (unit, dir, count) {
            (0, 0, _) => DateRef::Today, (0, 1, 1) => DateRef::Tomorrow, (0, -1, 1) => DateRef::Yesterday,
            (1, 0, _) => DateRef::ThisWeek, (1, -1, 1) => DateRef::LastWeek, (1, 1, 1) => DateRef::NextWeek,
            (2, 0, _) => DateRef::ThisMonth, (2, -1, 1) => DateRef::LastMonth, (2, 1, 1) => DateRef::NextMonth,
            (0, -1, 7) => DateRef::Past7, (0, 1, 7) => DateRef::Next7, (0, -1, 30) => DateRef::Past30, (0, 1, 30) => DateRef::Next30,
            _ => return None,
        })
    };
    let with_date = |mut c: Cond| -> Option<Cond> {
        if date && let Some(r) = (!f["relativeDate"].is_null()).then(|| relative(&f["relativeDate"])) { c.date = r?; c.value.clear(); }
        Some(c)
    };
    let one = |op: FilterOp| -> Option<Vec<Cond>> { with_date(mk(op, text(v, false))).map(|c| vec![c]) };
    match op {
        "=" if field.ty == FieldType::Checkbox => Some(vec![mk(FilterOp::Is, text(v, false))]),
        "Is true" => Some(vec![mk(FilterOp::Is, "true".into())]),
        "Is false" => Some(vec![mk(FilterOp::Is, "false".into())]),
        "=" | "Contains any item" => one(FilterOp::Is),
        "!=" | "Does not contain any item" => one(FilterOp::IsNot),
        ">" => one(if date { FilterOp::After } else { FilterOp::Gt }),
        "<" => one(if date { FilterOp::Before } else { FilterOp::Lt }),
        ">=" if !date => one(FilterOp::Ge),
        "<=" if !date => one(FilterOp::Le),
        "Contains" => one(FilterOp::Contains),
        "Does not contains" => one(FilterOp::NotContains),
        "Is empty" => Some(vec![mk(FilterOp::Empty, String::new())]),
        "Is not empty" => Some(vec![mk(FilterOp::NotEmpty, String::new())]),
        // Between two numbers: at least the first, at most the second (`value2`).
        "Is between" if !date && field.ty.numeric() => Some(vec![mk(FilterOp::Ge, text(v, false)), mk(FilterOp::Le, text(&f["value2"], false))]),
        _ => None,
    }
    .map(|cs| cs.into_iter().filter(|c| !c.op.needs_value() || !c.value.is_empty() || c.date != DateRef::Exact).collect::<Vec<_>>())
    .filter(|cs| !cs.is_empty())
}

/// A database file's path in the library for `rel` (an asset copied in): from the library's top, with `/`.
pub(super) fn rel_of(top: &Path, p: &Path) -> String {
    crate::library_paths::name_in(p, top).unwrap_or_else(|| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn env_build(raws: &[Raw]) -> (Base, HashMap<String, Placed>, Report) {
        let mut report = Report::default();
        let doc = |_: &str| None;
        let mut asset = |_: &str| None;
        let mut env = Env { doc: &doc, asset: &mut asset, file: "t.sqlite".into(), note: "文档".into(), end: "（结束）".into(), links: "（链接）".into() };
        let all: Vec<usize> = (0..raws.len()).collect();
        let (base, placed) = build(raws, &all, &mut env, &mut report);
        (base, placed, report)
    }

    #[test]
    fn formats_colours_and_folds_map_to_their_nearest() {
        assert_eq!(number_format("CNY"), (NumberStyle::Thousands, Some("¥")));
        assert_eq!(number_format("usDollar").1, Some("$"));
        assert_eq!((number_format("commas").0, number_format("percent").0, number_format("").0), (NumberStyle::Thousands, NumberStyle::Percent, NumberStyle::Plain));
        assert_eq!((slot("1"), slot("10"), slot("14"), slot(""), slot("x")), (0, 9, 3, 0, 0));
        assert_eq!(rollup("Sum"), (table::Rollup::Sum, true));
        assert_eq!(rollup("Earliest"), (table::Rollup::Min, false));
        assert_eq!(rollup("Median"), (table::Rollup::Values, false));
        assert_eq!((stat("Count all"), stat("Median")), (Some(Stat::Count), None));
    }

    #[test]
    fn what_has_no_counterpart_falls_back_and_is_counted() {
        // A relation to a database that is not there, a rollup through it, a 看板 with no 单选.
        let av = json!({"id": "20240101000000-aaaaaaa", "name": "", "keyValues": [
            {"key": {"id": "k1", "name": "名", "type": "block"}, "values": [{"blockID": "r1", "block": {"content": "一"}}]},
            {"key": {"id": "k2", "name": "关", "type": "relation", "relation": {"avID": "20240101000000-gone000"}}, "values": [{"blockID": "r1", "relation": {"blockIDs": ["x"], "contents": [{"block": {"content": "外面的"}}]}}]},
            {"key": {"id": "k3", "name": "汇", "type": "rollup", "rollup": {"relationKeyID": "k2", "keyID": "kx", "calc": {"operator": "Sum"}}}, "values": []},
            {"key": {"id": "k4", "name": "标", "type": "mSelect"}, "values": [{"blockID": "r1", "mSelect": [{"content": "甲"}]}]}],
            "views": [{"id": "v", "name": "", "type": "kanban", "group": {"field": "k4"}, "kanban": {"fields": [{"id": "k1"}]}}]});
        let (base, placed, report) = env_build(&[Raw { id: "20240101000000-aaaaaaa".into(), json: av }]);
        let t = &base.tables[0];
        assert_eq!(t.name, "数据库");
        assert_eq!(t.fields.iter().map(|f| (f.name.as_str(), f.ty)).collect::<Vec<_>>(), [("名", FieldType::Text), ("关", FieldType::Text), ("汇", FieldType::Text), ("标", FieldType::MultiSelect)]);
        assert_eq!(t.records[0].get(t.fields[1].id), &table::Value::Text("外面的".into()));
        assert_eq!((t.views[0].kind, t.views[0].name.as_str(), t.views[0].opts.groups.len()), (ViewKind::Grid, "表格视图", 1));
        assert_eq!(placed["20240101000000-aaaaaaa"].current, "表格视图");
        assert_eq!(report.table_losses.keys().cloned().collect::<Vec<_>>(), ["relation-missing", "rollup-missing", "view:kanban"]);
        // The file reads back as it was written.
        let p = crate::vfs::temp_dir().join(format!("qmd-siyuan-table-{}.sqlite", uuid::Uuid::new_v4()));
        table::sqlite::create(&p, &base).unwrap();
        let back = table::sqlite::load(&p).unwrap();
        let _ = crate::vfs::remove_file(&p);
        assert_eq!(back.tables[0].fields.len(), 4);
        assert_eq!(back.tables[0].records.len(), 1);
    }
}

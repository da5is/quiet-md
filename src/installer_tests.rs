//! Contract tests for the Windows Inno Setup installer script (`packaging/windows/quiet-md.iss`).
//! Unit tests of the app rather than an integration test in tests/: a package with integration tests has
//! `cargo test` build its binary as well, a second whole build of the app on every test run.

use std::collections::HashMap;

fn sections(script: &str) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let mut current = String::new();
    for raw in script.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') { continue }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].to_ascii_lowercase();
            continue;
        }
        map.entry(current.clone()).or_default().push(line.to_owned());
    }
    map
}

fn params(line: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let mut in_quotes = false;
        while i < bytes.len() {
            if bytes[i] == b'"' { in_quotes = !in_quotes; }
            else if bytes[i] == b';' && !in_quotes { break }
            i += 1;
        }
        let part = line[start..i].trim();
        if let Some((k, v)) = part.split_once(':') {
            let v = v.trim().trim_matches('"').replace("\"\"", "\"");
            out.insert(k.trim().to_ascii_lowercase(), v);
        }
        i += 1;
    }
    out
}

/// The C++ runtime goes in whole: x64 needs `vcruntime140_1.dll` beside `vcruntime140.dll`, or Quiet doesn't start on
/// a computer without the redistributable. The packaging script puts what the programs load beside them, for both.
#[test]
fn windows_packages_carry_the_whole_runtime() {
    let secs = sections(include_str!("../packaging/windows/quiet-md.iss"));
    let runtime: Vec<_> = secs["files"].iter().map(String::as_str).map(params).filter(|p| p["source"].contains("vcruntime")).collect();
    assert!(matches!(&runtime[..], [p] if p["source"] == r"{#AppSource}\vcruntime140*.dll" && p["destdir"] == "{app}"), "{runtime:?}");
    let script = include_str!("../scripts/package-windows.ps1");
    assert!(script.contains("$stage/vcruntime140*.dll") && !script.contains("$stage/vcruntime140.dll"), "the portable ZIP");
}

#[test]
fn windows_installer_tasks_control_start_menu_and_context_menu() {
    let script = include_str!("../packaging/windows/quiet-md.iss");
    let secs = sections(script);

    // Inno Setup remembers previous task choices on upgrade by default (UsePreviousTasks=yes).
    let setup = secs.get("setup").expect("[Setup] section");
    assert!(!setup.iter().any(|l| l.to_ascii_lowercase().replace(' ', "") == "useprevioustasks=no"),
        "upgrades must remember previous task selections");

    // Both new tasks exist, are checked by default (no `unchecked` flag), and have descriptions.
    let tasks: HashMap<String, HashMap<String, String>> = secs.get("tasks").expect("[Tasks] section")
        .iter().map(String::as_str).map(params)
        .filter_map(|p| p.get("name").cloned().map(|n| (n, p))).collect();
    for name in ["startmenu", "contextmenu"] {
        let task = tasks.get(name).unwrap_or_else(|| panic!("missing [Tasks] entry {name:?}"));
        assert!(!task.get("description").map(String::as_str).unwrap_or("").is_empty(), "{name} needs a description");
        let flags = task.get("flags").map(String::as_str).unwrap_or("");
        assert!(!flags.split_whitespace().any(|f| f.eq_ignore_ascii_case("unchecked")),
            "{name} must be checked by default to preserve existing behavior");
    }

    // Start Menu shortcut is gated on `startmenu` and cleaned up on upgrade when unticked.
    let icons: Vec<_> = secs.get("icons").expect("[Icons] section").iter().map(String::as_str).map(params).collect();
    let start_icon = icons.iter().find(|p| p.get("name").is_some_and(|n| n == r"{userprograms}\Quiet"))
        .expect("Start Menu shortcut in [Icons]");
    assert_eq!(start_icon.get("tasks").map(String::as_str), Some("startmenu"));
    assert_eq!(start_icon.get("check").map(String::as_str), Some("not IsStage"));

    let deletes: Vec<_> = secs.get("installdelete").expect("[InstallDelete] section").iter().map(String::as_str).map(params).collect();
    assert!(deletes.iter().any(|p|
        p.get("type").map(String::as_str) == Some("files")
        && p.get("name").map(String::as_str) == Some(r"{userprograms}\Quiet.lnk")
        && p.get("tasks").map(String::as_str) == Some("not startmenu")
        && p.get("check").map(String::as_str) == Some("not IsStage")
    ), "unchecking startmenu on upgrade must remove existing Quiet.lnk");

    // Explorer folder context menu writes are gated on `contextmenu`, and unticking removes the old key.
    let regs: Vec<_> = secs.get("registry").expect("[Registry] section").iter().map(String::as_str).map(params).collect();
    let ctx_regs: Vec<_> = regs.iter().filter(|p|
        p.get("subkey").is_some_and(|s| s == r"Software\Classes\Directory\shell\QuietMd" || s.starts_with(r"Software\Classes\Directory\shell\QuietMd\"))
    ).collect();
    assert!(ctx_regs.len() >= 4, "expected context menu write entries plus opt-out cleanup entry");

    let writes: Vec<_> = ctx_regs.iter().filter(|p| p.get("valuetype").map(String::as_str) != Some("none")).collect();
    assert_eq!(writes.len(), 3, "expected 3 registry write entries for Directory\\shell\\QuietMd");
    for w in writes {
        assert_eq!(w.get("tasks").map(String::as_str), Some("contextmenu"));
        assert_eq!(w.get("check").map(String::as_str), Some("not IsStage"));
    }

    assert!(ctx_regs.iter().any(|p| {
        let flags: Vec<_> = p.get("flags").map(String::as_str).unwrap_or("").split_whitespace().collect();
        p.get("subkey").map(String::as_str) == Some(r"Software\Classes\Directory\shell\QuietMd")
            && p.get("valuetype").map(String::as_str) == Some("none")
            && flags.contains(&"deletekey")
            && flags.contains(&"dontcreatekey")
            && p.get("tasks").map(String::as_str) == Some("not contextmenu")
            && p.get("check").map(String::as_str) == Some("not IsStage")
    }), "unchecking contextmenu on upgrade must delete Software\\Classes\\Directory\\shell\\QuietMd");
}

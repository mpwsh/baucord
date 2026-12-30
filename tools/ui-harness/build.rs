//! Compiles the app's `MainWindow` (crates/ui/slint/main.slint) as
//! `crates/ui/build.rs` does, with the element ids kept
//! (`Focus::id`), and generates `fill_tr`: every `Tr` string from the
//! Fluent message of its name, as `crates/frontend/build.rs` does.
//! Also `listen`, which writes every callback the interface calls into
//! the log of `Harness::heard`.
//! `SLINT_DIR` points at another copy of the .slint files (with its
//! `../fonts` and `../../../assets` beside it): the tests or the renders
//! of the tree before a change.

use std::{collections::HashMap, env, fmt::Write as _, fs, path::PathBuf};

fn main() {
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("set by cargo"));
    println!("cargo:rerun-if-env-changed=SLINT_DIR");
    let slint_dir =
        env::var("SLINT_DIR").map_or_else(|_| here.join("../../crates/ui/slint"), PathBuf::from);
    println!("cargo:rerun-if-changed={}", slint_dir.display());

    let libraries = HashMap::from([("lucide".to_string(), PathBuf::from(lucide_slint::lib()))]);
    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(libraries)
        .with_debug_info(true);
    slint_build::compile_with_config(slint_dir.join("main.slint"), config).expect("slint build");

    let tr = fs::read_to_string(slint_dir.join("tr.slint")).expect("read tr.slint");
    let mut out = String::from("fn fill_tr(tr: &Tr<'_>) {\n");
    for name in tr
        .lines()
        .filter_map(|l| l.trim().strip_prefix("in property <string> "))
        .map(|rest| rest.trim_end_matches(';'))
        // No message of this name: the host picks one by platform.
        .filter(|name| *name != "audio-output-hint")
    {
        let setter = name.replace('-', "_");
        writeln!(out, "    tr.set_{setter}(i18n::t!(\"{name}\").into());").expect("a String");
    }
    out.push_str("}\n");
    let dest = PathBuf::from(env::var("OUT_DIR").expect("set by cargo"));
    fs::write(dest.join("fill_tr.rs"), out).expect("write fill_tr.rs");

    let read = |file: &str| fs::read_to_string(slint_dir.join(file)).expect("read a .slint file");
    let mut out = String::new();
    for (file, owner) in [
        ("globals.slint", "Logic"),
        ("settings.slint", "SettingsLogic"),
        ("admin.slint", "AdminLogic"),
        ("kit/header.slint", "WindowLogic"),
    ] {
        let source = read(file);
        let body = block(&source, &format!("export global {owner} {{"));
        listener(&mut out, owner, &format!("{owner}<'_>"), body);
    }
    let source = read("viewer.slint");
    let body = block(
        &source,
        "export component StreamViewerWindow inherits Window {",
    );
    listener(&mut out, "Viewer", "StreamViewerWindow", body);
    fs::write(dest.join("listen.rs"), out).expect("write listen.rs");
}

/// What stands between the `{` that ends `head` and its `}`.
fn block<'a>(source: &'a str, head: &str) -> &'a str {
    let start = source.find(head).expect("the .slint file has it") + head.len();
    let end = source[start..].find("\n}").expect("it ends");
    &source[start..start + end]
}

/// `listen_<owner>`: hooks every callback declared at the top level of
/// `body` that returns nothing.
fn listener(out: &mut String, owner: &str, rust_type: &str, body: &str) {
    writeln!(
        out,
        "pub(crate) fn listen_{}(to: &{rust_type}, log: &crate::Log) {{",
        owner.to_lowercase()
    )
    .expect("a String");
    for line in body.lines() {
        let Some(declared) = line.strip_prefix("    callback ") else {
            continue;
        };
        let declared = declared.split("//").next().unwrap_or_default().trim();
        let declared = declared.trim_end_matches(';');
        // One that answers is asked while the interface is worked out:
        // the test that needs it gives the answer.
        if declared.contains("->") || declared.contains("<=>") {
            continue;
        }
        let (name, params) = declared.split_once('(').unwrap_or((declared, ")"));
        let count = params
            .trim_end_matches(')')
            .split(',')
            .filter(|p| !p.trim().is_empty())
            .count();
        let args: Vec<String> = (0..count).map(|i| format!("a{i}")).collect();
        let said: Vec<String> = args
            .iter()
            .map(|a| format!("crate::Said::said(&{a})"))
            .collect();
        writeln!(
            out,
            "    let l = log.clone(); to.on_{}(move |{}| l.push(\"{name}\", &[{}]));",
            name.replace('-', "_"),
            args.join(", "),
            said.join(", ")
        )
        .expect("a String");
    }
    out.push_str("}\n");
}

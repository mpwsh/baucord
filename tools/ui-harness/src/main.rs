//! Writes every screen (or the ones named) as a PNG, at each size it
//! exists at:
//!
//!   cargo run --manifest-path tools/ui-harness/Cargo.toml -- out
//!   cargo run --manifest-path tools/ui-harness/Cargo.toml -- out chat settings-audio
//!
//! Two runs of a refactor, before and after, compared file by file say
//! what it moved. With `list` for the directory it prints instead what
//! each screen offers the keyboard and a finger: the Tab stops in their
//! order, the controls without a name, the targets that are too small.

use std::{env, error::Error, fs, path::PathBuf};

use ui_harness::{
    screens::{Screen, SCREENS},
    Harness, PHONE,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let out = args
        .next()
        .ok_or("usage: ui-harness <out dir>|list [screen...]")?;
    let wanted: Vec<String> = args.collect();
    if let Some(unknown) = wanted
        .iter()
        .find(|name| !SCREENS.iter().any(|s| s.name == name.as_str()))
    {
        let names: Vec<&str> = SCREENS.iter().map(|s| s.name).collect();
        return Err(format!(
            "no screen is called {unknown}; there are: {}",
            names.join(" ")
        )
        .into());
    }
    let screens = SCREENS
        .iter()
        .filter(|s| wanted.is_empty() || wanted.iter().any(|w| w == s.name));
    if out == "list" {
        for screen in screens {
            for size in screen.sizes() {
                list(screen, size);
            }
        }
        return Ok(());
    }
    let out = PathBuf::from(out);
    fs::create_dir_all(&out)?;
    for screen in screens {
        for size in screen.sizes() {
            let path = out.join(format!("{}-{}x{}.png", screen.name, size.0, size.1));
            Harness::on(screen, size).shot().save(&path)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

fn list(screen: &Screen, size: (u32, u32)) {
    println!("== {} {}x{}", screen.name, size.0, size.1);
    let h = Harness::on(screen, size);
    match h.focus() {
        Some(f) => println!("  starts on {} {:?}", f.id, f.name),
        None => println!("  starts on nothing"),
    }
    for control in h.controls().iter().filter(|c| c.name.is_empty()) {
        println!(
            "  NO NAME {:?} {} {:?}",
            control.role, control.id, control.area
        );
    }
    let least = if size == PHONE { 44.0 } else { 24.0 };
    for t in h.targets() {
        if t.area.width < least || t.area.height < least {
            println!(
                "  SMALL {} {:?} {}x{}",
                t.id, t.name, t.area.width, t.area.height
            );
        }
    }
    for stop in h.tab_order() {
        match stop {
            Some(f) => println!("  {:?} {:?} {}", f.name, f.role, f.id),
            None => println!("  NOBODY"),
        }
    }
}

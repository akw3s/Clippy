//! Studio binary entry point.
//!
//! This is a headless smoke-test entry point until the GPUI shell lands in
//! Phase 1. It exercises the kernel and editor foundations from end to end.

use studio_editor::Buffer;
use studio_kernel::{Command, CommandRegistry, Workspace};

fn main() {
    if let Err(error) = run() {
        eprintln!("studio: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let workspace = Workspace::open(".")?;

    let mut commands = CommandRegistry::default();
    commands.register(Command::new("studio.about", "About Studio"))?;
    commands.register(Command::new("editor.save", "Save File"))?;

    let mut buffer = Buffer::new("Studio\n");
    buffer.insert(buffer.len(), "Rust-native workbench\n")?;

    println!("Studio {}", env!("CARGO_PKG_VERSION"));
    println!("Workspace: {}", workspace.root().display());
    println!("Commands: {}", commands.len());
    print!("{}", buffer.text());
    Ok(())
}

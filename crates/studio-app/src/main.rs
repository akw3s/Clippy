//! Studio binary entry point.
//!
//! This is a headless CLI until the GPUI shell lands in Phase 1. It exercises
//! the kernel, editor, and notes foundations from end to end.

use std::path::Path;
use std::process::ExitCode;

use studio_editor::Buffer;
use studio_kernel::{Command, CommandRegistry, Workspace};
use studio_notes::index_vault;
use studio_remote::SshConfig;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("studio: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);

    match args.next().as_deref() {
        Some("notes") => {
            run_notes(&mut args)?;
            Ok(ExitCode::SUCCESS)
        }
        Some("host") => run_host(&mut args),
        Some("-h" | "--help") => {
            print_help();
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => Err(format!("unknown command `{other}` (try `studio --help`)").into()),
        None => {
            run_demo()?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn run_demo() -> Result<(), Box<dyn std::error::Error>> {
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

fn run_notes(args: &mut impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let vault_dir = args
        .next()
        .ok_or("usage: studio notes <vault-dir> [note]")?;
    let index = index_vault(Path::new(&vault_dir))?;

    println!("Vault: {vault_dir}");
    println!("Notes: {}", index.len());
    for (path, metadata) in index.iter() {
        println!(
            "  {path} ({} links, {} tags)",
            metadata.links.len(),
            metadata.tags.len()
        );
    }

    if let Some(note) = args.next() {
        let backlinks = index.backlinks(&note);
        println!("Backlinks for {note}: {}", backlinks.len());
        for source in backlinks {
            println!("  {source}");
        }
    }

    Ok(())
}

fn run_host(
    args: &mut impl Iterator<Item = String>,
) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let config_path = args
        .next()
        .ok_or("usage: studio host <ssh-config-file> <alias>")?;
    let alias = args
        .next()
        .ok_or("usage: studio host <ssh-config-file> <alias>")?;

    let text = std::fs::read_to_string(&config_path)?;
    let config = SshConfig::parse(&text);
    let host = config.resolve(&alias)?;

    println!("Alias: {}", host.alias);
    println!("HostName: {}", host.hostname);
    println!("User: {}", host.user.as_deref().unwrap_or("(current user)"));
    println!("Port: {}", host.port);
    for identity in &host.identity_files {
        println!("IdentityFile: {identity}");
    }
    if let Some(proxy) = &host.proxy_jump {
        println!("ProxyJump: {proxy}");
    }
    Ok(ExitCode::SUCCESS)
}

fn print_help() {
    println!(
        "Usage:\n  \
         studio                                    Show a quick smoke test\n  \
         studio notes <vault-dir> [note]           Index a Markdown vault and optionally show backlinks\n  \
         studio host <ssh-config-file> <alias>     Resolve an OpenSSH host alias\n  \
         studio --help                             Show this help"
    );
}

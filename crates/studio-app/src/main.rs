//! Studio binary entry point.
//!
//! This is a headless CLI until the GPUI shell lands in Phase 1. It exercises
//! the kernel, editor, and notes foundations from end to end.

use std::path::Path;
use std::process::ExitCode;

use studio_audio::{BitDepth, Project, export_wav, load_project};
use studio_editor::Buffer;
use studio_kernel::{Command, CommandRegistry, Workspace};
use studio_notes::{index_vault, search_vault};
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
        Some("search") => {
            run_search(&mut args)?;
            Ok(ExitCode::SUCCESS)
        }
        Some("host") => run_host(&mut args),
        Some("render") => {
            run_render(&mut args)?;
            Ok(ExitCode::SUCCESS)
        }
        Some("music") => {
            run_music(&mut args)?;
            Ok(ExitCode::SUCCESS)
        }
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

fn run_search(args: &mut impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let vault_dir = args
        .next()
        .ok_or("usage: studio search <vault-dir> <query>")?;
    let query = args
        .next()
        .ok_or("usage: studio search <vault-dir> <query>")?;

    let hits = search_vault(Path::new(&vault_dir), &query, 200)?;
    for hit in &hits {
        println!("{}:{}:{}: {}", hit.path, hit.line, hit.column, hit.text);
    }
    println!("{} matches", hits.len());
    Ok(())
}

fn run_render(args: &mut impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let input = args
        .next()
        .ok_or("usage: studio render <project-folder-or-json> <out.wav> [16|24]")?;
    let output = args
        .next()
        .ok_or("usage: studio render <project-folder-or-json> <out.wav> [16|24]")?;
    let depth = parse_bit_depth(args.next().as_deref())?;

    let input_path = Path::new(&input);
    let project = if input_path.is_dir() {
        load_project(input_path)?
    } else {
        let json = std::fs::read_to_string(input_path)?;
        Project::from_json(&json)?
    };
    let render = export_wav(&project, &output, depth)?;
    println!(
        "Rendered {} ({:.2}s, {} frames, {} Hz) to {output}",
        project.name,
        render.duration_seconds(),
        render.frames(),
        render.sample_rate
    );
    Ok(())
}

fn run_music(args: &mut impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let subcommand = args
        .next()
        .ok_or("usage: studio music demo <out.wav> [16|24]")?;
    if subcommand != "demo" {
        return Err(format!("unknown music subcommand `{subcommand}` (try `music demo`)").into());
    }
    let output = args
        .next()
        .ok_or("usage: studio music demo <out.wav> [16|24]")?;
    let depth = parse_bit_depth(args.next().as_deref())?;
    let project = Project::demo();
    let render = export_wav(&project, &output, depth)?;
    println!(
        "Rendered demo ({:.2}s, {} frames) to {output}",
        render.duration_seconds(),
        render.frames()
    );
    Ok(())
}

fn parse_bit_depth(value: Option<&str>) -> Result<BitDepth, Box<dyn std::error::Error>> {
    match value {
        None | Some("16") => Ok(BitDepth::Bits16),
        Some("24") => Ok(BitDepth::Bits24),
        Some(other) => Err(format!("unsupported bit depth `{other}` (use 16 or 24)").into()),
    }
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
         studio search <vault-dir> <query>         Case-insensitive full-text search in a vault\n  \
         studio host <ssh-config-file> <alias>     Resolve an OpenSSH host alias\n  \
         studio render <project-or-json> <out.wav> Render a project to WAV (optional 16|24)\n  \
         studio music demo <out.wav> [16|24]       Render the built-in demo sketch\n  \
         studio --help                             Show this help"
    );
}

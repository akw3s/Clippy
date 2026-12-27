# Clippy

A local-first, Rust-native workbench combining a code editor, Markdown notes,
SSH/SFTP remote tools, and a music sketchpad.

**License:** [GPL-3.0-or-later](LICENSE)  
**Plan:** [plan.md](plan.md)

## License and attribution

Clippy is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version.

If you copy, fork, or redistribute Clippy or a substantial portion of it, you
must keep the original copyright and license notices, provide the corresponding
source under the same license, and clearly mark any changes you made. Do not
remove attribution or present Clippy as your own original work.

Copyright (c) 2026 Akw3s.

## Status

Early foundation. The repository currently contains the Cargo workspace, a GPUI
workbench shell, and the first headless building blocks:

- `clippy-ui` — GPUI 0.3 workbench shell with interactive Code, Notes, Remote, and Music views; multiline text editor with undo/redo and atomic save, vault browser with backlinks, SSH host inspector, and demo WAV export
- `clippy-editor` — UTF-8 text buffer with boundary-safe edits and undo/redo
- `clippy-notes` — Markdown wikilink, embed, and tag extraction; local vault indexing, backlinks, tags, and full-text search
- `clippy-remote` — OpenSSH client config parser and host resolution
- `clippy-kernel` — command registry, workspace root, and root-confined local filesystem with atomic saves
- `clippy-audio` — versioned project model, deterministic offline synth/mixer, and 16/24-bit WAV export
- `clippy-app` — CLI entry point that exercises the headless foundation

The next steps are real-time audio output, richer note/editor rendering, LSP and
project search, and the SSH/SFTP connection layer.

## Build and test

```sh
cargo test --workspace --exclude clippy-ui   # fast headless suite
cargo test --workspace                       # includes the GPUI shell
cargo run -p clippy-ui                       # launch the workbench shell
cargo run -p clippy-app                      # CLI smoke test
cargo run -p clippy-app -- notes /path/to/markdown-vault [note-name]
cargo run -p clippy-app -- search /path/to/markdown-vault query
cargo run -p clippy-app -- host ~/.ssh/config my-host
cargo run -p clippy-app -- music demo out.wav 24
cargo run -p clippy-app -- render /path/to/project-folder out.wav
```

`clippy-ui` depends on GPUI, so its first build downloads and compiles a large
dependency tree. On Linux, windowing requires Wayland/X11, xkbcommon, fontconfig,
and FreeType development packages (for example `wayland libxkbcommon fontconfig
freetype2` on Arch Linux, or `libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
libfontconfig1-dev libfreetype6-dev` on Debian/Ubuntu).

After a release build, launch the GUI with `./target/release/clippy-ui` and the
CLI with `./target/release/clippy --help`.

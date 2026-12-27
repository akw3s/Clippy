# Studio

A local-first, Rust-native workbench combining a code editor, Markdown notes,
SSH/SFTP remote tools, and a music sketchpad.

**License:** [MIT](LICENSE)  
**Plan:** [plan.md](plan.md)

## Status

Early foundation. The repository currently contains the Cargo workspace and the
first headless building blocks:

- `studio-editor` — UTF-8 text buffer with boundary-safe edits and undo/redo
- `studio-notes` — Markdown wikilink, embed, and tag extraction
- `studio-kernel` — command registry and workspace root
- `studio-app` — binary entry point that exercises the foundation

The GPUI shell and feature modules from the plan come next, after the Phase 0
toolkit spikes.

## Build and test

```sh
cargo test --workspace
cargo run -p studio-app
```

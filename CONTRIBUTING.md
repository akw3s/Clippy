# Contributing to Studio

Thanks for helping build Studio. The project is Rust-native and licensed under
GPL-3.0-or-later.

## Development checks

Before opening a pull request, run:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The GPUI shell (`studio-ui`) downloads and compiles a large dependency tree. CI
validates the workspace on Linux, macOS, and Windows.

## License and sign-off

All contributions are accepted under GPL-3.0-or-later (inbound = outbound). Add
a `Signed-off-by` line to each commit to certify the Developer Certificate of
Origin (DCO):

```text
feat(notes): add tag index

Signed-off-by: Your Name <you@example.com>
```

Use `git commit -s` to add it automatically. Do not copy code or assets unless
their license is compatible with GPL-3.0-or-later; record third-party sources
and attribution in `docs/third-party.md` (create it when the first reused
component lands).

## Where things live

- `crates/studio-editor` — text buffer, edits, undo/redo
- `crates/studio-notes` — Markdown links, tags, vault index, full-text search
- `crates/studio-remote` — SSH config and remote-host foundations
- `crates/studio-kernel` — commands, workspaces, local filesystem
- `crates/studio-audio` — versioned music projects, offline synth/mixer, WAV export
- `crates/studio-ui` — GPUI workbench shell and text editor widget
- `crates/studio-app` — CLI entry point that exercises headless modules
- `plan.md` — architecture and delivery plan

Keep domain logic out of `studio-ui` where possible so it can be tested without
a display server.

## Attribution

By contributing, you agree that your name and contribution may be preserved in
the project's copyright, license, and attribution notices. Do not remove
existing attribution notices.

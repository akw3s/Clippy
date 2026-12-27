//! GPUI workbench shell for Clippy.
//!
//! The shell loads the current workspace, edits workspace files in a multiline
//! GPUI text editor backed by `clippy-editor`, lists Markdown notes with
//! backlinks, and shows concrete hosts from `~/.ssh/config`.

mod editor;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use clippy_audio::{BitDepth, Project, render_project};
use clippy_kernel::LocalFs;
use clippy_notes::{VaultIndex, index_vault};
use clippy_remote::{ResolvedHost, SshConfig};
use editor::{EditorView, Save, bind_keys};
use gpui::{
    App, Bounds, Context, Entity, SharedString, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;

const BG: u32 = 0x0f1117;
const BAR: u32 = 0x171a21;
const RAIL: u32 = 0x12151b;
const PANEL: u32 = 0x151922;
const BORDER: u32 = 0x282c35;
const TEXT: u32 = 0xe6e8ee;
const MUTED: u32 = 0x8b93a7;
const ACCENT: u32 = 0x8ab4ff;
const ACCENT_BG: u32 = 0x232838;
const HOVER_BG: u32 = 0x1b2130;
const CODE_BG: u32 = 0x0c0e13;

const PREVIEW_LIMIT_BYTES: usize = 24_000;
const FILE_SCAN_LIMIT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Module {
    Code,
    Notes,
    Remote,
    Music,
}

impl Module {
    const ALL: [Self; 4] = [Self::Code, Self::Notes, Self::Remote, Self::Music];

    fn id(self) -> &'static str {
        match self {
            Self::Code => "rail-code",
            Self::Notes => "rail-notes",
            Self::Remote => "rail-remote",
            Self::Music => "rail-music",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Notes => "Notes",
            Self::Remote => "Remote",
            Self::Music => "Music",
        }
    }
}

struct Workbench {
    active: Module,
    workspace_name: SharedString,
    fs: Option<LocalFs>,
    fs_error: Option<String>,

    note_index: VaultIndex,
    note_keys: Vec<String>,
    selected_note: Option<String>,
    note_content: Option<String>,
    note_backlinks: Vec<String>,

    files: Vec<String>,
    selected_file: Option<String>,
    file_preview: Option<String>,
    editors: HashMap<String, Entity<EditorView>>,
    active_editor: Option<Entity<EditorView>>,

    hosts: Vec<ResolvedHost>,
    selected_host: Option<usize>,
    remote_error: Option<String>,

    music_status: Option<String>,
}

impl Workbench {
    fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let workspace_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());

        let (fs, fs_error) = match LocalFs::new(&root) {
            Ok(fs) => (Some(fs), None),
            Err(error) => (None, Some(error.to_string())),
        };

        let mut files = Vec::new();
        if fs.is_some() {
            collect_workspace_files(&root, Path::new(""), &mut files);
        }

        let note_index = index_vault(&root).unwrap_or_default();
        let note_keys: Vec<String> = note_index.iter().map(|(path, _)| path.to_owned()).collect();

        let (hosts, remote_error) = load_ssh_hosts();
        let selected_host = (!hosts.is_empty()).then_some(0);

        let mut workbench = Self {
            active: Module::Code,
            workspace_name: workspace_name.into(),
            fs,
            fs_error,
            note_index,
            note_keys,
            selected_note: None,
            note_content: None,
            note_backlinks: Vec::new(),
            files,
            selected_file: None,
            file_preview: None,
            editors: HashMap::new(),
            active_editor: None,
            hosts,
            selected_host,
            remote_error,
            music_status: None,
        };

        if let Some(first) = workbench.note_keys.first().cloned() {
            workbench.open_note(&first);
        }
        if let Some(first) = workbench.files.first().cloned() {
            workbench.open_file(&first, cx);
        }

        workbench
    }

    fn select(&mut self, module: Module, cx: &mut Context<Self>) {
        if self.active != module {
            self.active = module;
            cx.notify();
        }
    }

    fn open_note(&mut self, key: &str) {
        self.selected_note = Some(key.to_owned());
        self.note_backlinks = self
            .note_index
            .backlinks(key)
            .into_iter()
            .map(str::to_owned)
            .collect();

        let Some(fs) = &self.fs else {
            self.note_content = Some("Workspace filesystem is unavailable.".to_owned());
            return;
        };

        let candidates = [key.to_owned(), format!("{key}.md"), format!("{key}.MD")];
        for candidate in candidates {
            if let Ok(bytes) = fs.read(&candidate) {
                self.note_content = Some(match String::from_utf8(bytes) {
                    Ok(text) => preview_text(&text),
                    Err(_) => "Note is not valid UTF-8.".to_owned(),
                });
                return;
            }
        }
        self.note_content = Some(format!("Could not read `{key}`."));
    }

    fn open_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.selected_file = Some(path.to_owned());

        if let Some(editor) = self.editors.get(path) {
            self.active_editor = Some(editor.clone());
            self.file_preview = None;
            return;
        }

        self.active_editor = None;
        let Some(fs) = self.fs.clone() else {
            self.file_preview = Some("Workspace filesystem is unavailable.".to_owned());
            return;
        };

        match fs.read(path) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(text) => {
                    let editor_path = path.to_owned();
                    let editor = cx.new(|cx| EditorView::new(cx, editor_path, text, Some(fs)));
                    self.editors.insert(path.to_owned(), editor.clone());
                    self.active_editor = Some(editor);
                    self.file_preview = None;
                }
                Err(error) => {
                    self.file_preview = Some(format!(
                        "Binary or non-UTF-8 file ({} bytes).",
                        error.as_bytes().len()
                    ));
                }
            },
            Err(error) => {
                self.file_preview = Some(format!("Could not read `{path}`: {error}"));
            }
        }
    }

    fn save_current(&mut self, _: &Save, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor.clone() {
            editor.update(cx, |editor, cx| editor.save(cx));
            cx.notify();
        }
    }

    fn render_code(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_file.clone();
        let active_editor = self.active_editor.clone();
        let dirty = active_editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).is_dirty());
        let editor_status = active_editor
            .as_ref()
            .and_then(|editor| editor.read(cx).status().map(str::to_owned));
        let fallback_preview = self.file_preview.clone().unwrap_or_else(|| {
            if self.selected_file.is_some() {
                "Loading preview…".to_owned()
            } else {
                "Select a file from the workspace to edit it.".to_owned()
            }
        });
        let title = self
            .selected_file
            .clone()
            .map(|path| if dirty { format!("{path} ●") } else { path })
            .unwrap_or_else(|| "No file selected".to_owned());
        let subtitle = editor_status.unwrap_or_else(|| {
            "Editable buffer · Ctrl/Cmd+S saves atomically · hidden files, symlinks, target, and node_modules are skipped".to_owned()
        });

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(280.0))
                    .min_h_0()
                    .bg(rgb(RAIL))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .h(px(40.0))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("WORKSPACE")
                            .child(format!("{} files", self.files.len())),
                    )
                    .child(
                        div()
                            .id("code-file-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_1()
                            .when(self.files.is_empty(), |el| {
                                el.child(empty_row(
                                    self.fs_error
                                        .clone()
                                        .unwrap_or_else(|| "No files found".to_owned()),
                                ))
                            })
                            .children(self.files.iter().enumerate().map(|(index, path)| {
                                let is_selected = selected.as_deref() == Some(path.as_str());
                                let path_for_click = path.clone();
                                let dirty = self
                                    .editors
                                    .get(path)
                                    .is_some_and(|editor| editor.read(cx).is_dirty());
                                let label = if dirty {
                                    format!("{path} ●")
                                } else {
                                    path.clone()
                                };
                                div()
                                    .id(("file", index))
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .px_2()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_xs()
                                    .when(is_selected, |el| {
                                        el.bg(rgb(ACCENT_BG)).text_color(rgb(ACCENT))
                                    })
                                    .when(!is_selected, |el| {
                                        el.text_color(rgb(TEXT))
                                            .hover(|style| style.bg(rgb(HOVER_BG)))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_file(&path_for_click, cx);
                                        if let Some(editor) = &this.active_editor {
                                            let handle = editor.read(cx).editor_focus_handle();
                                            window.focus(&handle, cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(label)
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .px_5()
                            .py_3()
                            .bg(rgb(BAR))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(subtitle)),
                    )
                    .child(match active_editor {
                        Some(editor) => div()
                            .id("editor-scroll")
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .bg(rgb(CODE_BG))
                            .p_4()
                            .font_family("monospace")
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(rgb(TEXT))
                            .child(editor)
                            .into_any_element(),
                        None => div()
                            .id("code-preview")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .bg(rgb(CODE_BG))
                            .p_5()
                            .text_sm()
                            .font_family("monospace")
                            .text_color(rgb(TEXT))
                            .child(fallback_preview)
                            .into_any_element(),
                    }),
            )
    }

    fn render_notes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_note.clone();
        let content = self.note_content.clone().unwrap_or_default();
        let title = self
            .selected_note
            .clone()
            .unwrap_or_else(|| "No note selected".to_owned());

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(280.0))
                    .min_h_0()
                    .bg(rgb(RAIL))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .h(px(40.0))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("VAULT")
                            .child(format!("{} notes", self.note_keys.len())),
                    )
                    .child(
                        div()
                            .id("note-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_1()
                            .when(self.note_keys.is_empty(), |el| {
                                el.child(empty_row("No Markdown notes in this workspace"))
                            })
                            .children(self.note_keys.iter().enumerate().map(|(index, key)| {
                                let is_selected = selected.as_deref() == Some(key.as_str());
                                let key_for_click = key.clone();
                                let links = self
                                    .note_index
                                    .note(key)
                                    .map_or(0, |metadata| metadata.links.len());
                                div()
                                    .id(("note", index))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .px_2()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_sm()
                                    .when(is_selected, |el| {
                                        el.bg(rgb(ACCENT_BG)).text_color(rgb(ACCENT))
                                    })
                                    .when(!is_selected, |el| {
                                        el.text_color(rgb(TEXT))
                                            .hover(|style| style.bg(rgb(HOVER_BG)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_note(&key_for_click);
                                        cx.notify();
                                    }))
                                    .child(key.clone())
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child(format!("{links}")),
                                    )
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .px_5()
                            .py_3()
                            .bg(rgb(BAR))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(
                                "Markdown source preview · wikilinks and backlinks are indexed",
                            )),
                    )
                    .child(
                        div()
                            .id("note-preview")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_5()
                            .text_sm()
                            .font_family("monospace")
                            .text_color(rgb(TEXT))
                            .child(content),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(230.0))
                    .min_h_0()
                    .bg(rgb(PANEL))
                    .border_l_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .h(px(40.0))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("BACKLINKS")
                            .child(format!("{}", self.note_backlinks.len())),
                    )
                    .child(
                        div()
                            .id("backlink-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_1()
                            .when(self.note_backlinks.is_empty(), |el| {
                                el.child(empty_row("No notes link here yet"))
                            })
                            .children(self.note_backlinks.iter().enumerate().map(
                                |(index, source)| {
                                    let source_for_click = source.clone();
                                    div()
                                        .id(("backlink", index))
                                        .px_2()
                                        .py_2()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .text_sm()
                                        .text_color(rgb(TEXT))
                                        .hover(|style| style.bg(rgb(HOVER_BG)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_note(&source_for_click);
                                            cx.notify();
                                        }))
                                        .child(source.clone())
                                },
                            )),
                    ),
            )
    }

    fn render_remote(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected_host;
        let selected_host = selected.and_then(|index| self.hosts.get(index));

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(280.0))
                    .min_h_0()
                    .bg(rgb(RAIL))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_3()
                            .h(px(40.0))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("~/.ssh/config")
                            .child(format!("{} hosts", self.hosts.len())),
                    )
                    .child(
                        div()
                            .id("host-list")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_1()
                            .when(self.hosts.is_empty(), |el| {
                                el.child(empty_row(
                                    self.remote_error.clone().unwrap_or_else(|| {
                                        "No concrete SSH hosts found".to_owned()
                                    }),
                                ))
                            })
                            .children(self.hosts.iter().enumerate().map(|(index, host)| {
                                let is_selected = selected == Some(index);
                                div()
                                    .id(("host", index))
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .px_2()
                                    .py_2()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .when(is_selected, |el| el.bg(rgb(ACCENT_BG)))
                                    .when(!is_selected, |el| {
                                        el.hover(|style| style.bg(rgb(HOVER_BG)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_host = Some(index);
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if is_selected {
                                                rgb(ACCENT)
                                            } else {
                                                rgb(TEXT)
                                            })
                                            .child(host.alias.clone()),
                                    )
                                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                                        "{}@{}:{}",
                                        host.user.as_deref().unwrap_or("?"),
                                        host.hostname,
                                        host.port
                                    )))
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .px_5()
                            .py_3()
                            .bg(rgb(BAR))
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(
                                        selected_host
                                            .map(|host| host.alias.clone())
                                            .unwrap_or_else(|| "No host selected".to_owned()),
                                    ),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(
                                "Resolved from ~/.ssh/config · connection transport is next",
                            )),
                    )
                    .child(
                        div()
                            .id("host-detail")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_6()
                            .gap_4()
                            .when(selected_host.is_none(), |el| {
                                el.child(empty_row("Select a host to inspect its settings"))
                            })
                            .when_some(selected_host, |el, host| {
                                el.child(detail_row("Alias", host.alias.clone()))
                                    .child(detail_row("HostName", host.hostname.clone()))
                                    .child(detail_row(
                                        "User",
                                        host.user
                                            .clone()
                                            .unwrap_or_else(|| "(current user)".into()),
                                    ))
                                    .child(detail_row("Port", host.port.to_string()))
                                    .child(detail_row(
                                        "IdentityFile",
                                        if host.identity_files.is_empty() {
                                            "(none configured)".to_owned()
                                        } else {
                                            host.identity_files.join("\n")
                                        },
                                    ))
                                    .child(detail_row(
                                        "ProxyJump",
                                        host.proxy_jump
                                            .clone()
                                            .unwrap_or_else(|| "(none)".to_owned()),
                                    ))
                            }),
                    ),
            )
    }

    fn export_demo(&mut self, cx: &mut Context<Self>) {
        let fs = self.fs.clone();
        let result = (|| -> Result<String, String> {
            let project = Project::demo();
            let render = render_project(&project).map_err(|error| error.to_string())?;
            let bytes = render
                .to_wav_bytes(BitDepth::Bits16)
                .map_err(|error| error.to_string())?;
            let fs = fs.ok_or_else(|| "Workspace filesystem is unavailable".to_owned())?;
            fs.write("clippy-demo.wav", &bytes)
                .map_err(|error| error.to_string())?;
            Ok(format!(
                "Exported clippy-demo.wav · {:.2}s · {} frames · {} Hz",
                render.duration_seconds(),
                render.frames(),
                render.sample_rate
            ))
        })();

        match result {
            Ok(message) => {
                if !self.files.iter().any(|file| file == "clippy-demo.wav") {
                    self.files.push("clippy-demo.wav".to_owned());
                    self.files.sort();
                }
                self.music_status = Some(message);
            }
            Err(error) => {
                self.music_status = Some(format!("Export failed: {error}"));
            }
        }
        cx.notify();
    }

    fn render_music(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p_8()
            .gap_4()
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Music sketchpad"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(ACCENT))
                    .child("Deterministic synth engine · stereo mixer · 16/24-bit WAV export"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_3()
                    .p_5()
                    .rounded_lg()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_sm()
                            .child("Rust-native audio engine foundation is ready. The built-in demo sketch has a lead synth and bass track with per-track gain, pan, mute, and solo."),
                    )
                    .child(
                        div()
                            .id("music-export-demo")
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(ACCENT_BG))
                            .text_color(rgb(ACCENT))
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(HOVER_BG)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.export_demo(cx);
                            }))
                            .child("Export demo WAV to workspace"),
                    )
                    .when_some(self.music_status.clone(), |el, status| {
                        el.child(div().text_xs().text_color(rgb(MUTED)).child(status))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Planned next: real-time device output, timeline/sequencer UI, sampler and drum instruments, MIDI input, effects."),
                    ),
            )
    }
}

impl Render for Workbench {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;
        let content = match active {
            Module::Code => self.render_code(cx).into_any_element(),
            Module::Notes => self.render_notes(cx).into_any_element(),
            Module::Remote => self.render_remote(cx).into_any_element(),
            Module::Music => self.render_music(cx).into_any_element(),
        };

        div()
            .key_context("Workbench")
            .on_action(cx.listener(Self::save_current))
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .size_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(44.0))
                    .bg(rgb(BAR))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Clippy"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(self.workspace_name.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w(px(72.0))
                            .pt_3()
                            .gap_2()
                            .bg(rgb(RAIL))
                            .border_r_1()
                            .border_color(rgb(BORDER))
                            .children(Module::ALL.into_iter().map(|module| {
                                let is_active = module == active;
                                div()
                                    .id(module.id())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(56.0))
                                    .h(px(44.0))
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_xs()
                                    .when(is_active, |el| {
                                        el.bg(rgb(ACCENT_BG)).text_color(rgb(ACCENT))
                                    })
                                    .when(!is_active, |el| {
                                        el.text_color(rgb(MUTED))
                                            .hover(|style| style.bg(rgb(HOVER_BG)))
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select(module, cx);
                                    }))
                                    .child(module.label())
                            })),
                    )
                    .child(content),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .h(px(28.0))
                    .bg(rgb(BAR))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "{} notes · {} files · {} hosts",
                        self.note_keys.len(),
                        self.files.len(),
                        self.hosts.len()
                    ))
                    .child("GPUI 0.3 · GPL-3.0-or-later"),
            )
    }
}

fn empty_row(message: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px_2()
        .py_3()
        .text_sm()
        .text_color(rgb(MUTED))
        .child(message.into())
}

fn detail_row(label: &'static str, value: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        .child(div().text_sm().child(value.into()))
}

fn preview_text(text: &str) -> String {
    if text.is_empty() {
        return "(empty file)".to_owned();
    }
    if text.len() <= PREVIEW_LIMIT_BYTES {
        return text.to_owned();
    }

    let mut end = PREVIEW_LIMIT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n\n… preview truncated ({} bytes total) …",
        &text[..end],
        text.len()
    )
}

fn collect_workspace_files(root: &Path, relative: &Path, files: &mut Vec<String>) {
    if files.len() >= FILE_SCAN_LIMIT {
        return;
    }

    let Ok(entries) = fs::read_dir(root.join(relative)) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        if files.len() >= FILE_SCAN_LIMIT {
            break;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }

        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') || matches!(name, "target" | "node_modules") {
            continue;
        }

        let child = relative.join(name);
        if file_type.is_dir() {
            collect_workspace_files(root, &child, files);
        } else if file_type.is_file() {
            files.push(child.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn load_ssh_hosts() -> (Vec<ResolvedHost>, Option<String>) {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return (Vec::new(), None);
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    if !path.exists() {
        return (Vec::new(), None);
    }

    match fs::read_to_string(&path) {
        Ok(text) => {
            let config = SshConfig::parse(&text);
            let hosts = config
                .host_aliases()
                .into_iter()
                .filter_map(|alias| config.resolve(alias).ok())
                .collect();
            (hosts, None)
        }
        Err(error) => (
            Vec::new(),
            Some(format!("Could not read {}: {error}", path.display())),
        ),
    }
}

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    application().run(move |cx: &mut App| {
        bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1180.0), px(760.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| Workbench::new(root, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn preview_truncates_on_a_utf8_boundary() {
        let short = "hello";
        assert_eq!(preview_text(short), short);
        assert_eq!(preview_text(""), "(empty file)");

        let long = format!("{}é", "a".repeat(PREVIEW_LIMIT_BYTES - 1));
        let preview = preview_text(&long);
        assert!(preview.contains("preview truncated (24001 bytes total)"));
        assert!(preview.starts_with(&"a".repeat(PREVIEW_LIMIT_BYTES - 1)));
        assert!(!preview.contains('é'));
    }

    #[test]
    fn file_collection_skips_hidden_heavy_and_symlinked_entries() {
        let root = temp_dir("collect");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("README.md"), "readme").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("target/debug.txt"), "skip").unwrap();
        fs::write(root.join(".git/config"), "skip").unwrap();

        let mut files = Vec::new();
        collect_workspace_files(&root, Path::new(""), &mut files);

        assert_eq!(files, ["README.md", "src/main.rs"]);
        fs::remove_dir_all(&root).unwrap();
    }

    fn temp_dir(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("clippy-ui-{label}-{}-{unique}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        root
    }
}

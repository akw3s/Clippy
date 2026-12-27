//! GPUI workbench shell for Studio.

use gpui::{
    App, Bounds, Context, SharedString, Window, WindowBounds, WindowOptions, div, prelude::*, px,
    rgb, size,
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

    fn tagline(self) -> &'static str {
        match self {
            Self::Code => "Editor · LSP · terminal · Git",
            Self::Notes => "Markdown vault · wikilinks · backlinks · search",
            Self::Remote => "SSH hosts · configurations · transfers",
            Self::Music => "Sequencer · instruments · WAV export",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Self::Code => {
                "The workbench will host a native text editor backed by the UTF-8 \
                 buffer, undo/redo, and root-confined filesystem foundation."
            }
            Self::Notes => {
                "Local Markdown vaults, wikilinks, tags, and backlinks are already \
                 indexed by the headless notes engine. The rendered vault view lands next."
            }
            Self::Remote => {
                "OpenSSH client config parsing and host resolution are ready. \
                 Connection management, terminals, and SFTP come after the shell."
            }
            Self::Music => {
                "A focused music sketchpad is planned after the workbench: transport, \
                 sequencing, built-in instruments, effects, and offline export."
            }
        }
    }

    fn foundation(self) -> &'static str {
        match self {
            Self::Code => "studio-editor · studio-kernel",
            Self::Notes => "studio-notes",
            Self::Remote => "studio-remote",
            Self::Music => "studio-audio (planned)",
        }
    }
}

struct Workbench {
    active: Module,
    workspace: SharedString,
}

impl Workbench {
    fn select(&mut self, module: Module, cx: &mut Context<Self>) {
        if self.active != module {
            self.active = module;
            cx.notify();
        }
    }
}

impl Render for Workbench {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;

        div()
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
                            .child("Studio"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(self.workspace.clone()),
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
                                    .when(!is_active, |el| el.text_color(rgb(MUTED)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select(module, cx);
                                    }))
                                    .child(module.label())
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .p_8()
                            .gap_4()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(active.label()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(ACCENT))
                                    .child(active.tagline()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_3()
                                    .p_5()
                                    .rounded_lg()
                                    .bg(rgb(PANEL))
                                    .border_1()
                                    .border_color(rgb(BORDER))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(TEXT))
                                            .child(active.summary()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child("Foundation: "),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child(active.foundation()),
                                    ),
                            ),
                    ),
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
                    .child("Ready")
                    .child("GPUI 0.3 · GPL-3.0-or-later"),
            )
    }
}

fn main() {
    let workspace = std::env::current_dir()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "No workspace".to_owned());

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1100.0), px(720.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| Workbench {
                    active: Module::Code,
                    workspace: workspace.clone().into(),
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

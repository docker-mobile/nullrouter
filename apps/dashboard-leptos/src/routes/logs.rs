//! Router console logs, streamed by the events service.
//!
//! # Layout
//!
//! A fixed-height terminal pane that scrolls itself, with the connection state in the header where it
//! cannot be scrolled away. Filters, copy and autoscroll are local view state: the log lines themselves
//! still come only from the SSE stream, and a filtered line is hidden rather than rewritten.

use leptos::prelude::*;

use crate::t;
use serde::Deserialize;

use crate::api::sse::{self, Connection};
use crate::ui::{
    Button, ButtonGroup, ButtonGroupOrientation, ButtonSize, ButtonVariant, Card, ConnectionDot,
    PageBody, PageHeader, Spinner, Toggle, use_toasts,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConsoleFrame {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    logs: Vec<serde_json::Value>,
    #[serde(default)]
    lines: Vec<serde_json::Value>,
}

/// How many lines are kept. A console that grows without bound eventually stalls the tab.
const MAX_LINES: usize = 500;

/// The visible subset of the transcript. `All` is the default; nothing is rewritten to fit a level.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LogLevel {
    /// Show every line.
    #[default]
    All,
    /// Errors and panics.
    Error,
    /// Warnings.
    Warn,
    /// Informational lines.
    Info,
    /// Debug lines.
    Debug,
}

impl LogLevel {
    /// The label used by the filter buttons.
    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Error => "Error",
            Self::Warn => "Warn",
            Self::Info => "Info",
            Self::Debug => "Debug",
        }
    }
}

/// Read a level from the line's own words. An untagged line belongs to `All` only.
pub fn line_level(line: &str) -> LogLevel {
    let lower = line.to_lowercase();
    if lower.contains("error") || lower.contains("panic") {
        LogLevel::Error
    } else if lower.contains("warn") {
        LogLevel::Warn
    } else if lower.contains("info") {
        LogLevel::Info
    } else if lower.contains("debug") {
        LogLevel::Debug
    } else {
        LogLevel::All
    }
}

/// Whether a line belongs in the selected view.
pub fn matches_level(line: &str, filter: LogLevel) -> bool {
    filter == LogLevel::All || line_level(line) == filter
}

#[cfg(target_arch = "wasm32")]
async fn copy_logs(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(window.navigator().clipboard().write_text(text))
        .await
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unused_async, reason = "mirrors the wasm signature")]
async fn copy_logs(_text: &str) -> bool {
    false
}

#[component]
pub fn Logs() -> impl IntoView {
    let (lines, set_lines) = signal(Vec::<String>::new());
    let (connection, set_connection) = signal(Connection::default());
    let (paused, set_paused) = signal(false);
    let (level, set_level) = signal(LogLevel::default());
    let (autoscroll, set_autoscroll) = signal(true);
    // True once the stream has applied a frame to the screen. The spinner means "nothing has arrived
    // yet"; once a frame is through, an empty view is the filter's doing, not a missing feed.
    let (has_frame, set_has_frame) = signal(false);
    let viewport = NodeRef::<leptos::html::Div>::new();
    let toasts = use_toasts();

    // Stored, not bound as `_stream`: `Stream`'s Drop closes the EventSource, so a discarded handle would
    // open and immediately shut the socket.
    let stream = StoredValue::new_local(None::<sse::Stream>);
    Effect::new(move |_| {
        stream.set_value(sse::subscribe_named(
            "/api/translator/console-logs/stream",
            "console_logs",
            set_connection,
            move |frame: ConsoleFrame| {
                // Pausing freezes what is on screen without unsubscribing: the stream keeps its place in
                // the server's buffer, so resuming continues from where it was rather than from a gap.
                if paused.get_untracked() {
                    return;
                }
                set_has_frame.set(true);
                let incoming = if frame.lines.is_empty() {
                    frame.logs
                } else {
                    frame.lines
                };
                let incoming = incoming
                    .into_iter()
                    .map(|line| match line {
                        serde_json::Value::String(text) => text,
                        value => value.to_string(),
                    })
                    .collect::<Vec<_>>();
                if frame.kind == "clear" || frame.kind == "init" {
                    set_lines.set(incoming);
                } else if !incoming.is_empty() {
                    set_lines.update(|existing| {
                        existing.extend(incoming);
                        if existing.len() > MAX_LINES {
                            existing.drain(..existing.len() - MAX_LINES);
                        }
                    });
                }
            },
        ));
    });

    let visible = Memo::new(move |_| {
        let selected = level.get();
        lines
            .get()
            .into_iter()
            .filter(|line| matches_level(line, selected))
            .collect::<Vec<_>>()
    });

    // Follow the tail only while the reader has not pinned the pane. Reading `lines` keeps this in
    // step with new frames; the DOM write touches scroll position, not layout.
    Effect::new(move |_| {
        let _ = lines.get();
        if let (true, Some(element)) = (autoscroll.get_untracked(), viewport.get()) {
            element.set_scroll_top(element.scroll_height());
        }
    });

    let heading = t!("nav.logs");
    let blurb = t!("logs.description");
    let waiting = t!("logs.waiting");
    let clear_label = t!("logs.clear");
    let pause_label = t!("logs.pause");
    let resume_label = t!("logs.resume");
    let live_label = Signal::derive(move || connection.get().label().to_owned());
    let live = Signal::derive(move || connection.get().is_live());
    let levels = [
        LogLevel::All,
        LogLevel::Error,
        LogLevel::Warn,
        LogLevel::Info,
        LogLevel::Debug,
    ];

    view! {
        <PageHeader title=heading description=blurb>
            <ConnectionDot live=live label=live_label />
        </PageHeader>

        <PageBody>
            <Card>
                <div class="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-2.5">
                    <div class="flex items-center gap-1 text-xs text-muted-foreground">
                        <span class="font-mono">{move || format_count(visible.get().len())}</span>
                        <span>{t!("logs.lines")}</span>
                    </div>
                    <div class="flex flex-wrap items-center gap-2">
                        <ButtonGroup orientation=ButtonGroupOrientation::Horizontal label="Log level">
                            {move || {
                                let selected = level.get();
                                levels
                                    .into_iter()
                                    .map(|choice| {
                                        let variant = if selected == choice {
                                            ButtonVariant::Secondary
                                        } else {
                                            ButtonVariant::Ghost
                                        };
                                        view! {
                                            <Button
                                                label=choice.label().to_owned()
                                                variant=variant
                                                size=ButtonSize::Sm
                                                on_click=Callback::new(move |()| set_level.set(choice))
                                            />
                                        }
                                    })
                                    .collect_view()
                            }}
                        </ButtonGroup>
                        <Toggle
                            label="Follow tail"
                            pressed=autoscroll
                            on_change=Callback::new(move |next: bool| set_autoscroll.set(next))
                        />
                        {move || {
                            let text = if paused.get() { resume_label.clone() } else { pause_label.clone() };
                            view! {
                                <Button
                                    label=text
                                    variant=ButtonVariant::Ghost
                                    size=ButtonSize::Sm
                                    on_click=Callback::new(move |()| set_paused.update(|value| *value = !*value))
                                />
                            }
                        }}
                        <Button
                            label="Copy"
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Sm
                            on_click=Callback::new(move |()| {
                                let text = visible.get_untracked().join("\n");
                                let toasts = toasts;
                                leptos::task::spawn_local(async move {
                                    if copy_logs(&text).await {
                                        toasts.success("Log lines copied.");
                                    } else {
                                        toasts.error("Could not copy the log lines.");
                                    }
                                });
                            })
                        />
                        <Button
                            label=clear_label
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Sm
                            on_click=Callback::new(move |()| set_lines.set(Vec::new()))
                        />
                    </div>
                </div>
                <div
                    node_ref=viewport
                    class="flex min-h-[20rem] max-h-[65dvh] flex-col overflow-y-auto bg-muted/20 px-4 py-3"
                >
                    {move || {
                        let current = visible.get();
                        if current.is_empty() {
                            if has_frame.get() {
                                // A muted line, not the spinner: the feed is delivering, so an empty
                                // view is the filter's doing. Same voice and size as the waiting line.
                                view! {
                                    <div class="grid flex-1 place-items-center">
                                        <p class="text-sm text-muted-foreground">
                                            "No lines match this filter."
                                        </p>
                                    </div>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="grid flex-1 place-items-center">
                                        <div class="flex items-center gap-2 text-sm text-muted-foreground">
                                            <Spinner />
                                            <span>{waiting.clone()}</span>
                                        </div>
                                    </div>
                                }
                                    .into_any()
                            }
                        } else {
                            view! {
                                <div class="space-y-0.5 font-mono text-xs leading-relaxed">
                                    {current
                                        .into_iter()
                                        .map(|line| {
                                            let tone = match line_level(&line) {
                                                LogLevel::Error => "text-destructive",
                                                LogLevel::Warn => "text-warning-emphasis",
                                                _ => "text-foreground/90",
                                            };
                                            view! {
                                                <pre class=format!("whitespace-pre-wrap break-words {tone}")>{line}</pre>
                                            }
                                        })
                                        .collect_view()}
                                </div>
                            }
                                .into_any()
                        }
                    }}
                </div>
            </Card>
        </PageBody>
    }
}

/// Group digits without pulling in a formatting crate.
fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{LogLevel, format_count, line_level, matches_level};

    #[test]
    fn line_counts_are_grouped() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(500), "500");
        assert_eq!(format_count(1234), "1,234");
    }

    #[test]
    fn levels_are_read_from_the_line_itself() {
        assert_eq!(line_level("ERROR upstream refused"), LogLevel::Error);
        assert_eq!(line_level("WARN cooldown"), LogLevel::Warn);
        assert_eq!(line_level("INFO ready"), LogLevel::Info);
        assert_eq!(line_level("DEBUG frame"), LogLevel::Debug);
        assert_eq!(line_level("plain text"), LogLevel::All);
    }

    #[test]
    fn filtering_never_rewrites_a_line() {
        assert!(matches_level("ERROR failed", LogLevel::Error));
        assert!(!matches_level("ERROR failed", LogLevel::Info));
        assert!(matches_level("plain text", LogLevel::All));
        assert_eq!(LogLevel::Warn.label(), "Warn");
    }
}

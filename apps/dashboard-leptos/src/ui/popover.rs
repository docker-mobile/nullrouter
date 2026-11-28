//! Popover: a small, controlled floating panel.
//!
//! The open flag belongs to the caller. The scrim is a real button rather than a document-level
//! listener, so closing on an outside click works without injecting JavaScript and remains keyboard
//! reachable. Escape is handled on the panel itself.

use leptos::prelude::*;

/// Which edge of the trigger the panel lines up with.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PopoverAlign {
    /// Reading-start aligned.
    #[default]
    Start,
    /// Reading-end aligned.
    End,
    /// Centred on the trigger.
    Center,
}

impl PopoverAlign {
    const fn classes(self) -> &'static str {
        match self {
            Self::Start => "start-0 origin-top-left",
            Self::End => "end-0 origin-top-right",
            Self::Center => "start-1/2 -translate-x-1/2 origin-top",
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::End => "end",
            Self::Center => "center",
        }
    }
}

/// A controlled popover with a caller-supplied trigger and body.
#[component]
pub fn Popover(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_open_change: Callback<bool>,
    #[prop(optional)] align: Option<PopoverAlign>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
    trigger: Children,
    #[prop(optional)] mut children: Option<Children>,
) -> impl IntoView {
    let align = align.unwrap_or_default();
    let alignment = align.classes();
    let extra = class.unwrap_or_default();
    let panel = format!(
        "absolute z-50 mt-1 min-w-56 rounded-lg border border-border bg-popover p-2 \
         text-popover-foreground shadow-popover animate-in fade-in zoom-in-95 \
         duration-[120ms] {alignment} {extra}"
    );
    let root = "relative inline-flex max-w-full".to_owned();
    let close = move || on_open_change.run(false);

    view! {
        <div class=root data-align=align.as_str()>
            <button
                type="button"
                class="inline-flex items-center gap-1.5 rounded-md outline-none \
                       focus-visible:ring-[3px] focus-visible:ring-ring/50"
                aria-haspopup="dialog"
                aria-expanded=move || open.get().to_string()
                aria-label=label
                on:click=move |_| on_open_change.run(!open.get_untracked())
            >
                {trigger()}
            </button>
            {move || {
                if open.get() {
                    Some(
                        view! {
                            <div class="contents">
                                <button
                                    type="button"
                                    class="fixed inset-0 z-40 cursor-default"
                                    aria-label="Close popover"
                                    on:click=move |_| close()
                                />
                                <div
                                    class=panel.clone()
                                    role="dialog"
                                    tabindex="-1"
                                    on:keydown=move |event: leptos::ev::KeyboardEvent| {
                                        if event.key().as_str() == "Escape" {
                                            close();
                                        }
                                    }
                                >
                                    {children.take().map(|body| body())}
                                </div>
                            </div>
                        }
                        .into_any(),
                    )
                } else {
                    None
                }
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{PopoverAlign, PopoverAlign::Center, PopoverAlign::End, PopoverAlign::Start};

    #[test]
    fn alignments_are_distinct_and_stable() {
        assert!(Start.classes().contains("start-0"));
        assert!(End.classes().contains("end-0"));
        assert!(Center.classes().contains("start-1/2"));
        assert_ne!(Start.as_str(), End.as_str());
        assert_eq!(Center.as_str(), "center");
    }
}

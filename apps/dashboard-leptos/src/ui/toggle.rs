//! Toggle: a controlled on/off button.
//!
//! `aria-pressed` is the state, and the visual treatment follows the same flag. A caller that sends a
//! write and is refused simply leaves the signal false; the control never flips itself optimistically.

use leptos::prelude::*;

use super::icon::{Icon, IconName};

/// Classes for one state. Kept as a pure function so the contract is testable.
pub fn toggle_class(pressed: bool) -> &'static str {
    if pressed {
        "border-brand/50 bg-brand/15 text-brand"
    } else {
        "border-border bg-background text-muted-foreground hover:bg-accent hover:text-accent-foreground"
    }
}

/// A controlled toggle. Pass `label` for a text button or `aria_label` for an icon-only one.
#[component]
pub fn Toggle(
    #[prop(into)] pressed: Signal<bool>,
    #[prop(into)] on_change: Callback<bool>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] icon: Option<IconName>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let extra = class.unwrap_or_default();
    let name = aria_label.filter(|text| !text.trim().is_empty());
    let text = label.filter(|value| !value.trim().is_empty());

    view! {
        <button
            type="button"
            class=move || {
                format!(
                    "inline-flex h-8 shrink-0 items-center justify-center gap-1.5 rounded-md border \
                     px-2.5 text-xs font-medium outline-none transition-colors \
                     focus-visible:ring-[3px] focus-visible:ring-ring/50 {} {}",
                    toggle_class(pressed.get()),
                    extra
                )
            }
            aria-pressed=move || pressed.get().to_string()
            aria-label=name
            on:click=move |_| on_change.run(!pressed.get_untracked())
        >
            {icon.map(|glyph| view! { <Icon name=glyph class="size-3.5" /> })}
            {text.map(|value| view! { <span>{value}</span> })}
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::toggle_class;

    #[test]
    fn pressed_and_unpressed_states_use_different_tokens() {
        assert!(toggle_class(true).contains("bg-brand/15"));
        assert!(toggle_class(false).contains("bg-background"));
        assert_ne!(toggle_class(true), toggle_class(false));
    }
}

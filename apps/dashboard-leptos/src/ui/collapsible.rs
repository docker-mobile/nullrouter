//! Collapsible: a single controlled disclosure with separate trigger and content parts.
//!
//! The open flag and the callback are passed to each part explicitly. There is no context-created
//! fallback signal: a caller that forgets to thread state gets a compile error, not a control that
//! silently stops agreeing with the rest of the page.

use leptos::prelude::*;

/// The two states, with the grid-row class that animates between them.
pub fn collapsible_state(open: bool) -> (&'static str, &'static str) {
    if open {
        ("open", "grid-rows-[1fr]")
    } else {
        ("closed", "grid-rows-[0fr]")
    }
}

/// The wrapper for a trigger and its content.
#[component]
pub fn Collapsible(
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    view! { <div class=class.unwrap_or_default()>{children()}</div> }
}

/// The button that asks the caller to change the open flag.
#[component]
pub fn CollapsibleTrigger(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_toggle: Callback<()>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let classes = format!(
        "inline-flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 \
         text-start text-sm font-medium text-foreground outline-none transition-colors \
         hover:bg-accent hover:text-accent-foreground \
         focus-visible:ring-[3px] focus-visible:ring-ring/50 {}",
        class.unwrap_or_default()
    );

    view! {
        <button
            type="button"
            class=classes
            data-state=move || collapsible_state(open.get()).0
            aria-expanded=move || open.get().to_string()
            on:click=move |_| on_toggle.run(())
        >
            {children()}
        </button>
    }
}

/// Content whose height follows the controlled flag via CSS grid rows.
#[component]
pub fn CollapsibleContent(
    #[prop(into)] open: Signal<bool>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let inner = format!("min-h-0 {}", class.unwrap_or_default());

    view! {
        <div
            class="grid overflow-hidden transition-[grid-template-rows] duration-[240ms] \
                   ease-[cubic-bezier(0.22,1,0.36,1)]"
            class=("grid-rows-[1fr]", move || open.get())
            class=("grid-rows-[0fr]", move || !open.get())
            data-state=move || collapsible_state(open.get()).0
        >
            <div class=inner>{children()}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::collapsible_state;

    #[test]
    fn the_grid_rows_track_the_controlled_flag() {
        assert_eq!(collapsible_state(true).1, "grid-rows-[1fr]");
        assert_eq!(collapsible_state(false).1, "grid-rows-[0fr]");
        assert_eq!(collapsible_state(true).0, "open");
    }
}

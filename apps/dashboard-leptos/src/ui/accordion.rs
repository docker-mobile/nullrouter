//! Accordion: a controlled disclosure list.
//!
//! Each item receives its own `open` signal and `on_open_change` callback. The list itself owns no
//! state and does not decide whether opening one row closes another — that is a caller decision, and
//! keeping it there means the component can serve both single-open and multi-open lists.

use leptos::prelude::*;

use super::icon::{Icon, IconName};

/// The two visual states an item can render.
pub fn accordion_state(open: bool) -> (&'static str, &'static str) {
    if open {
        ("open", "rotate-180")
    } else {
        ("closed", "")
    }
}

/// The list container. Dividers are token-coloured, not a bespoke border.
#[component]
pub fn Accordion(
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    view! {
        <div class=format!("w-full divide-y divide-border {}", class.unwrap_or_default())>
            {children()}
        </div>
    }
}

/// One disclosure row.
#[component]
pub fn AccordionItem(
    /// Stable id used for `aria-controls`; must be unique on the page.
    #[prop(into)]
    id: String,
    /// The always-visible question or section name.
    #[prop(into)]
    title: String,
    /// Whether this row is expanded.
    #[prop(into)]
    open: Signal<bool>,
    /// Called with the next state when the header is activated.
    #[prop(into)]
    on_open_change: Callback<bool>,
    #[prop(optional, into)] class: Option<String>,
    #[prop(optional)] mut children: Option<Children>,
) -> impl IntoView {
    let trigger_id = format!("{id}-trigger");
    let panel_id = format!("{id}-panel");
    let classes = format!("py-1 {}", class.unwrap_or_default());

    view! {
        <div class=classes>
            <h3>
                <button
                    type="button"
                    id=trigger_id.clone()
                    class="flex w-full items-center justify-between gap-3 rounded-md px-1 py-2 \
                           text-start text-sm font-medium text-foreground outline-none \
                           transition-colors hover:text-brand \
                           focus-visible:ring-[3px] focus-visible:ring-ring/50"
                    aria-expanded=move || open.get().to_string()
                    aria-controls=panel_id.clone()
                    on:click=move |_| on_open_change.run(!open.get_untracked())
                >
                    <span class="min-w-0 truncate">{title}</span>
                    <span class=("rotate-180", move || open.get())>
                        <Icon name=IconName::ChevronDown class="size-4 shrink-0 text-muted-foreground" />
                    </span>
                </button>
            </h3>
            {move || {
                open.get().then(|| {
                    children.take().map(|content| {
                        view! {
                            <div id=panel_id.clone() role="region" aria-labelledby=trigger_id.clone() class="nr-panel-enter px-1 pb-2">
                                {content()}
                            </div>
                        }
                    })
                })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::accordion_state;

    #[test]
    fn open_and_closed_states_differ_in_aria_value_and_chevron_rotation() {
        assert_eq!(accordion_state(true), ("open", "rotate-180"));
        assert_eq!(accordion_state(false), ("closed", ""));
    }
}

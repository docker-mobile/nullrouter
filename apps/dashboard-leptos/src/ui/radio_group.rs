//! Radio group: a controlled set of mutually exclusive choices.
//!
//! Native radio inputs keep the keyboard behaviour (arrow keys, roving focus) that a div-based
//! replica would have to reimplement. The group owns no selection: `value` and `on_change` come from
//! the caller, so a rejected write cannot leave the control claiming a choice that was not applied.

use leptos::prelude::*;

/// One choice.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RadioOption {
    /// Stable value reported to `on_change`.
    pub value: String,
    /// Visible label.
    pub label: String,
    /// Optional second line.
    pub description: Option<String>,
}

/// Whether an option is selected. Pure, so it can be tested without a DOM.
pub fn is_selected(current: &str, candidate: &str) -> bool {
    current == candidate
}

/// A controlled radio group.
#[component]
pub fn RadioGroup(
    #[prop(into)] options: Signal<Vec<RadioOption>>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_change: Callback<String>,
    #[prop(into)] name: String,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let classes = format!("space-y-1.5 {}", class.unwrap_or_default());

    view! {
        <fieldset class=classes>
            {label.map(|text| view! { <legend class="mb-1 text-xs font-medium text-muted-foreground">{text}</legend> })}
            {move || {
                options
                    .get()
                    .into_iter()
                    .map(|option| {
                        let selected = is_selected(&value.get(), &option.value);
                        let option_value = option.value.clone();
                        view! {
                            <label class="flex cursor-pointer items-start gap-2.5 rounded-md px-2 py-1.5 \
                                          transition-colors hover:bg-accent focus-within:ring-[3px] \
                                          focus-within:ring-ring/50">
                                <input
                                    type="radio"
                                    name=name.clone()
                                    value=option.value.clone()
                                    checked=selected
                                    class="mt-0.5 size-4 shrink-0 accent-brand"
                                    on:change=move |_| on_change.run(option_value.clone())
                                />
                                <span class="min-w-0 space-y-0.5">
                                    <span class="block truncate text-sm text-foreground">{option.label}</span>
                                    {option.description.map(|text| {
                                        view! { <span class="block text-xs text-muted-foreground">{text}</span> }
                                    })}
                                </span>
                            </label>
                        }
                    })
                    .collect_view()
            }}
        </fieldset>
    }
}

#[cfg(test)]
mod tests {
    use super::{RadioOption, is_selected};

    #[test]
    fn selection_is_an_exact_value_match() {
        assert!(is_selected("gateway", "gateway"));
        assert!(!is_selected("gateway", "Gateway"));
        assert!(!is_selected("", "gateway"));
    }

    #[test]
    fn an_option_keeps_its_description_when_present() {
        let option = RadioOption {
            value: "a".to_owned(),
            label: "A".to_owned(),
            description: Some("first".to_owned()),
        };
        assert_eq!(option.description.as_deref(), Some("first"));
    }
}

//! Scroll areas: a keyboard-scrollable region with a themed scrollbar.
//!
//! This is a CSS primitive, not a virtualised widget. It does not measure rows, schedule frames or
//! install a JS resize observer: the browser already scrolls, and a `tabindex` plus a focus ring makes
//! that scroll reachable from the keyboard. The global scrollbar rules in `input.css` supply the rest.

use leptos::prelude::*;

/// Classes for the scrollable box. `extra` is appended by the caller.
pub fn scroll_area_class(extra: &str) -> String {
    format!(
        "relative min-h-0 overflow-auto rounded-md outline-none \
         focus-visible:ring-[3px] focus-visible:ring-ring/50 {}",
        extra
    )
}

/// A bounded, keyboard-accessible scroll region.
#[component]
pub fn ScrollArea(
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] max_height: Option<String>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let classes = scroll_area_class(&class.unwrap_or_default());
    let name = label.unwrap_or_else(|| "Scrollable content".to_owned());
    let style = max_height
        .filter(|value| !value.trim().is_empty())
        .map_or_else(String::new, |value| format!("max-height: {value};"));

    view! {
        <div
            class=classes
            style=style
            tabindex="0"
            role="region"
            aria-label=name
        >
            {children()}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::scroll_area_class;

    #[test]
    fn a_scroll_region_is_focusable_and_keeps_caller_classes() {
        let classes = scroll_area_class("max-h-64");
        assert!(classes.contains("overflow-auto"));
        assert!(classes.contains("focus-visible:ring-[3px]"));
        assert!(classes.contains("max-h-64"));
    }

    #[test]
    fn no_extra_classes_still_produce_a_valid_class_list() {
        assert!(!scroll_area_class("").contains("  "));
    }
}

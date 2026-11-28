//! Tooltips, without a widget library or a single signal.
//!
//! Visibility is a CSS concern: the wrapper is a Tailwind `group/nr-tip`, and the bubble appears on
//! hover or on `focus-within`. That gives keyboard and pointer users the same information, and it
//! keeps state out of a component whose only job is to label something else.
//!
//! The bubble is `aria-hidden`: the trigger already carries its own accessible name (in the sidebar
//! the label stays in the DOM while collapsed, only transparent), so reading the same words twice
//! would be noise. `role="tooltip"` without `aria-describedby` would promise an association this
//! wrapper cannot make without reaching into its child.

use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;

/// Which side of the trigger the bubble sits on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TooltipSide {
    /// Above the trigger.
    #[default]
    Top,
    /// Below the trigger.
    Bottom,
    /// Leading edge, respecting text direction.
    Start,
    /// Trailing edge, respecting text direction.
    End,
}

impl TooltipSide {
    /// Positioning classes. Logical `start`/`end` keep the bubble on the right side in RTL.
    const fn classes(self) -> &'static str {
        match self {
            Self::Top => "bottom-full start-0 mb-1.5",
            Self::Bottom => "top-full start-0 mt-1.5",
            Self::Start => "end-full me-1.5 top-1/2 -translate-y-1/2",
            Self::End => "start-full ms-1.5 top-1/2 -translate-y-1/2",
        }
    }
}

// An id per tooltip instance, so more than one can be mounted without duplicate attributes.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> String {
    format!("nr-tip-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed))
}

/// A label for one focusable child.
#[component]
pub fn Tooltip(
    /// The words shown on hover or keyboard focus.
    #[prop(into)]
    label: String,
    /// Which side to show it on.
    #[prop(optional)]
    side: Option<TooltipSide>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let side = side.unwrap_or_default();
    let wrapper = format!(
        "group/nr-tip relative inline-flex max-w-full {}",
        class.unwrap_or_default()
    );
    let bubble = format!(
        "pointer-events-none absolute z-50 w-max max-w-56 rounded-md border border-border \
         bg-popover px-2 py-1 text-xs leading-snug text-popover-foreground shadow-popover \
         opacity-0 transition-opacity duration-[120ms] ease-[cubic-bezier(0.22,1,0.36,1)] \
         group-hover/nr-tip:opacity-100 group-focus-within/nr-tip:opacity-100 {}",
        side.classes()
    );
    let id = next_id();

    view! {
        <span class=wrapper>
            {children()}
            <span id=id class=bubble aria-hidden="true">
                {label}
            </span>
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::TooltipSide;

    #[test]
    fn each_side_has_a_distinct_position() {
        let all = [
            TooltipSide::Top,
            TooltipSide::Bottom,
            TooltipSide::Start,
            TooltipSide::End,
        ];
        for (index, side) in all.iter().enumerate() {
            for other in all.iter().skip(index + 1) {
                assert_ne!(side.classes(), other.classes());
            }
        }
    }

    #[test]
    fn inline_sides_use_logical_properties() {
        assert!(TooltipSide::Start.classes().contains("end-full"));
        assert!(TooltipSide::End.classes().contains("start-full"));
    }
}

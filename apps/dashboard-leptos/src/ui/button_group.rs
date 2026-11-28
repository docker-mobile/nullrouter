//! Button groups: a row or column of related controls that share their touching edges.
//!
//! Only the container classes are owned here. Buttons inside stay ordinary `Button`s or links with
//! `button_class`, so their variants and controlled disabled/busy behaviour are unchanged.

use leptos::prelude::*;

use super::misc::Separator;

/// Which way the controls are arranged.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ButtonGroupOrientation {
    /// A horizontal row; touching corners are squared.
    #[default]
    Horizontal,
    /// A vertical stack; touching corners are squared.
    Vertical,
}

impl ButtonGroupOrientation {
    /// Edge-joining classes. Literal strings so Tailwind's source scanner can find the variants.
    const fn classes(self) -> &'static str {
        match self {
            Self::Horizontal => {
                "inline-flex w-fit items-stretch \
                 [&>*:not(:first-child)]:rounded-l-none [&>*:not(:last-child)]:rounded-r-none"
            }
            Self::Vertical => {
                "inline-flex flex-col items-stretch \
                 [&>*:not(:first-child)]:rounded-t-none [&>*:not(:last-child)]:rounded-b-none"
            }
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }
}

/// A group of controls. `role="group"` gives screen readers the relationship.
#[component]
pub fn ButtonGroup(
    #[prop(optional)] orientation: Option<ButtonGroupOrientation>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let orientation = orientation.unwrap_or_default();
    let classes = format!("{} {}", orientation.classes(), class.unwrap_or_default());

    view! {
        <div
            role="group"
            aria-label=label
            data-orientation=orientation.as_str()
            class=classes
        >
            {children()}
        </div>
    }
}

/// A hairline between grouped controls.
#[component]
pub fn ButtonGroupSeparator(
    #[prop(optional)] orientation: Option<ButtonGroupOrientation>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let orientation = orientation.unwrap_or_default();
    let classes = match orientation {
        ButtonGroupOrientation::Horizontal => "h-auto w-px self-stretch",
        ButtonGroupOrientation::Vertical => "h-px w-full",
    };

    view! { <Separator class=format!("{classes} {}", class.unwrap_or_default()) /> }
}

#[cfg(test)]
mod tests {
    use super::ButtonGroupOrientation;

    #[test]
    fn orientations_have_distinct_side_and_edge_classes() {
        assert!(
            ButtonGroupOrientation::Horizontal
                .classes()
                .contains("inline-flex")
        );
        assert!(
            ButtonGroupOrientation::Vertical
                .classes()
                .contains("flex-col")
        );
        assert_ne!(
            ButtonGroupOrientation::Horizontal.classes(),
            ButtonGroupOrientation::Vertical.classes()
        );
    }

    #[test]
    fn orientation_strings_are_stable_for_data_attributes() {
        assert_eq!(ButtonGroupOrientation::Horizontal.as_str(), "horizontal");
        assert_eq!(ButtonGroupOrientation::Vertical.as_str(), "vertical");
    }
}

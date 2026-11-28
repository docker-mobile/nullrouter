//! Input groups: a text control with leading or trailing decorative addons.
//!
//! The wrapper owns no value. The `Input` inside is the same controlled component used everywhere
//! else; `InputGroupInput` only removes its border so the group border is the single visible edge.

use leptos::prelude::*;

use super::input::Input;

/// Where an addon sits relative to the control.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputGroupAddonAlign {
    /// Before the control, respecting text direction.
    #[default]
    InlineStart,
    /// After the control, respecting text direction.
    InlineEnd,
}

impl InputGroupAddonAlign {
    const fn classes(self) -> &'static str {
        match self {
            Self::InlineStart => "order-first flex items-center gap-1.5 ps-2.5",
            Self::InlineEnd => "order-last flex items-center gap-1.5 pe-2.5",
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Self::InlineStart => "inline-start",
            Self::InlineEnd => "inline-end",
        }
    }
}

/// The bordered group. Use it around one [`InputGroupInput`] and zero or more addons.
#[component]
pub fn InputGroup(
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let classes = format!(
        "group/input-group flex h-9 w-full min-w-0 items-center rounded-md border border-input \
         bg-transparent shadow-xs transition-[color,box-shadow] outline-none \
         focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/40 \
         has-[[aria-invalid=true]]:border-destructive \
         dark:bg-input/20 {}",
        class.unwrap_or_default()
    );

    view! {
        <div role="group" aria-label=label class=classes>
            {children()}
        </div>
    }
}

/// Leading or trailing decoration. Glyphs inside are decorative; the input keeps the label.
#[component]
pub fn InputGroupAddon(
    #[prop(optional)] align: Option<InputGroupAddonAlign>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let align = align.unwrap_or_default();
    let classes = format!("{} {}", align.classes(), class.unwrap_or_default());

    view! {
        <span class=classes data-align=align.as_str() aria-hidden="true">
            {children()}
        </span>
    }
}

/// Static text inside the group.
#[component]
pub fn InputGroupText(
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    view! {
        <span class=format!("text-xs text-muted-foreground {}", class.unwrap_or_default())>
            {children()}
        </span>
    }
}

/// A controlled text input whose border comes from the surrounding group.
#[component]
pub fn InputGroupInput(
    #[prop(optional, into)] value: MaybeProp<String>,
    #[prop(optional)] on_input: Option<Callback<String>>,
    #[prop(optional, into)] placeholder: Option<String>,
    #[prop(optional, into)] input_type: Option<String>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional)] disabled: Option<Signal<bool>>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    // Leptos optional props take the bare value, not an `Option`. Convert once here so the wrapper
    // keeps the same call shape as every other controlled input in the dashboard.
    let on_input = on_input.unwrap_or_else(|| Callback::new(|_: String| {}));
    let disabled = disabled.unwrap_or_else(|| Signal::derive(|| false));

    view! {
        <Input
            value=value
            on_input=on_input
            placeholder=placeholder.unwrap_or_default()
            input_type=input_type.unwrap_or_else(|| "text".to_owned())
            aria_label=aria_label.unwrap_or_default()
            disabled=disabled
            class=format!(
                "min-w-0 flex-1 rounded-none border-0 bg-transparent px-0 shadow-none \
                 focus-visible:border-0 focus-visible:ring-0 dark:bg-transparent {}",
                class.unwrap_or_default()
            )
        />
    }
}

#[cfg(test)]
mod tests {
    use super::InputGroupAddonAlign;

    #[test]
    fn addon_alignment_uses_logical_padding() {
        assert!(
            InputGroupAddonAlign::InlineStart
                .classes()
                .contains("ps-2.5")
        );
        assert!(InputGroupAddonAlign::InlineEnd.classes().contains("pe-2.5"));
        assert_ne!(
            InputGroupAddonAlign::InlineStart.as_str(),
            InputGroupAddonAlign::InlineEnd.as_str()
        );
    }
}

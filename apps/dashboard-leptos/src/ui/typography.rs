//! Typography: the small set of text roles the dashboard actually uses.
//!
//! Roles, not raw sizes: a heading gets the display face, a caption gets the muted token, and a code
//! span gets the mono face. Callers cannot pick an arbitrary grey by hand, which is what keeps 35
//! locales from drifting into thirty shades of text.

use leptos::prelude::*;

/// Document level. The tag, not the size, is the primitive.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HeadingLevel {
    /// Page title.
    #[default]
    H1,
    /// Section title.
    H2,
    /// Subsection title.
    H3,
    /// A label that heads a short list.
    H4,
}

impl HeadingLevel {
    /// Size and weight from the shared type scale.
    const fn classes(self) -> &'static str {
        match self {
            Self::H1 => "font-display text-xl font-semibold tracking-tight",
            Self::H2 => "font-display text-base font-semibold tracking-tight",
            Self::H3 => "text-sm font-semibold tracking-tight",
            Self::H4 => "text-xs font-semibold uppercase tracking-wider",
        }
    }
}

/// How much emphasis a paragraph carries.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextTone {
    /// Body copy.
    #[default]
    Default,
    /// Supporting copy.
    Muted,
    /// The lowest emphasis.
    Subtle,
}

impl TextTone {
    const fn classes(self) -> &'static str {
        match self {
            Self::Default => "text-foreground",
            Self::Muted => "text-muted-foreground",
            Self::Subtle => "text-muted-foreground/70",
        }
    }
}

/// A heading. Use `PageHeader` for page titles with actions; this is for headings inside content.
#[component]
pub fn Heading(
    #[prop(optional)] level: Option<HeadingLevel>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let level = level.unwrap_or_default();
    let classes = format!("text-balance font-semibold {}", level.classes());
    let extra = class.unwrap_or_default();

    match level {
        HeadingLevel::H1 => {
            view! { <h1 class=format!("{classes} {extra}")>{children()}</h1> }.into_any()
        }
        HeadingLevel::H2 => {
            view! { <h2 class=format!("{classes} {extra}")>{children()}</h2> }.into_any()
        }
        HeadingLevel::H3 => {
            view! { <h3 class=format!("{classes} {extra}")>{children()}</h3> }.into_any()
        }
        HeadingLevel::H4 => {
            view! { <h4 class=format!("{classes} {extra}")>{children()}</h4> }.into_any()
        }
    }
}

/// Supporting copy with one of three token-defined tones.
#[component]
pub fn Text(
    #[prop(optional)] tone: Option<TextTone>,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let tone = tone.unwrap_or_default();
    view! {
        <p class=format!(
            "text-sm leading-relaxed {} {}",
            tone.classes(),
            class.unwrap_or_default()
        )>
            {children()}
        </p>
    }
}

/// An identifier, command, or snippet in the mono face.
#[component]
pub fn InlineCode(
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    view! {
        <code class=format!(
            "rounded-sm border border-border/60 bg-muted px-1 py-0.5 font-mono text-[0.8125rem] \
             text-foreground {}",
            class.unwrap_or_default()
        )>
            {children()}
        </code>
    }
}

#[cfg(test)]
mod tests {
    use super::{HeadingLevel, TextTone};

    #[test]
    fn heading_levels_have_distinct_type_classes() {
        let all = [
            HeadingLevel::H1,
            HeadingLevel::H2,
            HeadingLevel::H3,
            HeadingLevel::H4,
        ];
        for (index, level) in all.iter().enumerate() {
            for other in all.iter().skip(index + 1) {
                assert_ne!(level.classes(), other.classes());
            }
        }
    }

    #[test]
    fn tones_resolve_to_semantic_text_colors() {
        assert!(TextTone::Default.classes().contains("text-foreground"));
        assert!(TextTone::Muted.classes().contains("text-muted-foreground"));
        assert_ne!(TextTone::Muted.classes(), TextTone::Subtle.classes());
    }
}

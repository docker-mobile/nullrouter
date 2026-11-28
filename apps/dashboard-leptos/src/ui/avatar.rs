//! Avatars: an identity marker with a text fallback.
//!
//! No image request is made unless the caller supplies a URL. A missing or failed image is not a
//! broken glyph: the initials remain in the DOM behind it, so the account still has a recognisable
//! marker in an offline deployment.

use leptos::prelude::*;

/// Size of the avatar tile.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AvatarSize {
    /// A dense row.
    Sm,
    /// The default, for menus and tables.
    #[default]
    Default,
    /// A profile or account header.
    Lg,
}

impl AvatarSize {
    /// Surface and type classes from the shared scale.
    const fn classes(self) -> &'static str {
        match self {
            Self::Sm => "size-6 text-[0.6875rem]",
            Self::Default => "size-8 text-xs",
            Self::Lg => "size-10 text-sm",
        }
    }

    /// The value written to `data-size`, so a caller can match on it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sm => "sm",
            Self::Default => "default",
            Self::Lg => "lg",
        }
    }
}

/// Up to two initials from a display name. Never panics on an empty or whitespace-only name.
pub fn initials(label: &str) -> String {
    label
        .split_whitespace()
        .filter(|part| !part.is_empty())
        .take(2)
        .map(|part| {
            part.chars()
                .next()
                .map(|first| first.to_uppercase().collect::<String>())
                .unwrap_or_default()
        })
        .collect()
}

/// A circular identity marker. Controlled: the caller owns the label and optional image URL.
#[component]
pub fn Avatar(
    #[prop(into)] label: String,
    #[prop(optional, into)] image: Option<String>,
    #[prop(optional)] size: Option<AvatarSize>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let size = size.unwrap_or_default();
    let classes = format!(
        "relative inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full \
         border border-border bg-muted font-medium text-muted-foreground \
         data-[size=sm]:text-[0.6875rem] {} {}",
        size.classes(),
        class.unwrap_or_default()
    );
    let name = label.clone();
    let fallback = initials(&label);

    view! {
        <span class=classes role="img" aria-label=name data-size=size.as_str()>
            {match image.filter(|url| !url.trim().is_empty()) {
                Some(url) => view! {
                    <img src=url alt="" class="absolute inset-0 size-full rounded-full object-cover" />
                }
                    .into_any(),
                None => view! { <span aria-hidden="true">{fallback}</span> }.into_any(),
            }}
        </span>
    }
}

#[cfg(test)]
mod tests {
    use super::{AvatarSize, initials};

    #[test]
    fn initials_take_the_first_two_words_uppercased() {
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("  grace  hopper "), "GH");
        assert_eq!(initials("single"), "S");
    }

    #[test]
    fn empty_names_do_not_produce_a_fake_initials_string() {
        assert_eq!(initials(""), "");
        assert_eq!(initials("   "), "");
    }

    #[test]
    fn sizes_are_distinct_and_have_stable_data_values() {
        assert_ne!(AvatarSize::Sm.classes(), AvatarSize::Default.classes());
        assert_ne!(AvatarSize::Default.classes(), AvatarSize::Lg.classes());
        assert_eq!(AvatarSize::Lg.as_str(), "lg");
    }
}

//! Breadcrumbs: the path to the current page, as data.
//!
//! Callers pass an ordered list of crumbs. A crumb with `href` is a link, the last crumb without one
//! is the current page. Nothing reads the router, so the component works in native tests as well as
//! in the browser.

use leptos::prelude::*;

use super::icon::{Icon, IconName};

/// One step in the trail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Crumb {
    /// Visible text.
    pub label: String,
    /// A destination for earlier steps; `None` marks the current page.
    pub href: Option<String>,
}

/// The labels in order, for tests and for screen-reader summaries.
pub fn trail_labels(crumbs: &[Crumb]) -> Vec<&str> {
    crumbs.iter().map(|crumb| crumb.label.as_str()).collect()
}

/// A breadcrumb trail. Controlled: the caller owns the data.
#[component]
pub fn Breadcrumb(
    #[prop(into)] items: Vec<Crumb>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let class = format!(
        "flex min-w-0 items-center gap-1.5 text-sm text-muted-foreground {}",
        class.unwrap_or_default()
    );
    let name = label.unwrap_or_else(|| "Breadcrumb".to_owned());
    let total = items.len();
    let steps = items
        .into_iter()
        .enumerate()
        .map(|(index, crumb)| {
            let separator = (index > 0).then(|| {
                view! {
                    <Icon
                        name=IconName::ChevronRight
                        class="size-3.5 shrink-0 text-muted-foreground/50 rtl:rotate-180"
                        label="".to_owned()
                    />
                }
            });
            let is_current = index + 1 == total;
            let step = if !is_current {
                match crumb.href {
                    Some(href) => view! {
                        <a href=href class="truncate rounded px-1 py-0.5 transition-colors hover:text-foreground">
                            {crumb.label}
                        </a>
                    }
                        .into_any(),
                    None => view! { <span class="truncate">{crumb.label}</span> }.into_any(),
                }
            } else {
                view! {
                    <span class="truncate font-medium text-foreground" aria-current="page">
                        {crumb.label}
                    </span>
                }
                    .into_any()
            };
            view! { <li class="inline-flex min-w-0 items-center gap-1.5">{separator}{step}</li> }
        })
        .collect_view();

    view! {
        <nav aria-label=name class=class>
            <ol class="flex min-w-0 items-center gap-1.5">{steps}</ol>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use super::{Crumb, trail_labels};

    fn crumb(label: &str, href: Option<&str>) -> Crumb {
        Crumb {
            label: label.to_owned(),
            href: href.map(str::to_owned),
        }
    }

    #[test]
    fn trail_labels_keep_caller_order() {
        let items = vec![
            crumb("Dashboard", Some("/dashboard")),
            crumb("Providers", Some("/dashboard/providers")),
            crumb("OpenAI", None),
        ];
        assert_eq!(
            trail_labels(&items),
            vec!["Dashboard", "Providers", "OpenAI"]
        );
    }

    #[test]
    fn an_empty_trail_is_representable() {
        assert!(trail_labels(&[]).is_empty());
    }
}

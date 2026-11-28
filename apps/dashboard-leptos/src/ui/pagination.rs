//! Pagination: a controlled page picker built from buttons, not router links.
//!
//! The caller owns the current page and decides what changing it means. Keeping navigation out of
//! this component avoids a hidden dependency on URL shape and makes it usable inside a dialog or a
//! data panel where a full-page navigation would be wrong.

use leptos::prelude::*;

use super::button::button_class;
use super::button::{ButtonSize, ButtonVariant};
use super::icon::{Icon, IconName};

/// One rendered slot: a numbered page or a gap marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageEntry {
    /// A selectable page, 1-based.
    Page(usize),
    /// Elided pages between two visible ones.
    Gap,
}

/// Which page numbers to show. The first, last and the neighbourhood of the current page are always
/// present; gaps stand for the rest. Empty and single-page lists are handled without slicing.
pub fn page_entries(current: usize, total: usize) -> Vec<PageEntry> {
    if total == 0 {
        return Vec::new();
    }
    if total <= 7 {
        return (1..=total).map(PageEntry::Page).collect();
    }

    let mut pages = std::collections::BTreeSet::new();
    pages.insert(1);
    pages.insert(total);
    for offset in -1_isize..=1 {
        let candidate = current as isize + offset;
        if candidate >= 1 && candidate <= total as isize {
            pages.insert(candidate as usize);
        }
    }

    let ordered: Vec<usize> = pages.into_iter().collect();
    let mut entries = Vec::new();
    for (index, page) in ordered.iter().enumerate() {
        if index > 0 {
            let previous = ordered.get(index - 1).copied().unwrap_or(0);
            if *page > previous + 1 {
                entries.push(PageEntry::Gap);
            }
        }
        entries.push(PageEntry::Page(*page));
    }
    entries
}

/// A controlled pager. `page_count` may be zero; the control then renders no numbered entries.
#[component]
pub fn Pagination(
    #[prop(into)] page: Signal<usize>,
    #[prop(into)] page_count: Signal<usize>,
    #[prop(into)] on_change: Callback<usize>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let classes = format!(
        "flex flex-wrap items-center justify-center gap-1 {}",
        class.unwrap_or_default()
    );
    let name = label.unwrap_or_else(|| "Pagination".to_owned());
    let ghost = button_class(ButtonVariant::Ghost, ButtonSize::IconSm);
    let ghost_rows = ghost.clone();

    view! {
        <nav aria-label=name class=classes>
            <button
                type="button"
                class=ghost.clone()
                aria-label="Previous page"
                disabled=move || page.get() <= 1
                on:click=move |_| {
                    let current = page.get_untracked();
                    if current > 1 {
                        on_change.run(current - 1);
                    }
                }
            >
                <Icon name=IconName::ChevronRight class="size-4 rotate-180" />
            </button>
            {move || {
                let total = page_count.get();
                let current = page.get();
                page_entries(current, total)
                    .into_iter()
                    .map(|entry| match entry {
                        PageEntry::Gap => view! {
                            <span class="grid size-8 place-items-center text-xs text-muted-foreground" aria-hidden="true">
                                "…"
                            </span>
                        }
                            .into_any(),
                        PageEntry::Page(number) => {
                            let active = number == current;
                            view! {
                                <button
                                    type="button"
                                    class=format!(
                                        "{ghost_rows} font-mono text-xs tabular-nums {}",
                                        if active { "bg-primary text-primary-foreground hover:bg-primary/90" } else { "text-muted-foreground hover:text-foreground" }
                                    )
                                    aria-label=format!("Page {number}")
                                    aria-current=active.then_some("page")
                                    on:click=move |_| on_change.run(number)
                                >
                                    {number}
                                </button>
                            }
                                .into_any()
                        }
                    })
                    .collect_view()
            }}
            <button
                type="button"
                class=ghost
                aria-label="Next page"
                disabled=move || page.get() >= page_count.get()
                on:click=move |_| {
                    let current = page.get_untracked();
                    let total = page_count.get_untracked();
                    if current < total {
                        on_change.run(current + 1);
                    }
                }
            >
                <Icon name=IconName::ChevronRight class="size-4" />
            </button>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use super::{PageEntry, page_entries};

    #[test]
    fn short_lists_show_every_page() {
        assert_eq!(
            page_entries(1, 3),
            vec![PageEntry::Page(1), PageEntry::Page(2), PageEntry::Page(3)]
        );
    }

    #[test]
    fn long_lists_keep_the_edges_and_insert_gaps() {
        let entries = page_entries(10, 20);
        assert_eq!(entries.first(), Some(&PageEntry::Page(1)));
        assert_eq!(entries.last(), Some(&PageEntry::Page(20)));
        assert!(entries.contains(&PageEntry::Page(9)));
        assert!(entries.contains(&PageEntry::Page(11)));
        assert!(entries.contains(&PageEntry::Gap));
    }

    #[test]
    fn empty_and_single_page_lists_do_not_slice() {
        assert!(page_entries(0, 0).is_empty());
        assert_eq!(page_entries(1, 1), vec![PageEntry::Page(1)]);
    }
}

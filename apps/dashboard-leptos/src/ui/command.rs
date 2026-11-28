//! Command palette: a keyboard-first list of real destinations.
//!
//! Everything is controlled. The caller owns the open flag, the query, the selected row, the item
//! list and what happens when one is run; this component only renders them and forwards keyboard
//! intent. The native `<dialog>` supplies the top layer, focus containment and Escape, so there is
//! no overlay stack to manage and no JavaScript injected into the page.

use leptos::prelude::*;

use super::icon::{Icon, IconName};
use super::input::control_class;

/// One command. `href` is a destination the caller already knows exists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandItem {
    /// Stable id.
    pub id: String,
    /// The text shown in the list.
    pub label: String,
    /// Optional second line.
    pub description: Option<String>,
    /// Leading glyph, if any.
    pub icon: Option<IconName>,
    /// Where running it goes.
    pub href: String,
    /// Heading this item sits under.
    pub group: String,
    /// Extra search words, e.g. a translated alias.
    pub keywords: Vec<String>,
}

/// Filter on label, description and keywords. Case-insensitive; an empty query keeps everything.
pub fn filter_commands(items: &[CommandItem], query: &str) -> Vec<CommandItem> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|item| {
            item.label.to_lowercase().contains(&needle)
                || item
                    .description
                    .as_deref()
                    .is_some_and(|text| text.to_lowercase().contains(&needle))
                || item
                    .keywords
                    .iter()
                    .any(|word| word.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect()
}

/// Keep filtered items in their caller-supplied order and group consecutive equals.
pub fn group_commands(items: &[CommandItem]) -> Vec<(String, Vec<CommandItem>)> {
    let mut groups: Vec<(String, Vec<CommandItem>)> = Vec::new();
    for item in items {
        let same_group = groups.last().is_some_and(|(name, _)| name == &item.group);
        if same_group {
            if let Some((_, entries)) = groups.last_mut() {
                entries.push(item.clone());
            }
        } else {
            groups.push((item.group.clone(), vec![item.clone()]));
        }
    }
    groups
}

/// Move a selection by one row, wrapping at both ends. An empty list selects nothing.
pub fn move_selection(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let width = len as isize;
    let next = (current as isize + delta + width) % width;
    if next < 0 { 0 } else { next as usize }
}

/// The palette itself. Mounted once in the shell.
#[allow(
    clippy::too_many_arguments,
    reason = "the caller owns every piece of state; bundling it into a struct would hide the controlled contract"
)]
#[component]
pub fn CommandPalette(
    /// Whether the palette is open.
    #[prop(into)]
    open: Signal<bool>,
    /// Called when Escape or the backdrop closes the palette.
    #[prop(into)]
    on_open_change: Callback<bool>,
    /// All available commands, in display order.
    #[prop(into)]
    items: Signal<Vec<CommandItem>>,
    /// The current search text.
    #[prop(into)]
    query: Signal<String>,
    /// Called on every keystroke.
    #[prop(into)]
    on_query_change: Callback<String>,
    /// The currently highlighted row.
    #[prop(into)]
    selected: Signal<usize>,
    /// Called when the highlight moves.
    #[prop(into)]
    on_select: Callback<usize>,
    /// Called with the command to run. The caller navigates.
    #[prop(into)]
    on_run: Callback<CommandItem>,
) -> impl IntoView {
    let dialog = NodeRef::<leptos::html::Dialog>::new();
    let input = NodeRef::<leptos::html::Input>::new();

    Effect::new(move |_| {
        let Some(dialog) = dialog.get() else {
            return;
        };
        let should_be_open = open.get();
        if should_be_open && !dialog.open() {
            let _ = dialog.show_modal();
            if let Some(input) = input.get() {
                let _ = input.focus();
            }
        } else if !should_be_open && dialog.open() {
            dialog.close();
        }
    });

    let visible = Memo::new(move |_| filter_commands(&items.get(), &query.get()));
    let groups = Memo::new(move |_| group_commands(&visible.get()));

    let close = move || on_open_change.run(false);
    let run = move |item: CommandItem| {
        on_run.run(item);
        close();
    };

    view! {
        <dialog
            node_ref=dialog
            class="m-auto w-[calc(100vw-2rem)] max-w-xl translate-y-[-1.5rem] rounded-xl border \
                   border-border bg-popover p-0 text-popover-foreground shadow-popover \
                   backdrop:bg-black/50 backdrop:backdrop-blur-[2px] \
                   open:animate-in open:fade-in open:zoom-in-95 open:duration-[120ms]"
            aria-label="Command palette"
            on:close=move |_| close()
            on:click=move |event| {
                if event.target() == event.current_target() {
                    close();
                }
            }
        >
            <div class="flex max-h-[70dvh] flex-col">
                <div class="flex items-center gap-2 border-b border-border px-3">
                    <Icon name=IconName::Search class="size-4 shrink-0 text-muted-foreground" />
                    <input
                        node_ref=input
                        type="search"
                        class=format!("{} h-11 border-0 bg-transparent px-0 shadow-none", control_class())
                        placeholder="Search pages and actions…"
                        aria-label="Search pages and actions"
                        aria-controls="nr-command-results"
                        role="combobox"
                        aria-expanded="true"
                        autocomplete="off"
                        prop:value=move || query.get()
                        on:input=move |event| {
                            on_query_change.run(event_target_value(&event));
                            on_select.run(0);
                        }
                        on:keydown=move |event: leptos::ev::KeyboardEvent| {
                            let count = visible.get_untracked().len();
                            match event.key().as_str() {
                                "ArrowDown" => {
                                    event.prevent_default();
                                    on_select.run(move_selection(selected.get_untracked(), 1, count));
                                }
                                "ArrowUp" => {
                                    event.prevent_default();
                                    on_select.run(move_selection(selected.get_untracked(), -1, count));
                                }
                                "Enter" => {
                                    event.prevent_default();
                                    if let Some(item) = visible.get_untracked().get(selected.get_untracked()).cloned() {
                                        run(item);
                                    }
                                }
                                _ => {}
                            }
                        }
                    />
                </div>

                <div id="nr-command-results" class="min-h-0 flex-1 overflow-y-auto p-2" role="listbox" aria-label="Results">
                    {move || {
                        let entries = groups.get();
                        if entries.is_empty() {
                            return view! {
                                <p class="px-2 py-8 text-center text-sm text-muted-foreground">
                                    "No matching pages."
                                </p>
                            }
                                .into_any();
                        }
                        let mut index = 0usize;
                        let body = entries
                            .into_iter()
                            .map(|(heading, items)| {
                                let rows = items
                                    .into_iter()
                                    .map(|item| {
                                        let row_index = index;
                                        index += 1;
                                        let active = row_index == selected.get();
                                        let icon = item.icon.unwrap_or(IconName::Search);
                                        let label = item.label.clone();
                                        let description = item.description.clone();
                                        view! {
                                            <button
                                                type="button"
                                                role="option"
                                                aria-selected=active.to_string()
                                                class="flex w-full items-center gap-2.5 rounded-md px-2.5 \
                                                       py-2 text-start outline-none transition-colors \
                                                       hover:bg-accent focus-visible:bg-accent \
                                                       focus-visible:ring-[3px] focus-visible:ring-ring/50"
                                                class=("bg-accent", active)
                                                on:click=move |_| run(item.clone())
                                                on:mouseenter=move |_| on_select.run(row_index)
                                            >
                                                <Icon name=icon class="size-4 shrink-0 text-muted-foreground" />
                                                <span class="min-w-0 flex-1">
                                                    <span class="block truncate text-[0.8125rem] font-medium">{label}</span>
                                                    {description.map(|text| {
                                                        view! { <span class="block truncate text-xs text-muted-foreground">{text}</span> }
                                                    })}
                                                </span>
                                                <Icon name=IconName::ChevronRight class="size-3.5 shrink-0 text-muted-foreground/60" />
                                            </button>
                                        }
                                    })
                                    .collect_view();
                                view! {
                                    <div class="mb-1 mt-2 first:mt-0">
                                        <p class="px-2.5 pb-1 text-[0.6875rem] font-medium uppercase tracking-wider text-muted-foreground">
                                            {heading}
                                        </p>
                                        {rows}
                                    </div>
                                }
                            })
                            .collect_view();
                        view! { <div>{body}</div> }.into_any()
                    }}
                </div>

                <div class="flex items-center gap-3 border-t border-border px-3 py-2 text-[0.6875rem] text-muted-foreground">
                    <span>"↑↓ to move"</span>
                    <span>"↵ to open"</span>
                    <span>"esc to close"</span>
                </div>
            </div>
        </dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::{CommandItem, filter_commands, group_commands, move_selection};
    use crate::ui::IconName;

    fn item(id: &str, label: &str, group: &str) -> CommandItem {
        CommandItem {
            id: id.to_owned(),
            label: label.to_owned(),
            description: None,
            icon: Some(IconName::Route),
            href: format!("/dashboard/{id}"),
            group: group.to_owned(),
            keywords: vec![id.to_owned()],
        }
    }

    #[test]
    fn an_empty_query_keeps_order() {
        let items = vec![item("a", "Alpha", "One"), item("b", "Beta", "Two")];
        let found = filter_commands(&items, "  ");
        assert_eq!(found, items);
    }

    #[test]
    fn queries_match_labels_and_keywords_without_case() {
        let items = vec![
            item("models", "Model catalog", "Routing"),
            item("keys", "API keys", "Access"),
        ];
        assert_eq!(filter_commands(&items, "MODEL").len(), 1);
        assert_eq!(filter_commands(&items, "keys").len(), 1);
        assert!(filter_commands(&items, "nothing").is_empty());
    }

    #[test]
    fn grouping_preserves_caller_order() {
        let items = vec![
            item("a", "Alpha", "One"),
            item("b", "Beta", "One"),
            item("c", "Gamma", "Two"),
        ];
        let groups = group_commands(&items);
        assert_eq!(groups.len(), 2);
        assert_eq!(
            groups
                .first()
                .map(|(name, rows)| (name.as_str(), rows.len())),
            Some(("One", 2))
        );
        assert_eq!(
            groups
                .get(1)
                .map(|(name, rows)| (name.as_str(), rows.len())),
            Some(("Two", 1))
        );
    }

    #[test]
    fn selection_wraps_and_handles_an_empty_list() {
        assert_eq!(move_selection(0, 1, 3), 1);
        assert_eq!(move_selection(2, 1, 3), 0);
        assert_eq!(move_selection(0, -1, 3), 2);
        assert_eq!(move_selection(4, 1, 0), 0);
    }
}

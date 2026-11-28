//! Sheet: an edge-anchored panel for narrow viewports and secondary workflows.
//!
//! Like the dialog, this uses the platform `<dialog>` for focus containment, Escape and the top
//! layer; unlike an alert dialog it closes on a backdrop click. `Start`/`End` are logical edges and
//! swap their entrance direction under `dir="rtl"`.

use leptos::prelude::*;

use super::icon::{Icon, IconName};

/// Which edge the panel enters from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SheetSide {
    /// Reading-start edge (left in LTR, right in RTL).
    #[default]
    Start,
    /// Reading-end edge.
    End,
    /// Top edge.
    Top,
    /// Bottom edge.
    Bottom,
}

/// Placement classes and the CSS entrance class for one side.
pub fn sheet_position(side: SheetSide) -> (&'static str, &'static str) {
    match side {
        SheetSide::Start => (
            "inset-y-0 start-0 h-dvh w-[min(24rem,100vw)]",
            "nr-sheet-start",
        ),
        SheetSide::End => ("inset-y-0 end-0 h-dvh w-[min(24rem,100vw)]", "nr-sheet-end"),
        SheetSide::Top => ("inset-x-0 top-0 max-h-[70dvh] w-full", "nr-sheet-top"),
        SheetSide::Bottom => ("inset-x-0 bottom-0 max-h-[70dvh] w-full", "nr-sheet-bottom"),
    }
}

/// A controlled edge panel.
#[component]
pub fn Sheet(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_open_change: Callback<bool>,
    #[prop(optional)] side: Option<SheetSide>,
    #[prop(into)] title: String,
    #[prop(optional, into)] class: Option<String>,
    children: Children,
) -> impl IntoView {
    let element = NodeRef::<leptos::html::Dialog>::new();
    let side = side.unwrap_or_default();
    let (placement, entrance) = sheet_position(side);
    let name = title.clone();
    let classes = format!(
        "m-0 flex flex-col overflow-hidden border-border bg-card text-card-foreground \
         shadow-popover backdrop:bg-black/50 backdrop:backdrop-blur-[2px] \
         {placement} {entrance} {}",
        class.unwrap_or_default()
    );
    let close = move || on_open_change.run(false);

    Effect::new(move |_| {
        let Some(dialog) = element.get() else {
            return;
        };
        if open.get() && !dialog.open() {
            let _ = dialog.show_modal();
        } else if !open.get() && dialog.open() {
            dialog.close();
        }
    });

    view! {
        <dialog
            node_ref=element
            class=classes
            aria-label=name
            on:close=move |_| close()
            on:click=move |event| {
                if event.target() == event.current_target() {
                    close();
                }
            }
        >
            <div class="flex items-center justify-between gap-2 border-b border-border px-4 py-3">
                <h2 class="nr-display min-w-0 truncate text-base font-semibold tracking-tight">
                    {title}
                </h2>
                <button
                    type="button"
                    class="grid size-8 shrink-0 place-items-center rounded-md text-muted-foreground \
                           outline-none transition-colors hover:bg-accent hover:text-accent-foreground \
                           focus-visible:ring-[3px] focus-visible:ring-ring/50"
                    aria-label="Close panel"
                    on:click=move |_| close()
                >
                    <Icon name=IconName::X class="size-4" />
                </button>
            </div>
            <div class="min-h-0 flex-1 overflow-y-auto p-4">{children()}</div>
        </dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::{SheetSide, sheet_position};

    #[test]
    fn each_side_has_a_unique_placement_and_entrance() {
        let all = [
            SheetSide::Start,
            SheetSide::End,
            SheetSide::Top,
            SheetSide::Bottom,
        ];
        let mut seen = Vec::new();
        for side in all {
            let position = sheet_position(side);
            assert!(!seen.contains(&position));
            seen.push(position);
        }
    }

    #[test]
    fn logical_edges_use_logical_placement_classes() {
        assert!(sheet_position(SheetSide::Start).0.contains("start-0"));
        assert!(sheet_position(SheetSide::End).0.contains("end-0"));
    }
}

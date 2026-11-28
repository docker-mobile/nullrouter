//! Alert dialog: a confirmation that refuses to be dismissed by a stray backdrop click.
//!
//! It is built on the platform `<dialog>`, which supplies the top layer, focus containment and
//! Escape. The open flag is controlled; the only way out is Cancel, Confirm, or Escape, and all three
//! report the next state through `on_open_change`. Unlike a regular dialog, clicking the backdrop
//! does not confirm an action the reader did not intend.

use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;

use super::button::{Button, ButtonSize, ButtonVariant};
use super::icon::{Icon, IconName};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// The emphasis for a confirmation. Destructive actions carry the destructive token and glyph.
pub fn alert_tone(destructive: bool) -> (ButtonVariant, IconName) {
    if destructive {
        (ButtonVariant::Destructive, IconName::Alert)
    } else {
        (ButtonVariant::Default, IconName::Info)
    }
}

/// A controlled confirmation dialog.
#[allow(
    clippy::too_many_arguments,
    reason = "every prop is a caller-owned value or callback; a struct would obscure the controlled contract"
)]
#[component]
pub fn AlertDialog(
    #[prop(into)] open: Signal<bool>,
    #[prop(into)] on_open_change: Callback<bool>,
    #[prop(into)] title: String,
    #[prop(optional, into)] description: Option<String>,
    #[prop(into)] confirm_label: String,
    #[prop(into)] cancel_label: String,
    #[prop(into)] on_confirm: Callback<()>,
    #[prop(optional)] destructive: Option<bool>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let element = NodeRef::<leptos::html::Dialog>::new();
    let ids = next_id();
    let title_id = format!("nr-alert-title-{ids}");
    let description_id = format!("nr-alert-description-{ids}");
    let destructive = destructive.unwrap_or(false);
    let has_description = description.is_some();
    let labelled_by = title_id.clone();
    let described_by = has_description.then(|| description_id.clone());
    let (variant, icon) = alert_tone(destructive);
    let classes = format!(
        "m-auto w-[calc(100vw-2rem)] max-w-md rounded-xl border border-border bg-card p-0 \
         text-card-foreground shadow-popover backdrop:bg-black/50 \
         backdrop:backdrop-blur-[2px] open:animate-in open:fade-in open:zoom-in-95 \
         open:duration-[120ms] {}",
        class.unwrap_or_default()
    );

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
            aria-labelledby=labelled_by
            aria-describedby=described_by
            on:close=move |_| on_open_change.run(false)
        >
            <div class="space-y-4 p-5">
                <div class="flex items-start gap-3">
                    <span
                        class=format!(
                            "grid size-8 shrink-0 place-items-center rounded-full border {}",
                            if destructive {
                                "border-destructive/35 bg-destructive/10 text-destructive"
                            } else {
                                "border-info/35 bg-info/10 text-info"
                            }
                        )
                        aria-hidden="true"
                    >
                        <Icon name=icon class="size-4" />
                    </span>
                    <div class="min-w-0 flex-1 space-y-1.5">
                        <h2 id=title_id class="nr-display text-base font-semibold tracking-tight">
                            {title}
                        </h2>
                        {description.map(|text| {
                            view! { <p id=description_id class="text-sm leading-relaxed text-muted-foreground">{text}</p> }
                        })}
                    </div>
                </div>
                <div class="flex flex-wrap justify-end gap-2">
                    <Button
                        label=cancel_label
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        on_click=Callback::new(move |()| on_open_change.run(false))
                    />
                    <Button
                        label=confirm_label
                        variant=variant
                        size=ButtonSize::Sm
                        on_click=Callback::new(move |()| {
                            on_confirm.run(());
                            on_open_change.run(false);
                        })
                    />
                </div>
            </div>
        </dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::{IconName, alert_tone};
    use crate::ui::ButtonVariant;

    #[test]
    fn destructive_confirmations_change_both_the_button_and_the_glyph() {
        assert_eq!(
            alert_tone(true),
            (ButtonVariant::Destructive, IconName::Alert)
        );
        assert_eq!(alert_tone(false), (ButtonVariant::Default, IconName::Info));
    }
}

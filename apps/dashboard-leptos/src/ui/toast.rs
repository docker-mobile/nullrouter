//! Toasts: short confirmations for writes that happen away from the panel that triggered them.
//!
//! The store is one `RwSignal` in context, and a single process-wide handle for callers that are
//! not components (the write helpers in `crate::api`). A toast itself is a plain value: it takes no
//! state prop and owns none, so the host is the only place that can add or remove one.
//!
//! Dismissal needs no JavaScript timer. The progress bar is a CSS animation and ending it is the
//! dismiss event; under `prefers-reduced-motion` that animation is disabled, so the toast stays
//! until the reader closes it instead of vanishing before it can be read.

use std::sync::OnceLock;

use leptos::prelude::*;

use super::icon::{Icon, IconName};

/// What kind of news a toast carries. Drives both the glyph and the ARIA live region.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ToastTone {
    /// Neutral information.
    #[default]
    Info,
    /// A write completed.
    Success,
    /// Something worked but with a caveat.
    Warning,
    /// A write was refused or failed.
    Error,
}

impl ToastTone {
    /// The leading glyph. The word next to it carries the meaning, so the icon is decorative.
    const fn icon(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Success => IconName::Check,
            Self::Warning => IconName::Alert,
            Self::Error => IconName::Alert,
        }
    }

    /// Surface classes from the shared token set.
    const fn classes(self) -> &'static str {
        match self {
            Self::Info => "border-info/35 bg-info/[0.07] text-info-emphasis",
            Self::Success => "border-success/35 bg-success/[0.07] text-success-emphasis",
            Self::Warning => "border-warning/40 bg-warning/[0.08] text-warning-emphasis",
            Self::Error => "border-destructive/40 bg-destructive/[0.07] text-destructive-emphasis",
        }
    }

    /// Errors and warnings interrupt; the other two wait for a pause.
    const fn is_assertive(self) -> bool {
        matches!(self, Self::Warning | Self::Error)
    }
}

/// One toast. Fully described by its caller; the host never invents a message.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Toast {
    /// Stable key for keyed rendering and dismissal.
    pub id: u64,
    /// How the message should be announced and coloured.
    pub tone: ToastTone,
    /// The one sentence the reader needs.
    pub message: String,
    /// Optional second sentence with detail.
    pub detail: Option<String>,
}

/// Queue plus a monotonic id counter, in one signal so the two can never drift apart.
#[derive(Clone, Debug, Default)]
struct Queue {
    next: u64,
    items: Vec<Toast>,
}

/// At most three toasts. A fourth pushes the oldest out rather than covering the page.
const MAX_TOASTS: usize = 3;

/// A handle on the queue. Copies share the same signal.
#[derive(Clone, Copy, Debug)]
pub struct Toasts {
    queue: RwSignal<Queue>,
}

impl Toasts {
    /// Add a toast.
    pub fn push(self, tone: ToastTone, message: impl Into<String>, detail: Option<String>) {
        self.queue.update(|queue| {
            queue.next = queue.next.wrapping_add(1);
            queue.items.push(Toast {
                id: queue.next,
                tone,
                message: message.into(),
                detail,
            });
            if queue.items.len() > MAX_TOASTS {
                queue.items.drain(..queue.items.len() - MAX_TOASTS);
            }
        });
    }

    /// A completed write.
    pub fn success(self, message: impl Into<String>) {
        self.push(ToastTone::Success, message, None);
    }

    /// A refused or failed write.
    pub fn error(self, message: impl Into<String>) {
        self.push(ToastTone::Error, message, None);
    }

    /// Remove one toast by id.
    pub fn dismiss(self, id: u64) {
        self.queue
            .update(|queue| queue.items.retain(|toast| toast.id != id));
    }

    /// Remove every toast, for example after signing out.
    pub fn clear(self) {
        self.queue.update(|queue| queue.items.clear());
    }
}

// A process-wide handle for callers that are not components. `crate::api::submit` and
// `submit_reporting` are free functions called from event handlers, where reading context is not
// reliable; the provider publishes the same handle here for them.
static GLOBAL: OnceLock<Toasts> = OnceLock::new();

/// Install the queue in context and publish its handle for non-component callers.
pub fn provide_toasts() -> Toasts {
    let toasts = Toasts {
        queue: RwSignal::new(Queue::default()),
    };
    let _ = GLOBAL.set(toasts);
    provide_context(toasts);
    toasts
}

/// The queue from context, falling back to the published handle.
pub fn use_toasts() -> Toasts {
    use_context::<Toasts>().unwrap_or_else(|| {
        GLOBAL.get().copied().unwrap_or(Toasts {
            queue: RwSignal::new(Queue::default()),
        })
    })
}

/// The published handle, for the write helpers in `crate::api`.
pub fn global_toasts() -> Option<Toasts> {
    GLOBAL.get().copied()
}

/// The host: one fixed region that renders the queue.
#[component]
pub fn ToastHost() -> impl IntoView {
    let toasts = use_toasts();

    view! {
        <div
            class="pointer-events-none fixed bottom-4 end-4 z-50 flex w-[min(22rem,calc(100vw-2rem))] flex-col gap-2"
            role="region"
            aria-label="Notifications"
        >
            <For
                each=move || toasts.queue.get().items
                key=|toast| toast.id
                children=move |toast| {
                    view! {
                        <ToastView toast=toast on_dismiss=Callback::new(move |id| toasts.dismiss(id)) />
                    }
                }
            />
        </div>
    }
}

/// One toast. Controlled: its caller owns the message, and the host owns its lifetime.
#[component]
fn ToastView(toast: Toast, on_dismiss: Callback<u64>) -> impl IntoView {
    let tone = toast.tone;
    let id = toast.id;
    let message = toast.message.clone();
    let detail = toast.detail.clone();
    let classes = format!(
        "nr-toast-in pointer-events-auto relative flex gap-2.5 overflow-hidden rounded-lg border \
         px-3 py-2.5 pe-8 shadow-popover {}",
        tone.classes()
    );
    let role = if tone.is_assertive() {
        "alert"
    } else {
        "status"
    };

    view! {
        <div class=classes role=role>
            <Icon name=tone.icon() class="mt-px size-4 shrink-0" />
            <div class="min-w-0 flex-1 space-y-0.5">
                <p class="text-[0.8125rem] font-medium leading-snug">{message}</p>
                {detail.map(|text| {
                    view! { <p class="break-words text-xs leading-snug opacity-80">{text}</p> }
                })}
            </div>
            <button
                type="button"
                class="absolute end-1.5 top-1.5 grid size-6 place-items-center rounded-md \
                       text-muted-foreground outline-none transition-colors hover:bg-foreground/10 \
                       hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50"
                aria-label="Dismiss notification"
                on:click=move |_| on_dismiss.run(id)
            >
                <Icon name=IconName::X class="size-3.5" />
            </button>
            <div
                class="nr-toast-progress absolute bottom-0 start-0 h-0.5 w-full bg-current opacity-25"
                aria-hidden="true"
                on:animationend=move |_| on_dismiss.run(id)
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_TOASTS, ToastTone, Toasts};
    use leptos::prelude::*;

    #[test]
    fn pushed_toasts_get_monotonic_ids() {
        let toasts = Toasts {
            queue: RwSignal::new(super::Queue::default()),
        };
        toasts.success("one");
        toasts.error("two");
        let items = toasts.queue.get().items;
        assert_eq!(items.len(), 2);
        assert_eq!(items.first().map(|toast| toast.id), Some(1));
        assert_eq!(items.get(1).map(|toast| toast.id), Some(2));
        assert_eq!(
            items.first().map(|toast| toast.tone),
            Some(ToastTone::Success)
        );
        assert_eq!(items.get(1).map(|toast| toast.tone), Some(ToastTone::Error));
        assert_eq!(
            items.get(1).map(|toast| toast.message.as_str()),
            Some("two")
        );
    }

    #[test]
    fn the_queue_keeps_only_the_newest_toasts() {
        let toasts = Toasts {
            queue: RwSignal::new(super::Queue::default()),
        };
        for index in 0..(MAX_TOASTS + 2) {
            toasts.success(format!("toast {index}"));
        }
        let items = toasts.queue.get().items;
        assert_eq!(items.len(), MAX_TOASTS);
        assert_eq!(
            items.first().map(|toast| toast.message.as_str()),
            Some("toast 2")
        );
        assert_eq!(
            items.last().map(|toast| toast.message.as_str()),
            Some("toast 4")
        );
    }

    #[test]
    fn dismiss_targets_one_toast_and_clear_removes_all() {
        let toasts = Toasts {
            queue: RwSignal::new(super::Queue::default()),
        };
        toasts.success("keep");
        toasts.success("drop");
        let dropped = toasts.queue.get().items.last().map_or(0, |toast| toast.id);
        toasts.dismiss(dropped);
        let items = toasts.queue.get().items;
        assert_eq!(items.len(), 1);
        assert_eq!(
            items.first().map(|toast| toast.message.as_str()),
            Some("keep")
        );
        toasts.clear();
        assert!(toasts.queue.get().items.is_empty());
    }

    #[test]
    fn failures_are_assertive_and_confirmations_are_not() {
        assert!(ToastTone::Error.is_assertive());
        assert!(ToastTone::Warning.is_assertive());
        assert!(!ToastTone::Success.is_assertive());
        assert!(!ToastTone::Info.is_assertive());
    }
}

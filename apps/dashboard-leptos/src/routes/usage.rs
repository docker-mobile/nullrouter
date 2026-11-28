//! Request and token totals, plus a live telemetry stream.
//!
//! # Why the two sources stay visibly separate
//!
//! `/api/usage/stats` is what the state service recorded; the `usage` stream is what is happening now.
//! Merging them into one set of numbers would make a stalled stream look like a quiet router, which
//! is the opposite of what someone watching this panel needs to know. The live card says when it is live
//! and the recorded card says what window it covers, so a zero in one and a large number in the other is
//! legible as two different facts rather than a contradiction.
//!
//! The period selector maps to the windows the API already accepts; the bars are drawn from the
//! aggregate the API returned. There is no estimated or illustrative series on this page.

use leptos::prelude::*;

use crate::t;

use crate::api::sse::{self, Connection};
use crate::api::{Hydrate, load};
use crate::routes::types::{UsageLive, UsageStats};
use crate::ui::{
    BarChart, ButtonSize, ButtonVariant, Card, CardContent, CardDescription, CardHeader, CardTitle,
    ChartDatum, ConnectionDot, PageBody, PageHeader, Panel, Select, Table, TableCell, TableEmpty,
    TableFrame, TableHead, TableHeaderCell, TableRow, button_class,
};

/// The windows accepted by `/api/usage/stats`. The labels are interface text, not data.
const PERIODS: [(&str, &str); 6] = [
    ("today", "Today"),
    ("24h", "24 hours"),
    ("7d", "7 days"),
    ("30d", "30 days"),
    ("60d", "60 days"),
    ("all", "All time"),
];

/// Translate a visible label back to its API value. Unknown labels keep the default window.
pub fn period_for_label(label: &str) -> &'static str {
    PERIODS
        .iter()
        .find(|(_, text)| *text == label)
        .map_or("7d", |(value, _)| *value)
}

/// Whether a period is one the API accepts.
pub fn is_supported_period(value: &str) -> bool {
    matches!(value, "today" | "24h" | "7d" | "30d" | "60d" | "all")
}

#[component]
pub fn Usage() -> impl IntoView {
    let (connection, set_connection) = signal(Connection::default());
    let (period, set_period) = signal("7d".to_owned());
    let options = Signal::derive(|| {
        PERIODS
            .iter()
            .map(|(value, label)| ((*value).to_owned(), (*label).to_owned()))
            .collect::<Vec<_>>()
    });

    let heading = t!("nav.usage");
    let blurb = t!("usage.description");
    let period_label = "Period";
    let live_label = Signal::derive(move || connection.get().label().to_owned());
    let live = Signal::derive(move || connection.get().is_live());

    view! {
        <PageHeader title=heading description=blurb>
            <ConnectionDot live=live label=live_label />
        </PageHeader>

        <PageBody>
            <div class="flex items-center gap-2">
                <span class="text-xs font-medium text-muted-foreground">{period_label}</span>
                <Select
                    value=Signal::derive(move || period.get())
                    options=options
                    on_change=Callback::new(move |value: String| {
                        // `Select` reports the option's value, already one of the API windows.
                        if is_supported_period(&value) {
                            set_period.set(value);
                        }
                    })
                    aria_label="Usage period"
                    class="w-36"
                />
            </div>

            <div class="grid gap-4 lg:grid-cols-2">
                <LivePanel set_connection=set_connection />
                <RecordedPanel period=Signal::derive(move || period.get()) />
            </div>

            <RequestDetails />
        </PageBody>
    }
}

/// Telemetry from the events service, replaced on every frame.
#[component]
fn LivePanel(set_connection: WriteSignal<Connection>) -> impl IntoView {
    let (live, set_live) = signal(UsageLive::default());

    let stream = StoredValue::new_local(None::<sse::Stream>);
    Effect::new(move |_| {
        stream.set_value(sse::subscribe_named(
            "/api/usage/stream",
            "usage",
            set_connection,
            move |frame: UsageLive| set_live.set(frame),
        ));
    });

    let title = t!("usage.live");
    let blurb = t!("usage.live_hint");

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>{title}</CardTitle>
                    <CardDescription>{blurb}</CardDescription>
                </div>
            </CardHeader>
            <CardContent>
                {move || {
                    let frame = live.get();
                    view! {
                        <div class="grid grid-cols-2 gap-3">
                            <Metric
                                label=t!("usage.active")
                                value=frame.active_requests.to_string()
                                accent=true
                            />
                            <Metric
                                label=t!("usage.today_requests")
                                value=frame.requests_today.to_string()
                            />
                            <Metric
                                label=t!("usage.today_tokens")
                                value=frame.tokens_today.to_string()
                            />
                            <Metric
                                label=t!("usage.cost")
                                value=cost_or_unknown(frame.estimated_cost)
                            />
                        </div>
                    }
                }}
            </CardContent>
        </Card>
    }
}

/// Totals the state service recorded over the selected window.
#[component]
fn RecordedPanel(period: Signal<String>) -> impl IntoView {
    let (stats, set_stats) = signal(Hydrate::<UsageStats>::Loading);
    let reload = move || {
        let selected = period.get_untracked();
        set_stats.set(Hydrate::Loading);
        load(format!("/api/usage/stats?period={selected}"), set_stats);
    };
    Effect::new(move |_| {
        let _ = period.get();
        reload();
    });

    let title = t!("usage.window");
    let blurb = t!("usage.window_hint");

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>{title}</CardTitle>
                    <CardDescription>{blurb}</CardDescription>
                </div>
            </CardHeader>
            <CardContent>
                <Panel
                    state=stats
                    on_retry=Callback::new(move |()| reload())
                    children=move |data: UsageStats| {
                        view! { <RecordedBody data=data /> }
                    }
                />
            </CardContent>
        </Card>
    }
}

#[component]
fn RecordedBody(data: UsageStats) -> impl IntoView {
    let requests = data.total_requests;
    let prompt = data.total_prompt_tokens;
    let completion = data.total_completion_tokens;
    let cached = data.total_cached_tokens;
    let bars = Signal::derive(move || {
        vec![
            ChartDatum {
                label: t!("usage.requests"),
                value: requests.to_string(),
                amount: requests,
            },
            ChartDatum {
                label: t!("usage.prompt"),
                value: prompt.to_string(),
                amount: prompt,
            },
            ChartDatum {
                label: t!("usage.completion"),
                value: completion.to_string(),
                amount: completion,
            },
            ChartDatum {
                label: t!("usage.cached"),
                value: cached.to_string(),
                amount: cached,
            },
        ]
    });

    view! {
        <div class="space-y-4">
            <div class="grid grid-cols-2 gap-3">
                <Metric label=t!("usage.requests") value=data.total_requests.to_string() />
                <Metric label=t!("usage.prompt") value=data.total_prompt_tokens.to_string() />
                <Metric label=t!("usage.completion") value=data.total_completion_tokens.to_string() />
                <Metric label=t!("usage.cached") value=data.total_cached_tokens.to_string() />
            </div>
            <BarChart
                title=t!("usage.window")
                description=t!("usage.window_hint")
                data=bars
            />
        </div>
    }
}

/// One figure in a card.
///
/// `accent` marks the number the card exists to show. Everything else is the same weight, because a grid
/// where every cell is emphasised is a grid where nothing is.
#[component]
fn Metric(
    label: String,
    value: String,
    #[prop(optional, into)] accent: Option<bool>,
) -> impl IntoView {
    let value_class = if accent.unwrap_or(false) {
        "mt-1 font-display text-2xl font-semibold tracking-tight tabular-nums text-foreground nr-value-flash"
    } else {
        "mt-1 font-mono text-lg font-medium tracking-tight tabular-nums text-foreground"
    };

    view! {
        <div class="rounded-lg border border-border/70 bg-muted/25 px-3 py-2.5">
            <p class="truncate text-xs text-muted-foreground">{label}</p>
            <p class=value_class>{value}</p>
        </div>
    }
}

/// A small, real request table from the endpoint the API already serves.
#[component]
fn RequestDetails() -> impl IntoView {
    let (details, set_details) = signal(Hydrate::<serde_json::Value>::Loading);
    let reload = move || {
        set_details.set(Hydrate::Loading);
        load("/api/usage/request-details?page=1&pageSize=5", set_details);
    };
    reload();

    let title = "Recent requests";

    view! {
        <Card>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                <a
                    href="/dashboard/usage/request-details"
                    class=button_class(ButtonVariant::Outline, ButtonSize::Sm)
                >
                    "View all"
                </a>
            </CardHeader>
            <CardContent>
                <Panel
                    state=details
                    on_retry=Callback::new(move |()| reload())
                    children=move |payload: serde_json::Value| {
                        view! { <RequestTable payload=payload /> }
                    }
                />
            </CardContent>
        </Card>
    }
}

/// Render only fields the server actually returned. Redacted payloads are not displayed.
#[component]
fn RequestTable(payload: serde_json::Value) -> impl IntoView {
    let rows = payload
        .get("details")
        .and_then(serde_json::Value::as_array)
        .map(|entries| entries.iter().take(5).cloned().collect::<Vec<_>>())
        .unwrap_or_default();

    if rows.is_empty() {
        return view! {
            <TableEmpty message="No requests recorded yet." columns=5 />
        }
        .into_any();
    }

    view! {
        <TableFrame>
            <Table>
                <TableHead>
                    <tr>
                        <TableHeaderCell>"Provider"</TableHeaderCell>
                        <TableHeaderCell>"Model"</TableHeaderCell>
                        <TableHeaderCell>"Status"</TableHeaderCell>
                        <TableHeaderCell>"Tokens"</TableHeaderCell>
                        <TableHeaderCell>"Latency"</TableHeaderCell>
                    </tr>
                </TableHead>
                <tbody>
                    {rows
                        .into_iter()
                        .map(|row| {
                            let provider = json_field(&row, "provider");
                            let model = json_field(&row, "model");
                            let status = json_field(&row, "statusCode");
                            let tokens = row
                                .get("tokens")
                                .and_then(|tokens| tokens.get("total_tokens"))
                                .and_then(serde_json::Value::as_u64)
                                .map_or_else(|| "—".to_owned(), |value| value.to_string());
                            let latency = row
                                .get("latency")
                                .and_then(|value| value.get("total"))
                                .and_then(serde_json::Value::as_u64)
                                .map_or_else(|| "—".to_owned(), |value| format!("{value} ms"));
                            view! {
                                <TableRow>
                                    <TableCell>{provider}</TableCell>
                                    <TableCell>{model}</TableCell>
                                    <TableCell>{status}</TableCell>
                                    <TableCell>{tokens}</TableCell>
                                    <TableCell>{latency}</TableCell>
                                </TableRow>
                            }
                        })
                        .collect_view()}
                </tbody>
            </Table>
        </TableFrame>
    }
    .into_any()
}

/// A JSON scalar as display text. Absent values never render as an invented zero.
fn json_field(value: &serde_json::Value, key: &str) -> String {
    match value.get(key) {
        Some(serde_json::Value::String(text)) if !text.trim().is_empty() => text.clone(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        _ => "—".to_owned(),
    }
}

/// An absent cost reads as unknown rather than as zero, which would be a claim.
fn cost_or_unknown(cost: String) -> String {
    if cost.trim().is_empty() {
        "—".to_owned()
    } else {
        cost
    }
}

#[cfg(test)]
mod tests {
    use super::{cost_or_unknown, is_supported_period, json_field, period_for_label};

    #[test]
    fn a_missing_cost_is_unknown_rather_than_free() {
        // Zero would be a claim about the bill; an em dash is a statement about the payload.
        assert_eq!(cost_or_unknown(String::new()), "—");
        assert_eq!(cost_or_unknown("  ".to_owned()), "—");
        assert_eq!(cost_or_unknown("0.00".to_owned()), "0.00");
        assert_eq!(cost_or_unknown("$1.20".to_owned()), "$1.20");
    }

    #[test]
    fn labels_map_only_to_supported_windows() {
        for (value, label) in [
            ("today", "Today"),
            ("24h", "24 hours"),
            ("7d", "7 days"),
            ("30d", "30 days"),
            ("60d", "60 days"),
            ("all", "All time"),
        ] {
            assert_eq!(period_for_label(label), value);
            assert!(is_supported_period(value));
        }
        assert_eq!(period_for_label("unknown"), "7d");
        assert!(!is_supported_period("1y"));
    }

    #[test]
    fn missing_json_fields_are_not_reported_as_zeros() {
        let row = serde_json::json!({ "provider": "openai", "statusCode": 200 });
        assert_eq!(json_field(&row, "provider"), "openai");
        assert_eq!(json_field(&row, "statusCode"), "200");
        assert_eq!(json_field(&row, "model"), "—");
    }
}

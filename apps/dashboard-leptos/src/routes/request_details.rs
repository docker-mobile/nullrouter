//! Request details: the recorded-request table behind the usage page.
//!
//! Every filter and page here maps to a query parameter the existing
//! `/api/usage/request-details` endpoint already accepts. The response is decoded as JSON rather
//! than into an invented typed model: the field the table needs is read explicitly, and a field the
//! server did not send renders as an em dash.

use leptos::prelude::*;
use serde_json::Value;

use crate::api::{Hydrate, load};
use crate::routes::types::encode_query;
use crate::ui::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardContent, CardHeader,
    CardTitle, Input, PageBody, PageHeader, Pagination, Panel, Select, Table, TableCell,
    TableEmpty, TableFrame, TableHead, TableHeaderCell, TableRow,
};

/// Build the query for one page. Empty filters are omitted rather than sent as empty strings.
pub fn details_query(
    page: u64,
    page_size: u64,
    provider: &str,
    model: &str,
    status: &str,
) -> String {
    let mut parts = vec![format!("page={page}"), format!("pageSize={page_size}")];
    for (name, value) in [("provider", provider), ("model", model), ("status", status)] {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            parts.push(format!("{name}={}", encode_query(trimmed)));
        }
    }
    format!("?{}", parts.join("&"))
}

/// A numeric field in a JSON object, or zero when the server omitted it.
pub fn numeric_field(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or_default()
}

/// A text field in a JSON object, or an em dash when the server omitted it.
pub fn text_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => "—".to_owned(),
    }
}

/// The status column's tone follows the HTTP result, not a colour picked by hand.
pub fn status_variant(code: u64) -> BadgeVariant {
    match code {
        200..=299 => BadgeVariant::Success,
        400..=499 => BadgeVariant::Warning,
        500..=599 => BadgeVariant::Destructive,
        _ => BadgeVariant::Secondary,
    }
}

#[component]
pub fn RequestDetailsPage() -> impl IntoView {
    let (provider, set_provider) = signal(String::new());
    let (model, set_model) = signal(String::new());
    let (status, set_status) = signal(String::new());
    let (page, set_page) = signal(1u64);
    let (page_size, set_page_size) = signal(20u64);
    let (details, set_details) = signal(Hydrate::<Value>::Loading);

    let reload = move || {
        let query = details_query(
            page.get_untracked(),
            page_size.get_untracked(),
            &provider.get_untracked(),
            &model.get_untracked(),
            &status.get_untracked(),
        );
        set_details.set(Hydrate::Loading);
        load(format!("/api/usage/request-details{query}"), set_details);
    };

    Effect::new(move |_| {
        let _ = page.get();
        let _ = page_size.get();
        reload();
    });

    let apply = move || {
        set_page.set(1);
        reload();
    };
    let sizes = Signal::derive(|| {
        vec![
            ("10".to_owned(), "10".to_owned()),
            ("20".to_owned(), "20".to_owned()),
            ("50".to_owned(), "50".to_owned()),
        ]
    });

    view! {
        <PageHeader
            title="Request details"
            description="Recorded requests from the state service, newest page first."
        >
            <Button
                label="Refresh"
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                on_click=Callback::new(move |()| reload())
            />
        </PageHeader>

        <PageBody>
            <Card>
                <CardHeader><CardTitle>"Filters"</CardTitle></CardHeader>
                <CardContent class="space-y-3">
                    <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                        <label class="space-y-1">
                            <span class="text-xs text-muted-foreground">"Provider"</span>
                            <Input
                                value=Signal::derive(move || provider.get())
                                on_input=Callback::new(move |value: String| set_provider.set(value))
                                placeholder="openai"
                                aria_label="Provider filter"
                            />
                        </label>
                        <label class="space-y-1">
                            <span class="text-xs text-muted-foreground">"Model"</span>
                            <Input
                                value=Signal::derive(move || model.get())
                                on_input=Callback::new(move |value: String| set_model.set(value))
                                placeholder="gpt-4o"
                                aria_label="Model filter"
                            />
                        </label>
                        <label class="space-y-1">
                            <span class="text-xs text-muted-foreground">"Status"</span>
                            <Input
                                value=Signal::derive(move || status.get())
                                on_input=Callback::new(move |value: String| set_status.set(value))
                                placeholder="success"
                                aria_label="Status filter"
                            />
                        </label>
                        <label class="space-y-1">
                            <span class="text-xs text-muted-foreground">"Rows per page"</span>
                            <Select
                                value=Signal::derive(move || page_size.get().to_string())
                                options=sizes
                                on_change=Callback::new(move |value: String| {
                                    if let Ok(size) = value.parse::<u64>() {
                                        set_page_size.set(size);
                                    }
                                })
                                aria_label="Rows per page"
                            />
                        </label>
                    </div>
                    <Button
                        label="Apply filters"
                        size=ButtonSize::Sm
                        on_click=Callback::new(move |()| apply())
                    />
                </CardContent>
            </Card>

            <Card>
                <CardHeader><CardTitle>"Requests"</CardTitle></CardHeader>
                <CardContent>
                    <Panel
                        state=details
                        on_retry=Callback::new(move |()| reload())
                        children=move |payload: Value| {
                            view! { <DetailsTable payload=payload page=page set_page=set_page /> }
                        }
                    />
                </CardContent>
            </Card>
        </PageBody>
    }
}

/// The table and its pager. Page state stays in the route; this view only renders it.
#[component]
fn DetailsTable(
    payload: Value,
    page: ReadSignal<u64>,
    set_page: WriteSignal<u64>,
) -> impl IntoView {
    let rows = payload
        .get("details")
        .and_then(Value::as_array)
        .map(|entries| entries.to_vec())
        .unwrap_or_default();
    let pagination = payload.get("pagination").unwrap_or(&Value::Null);
    let total_pages = numeric_field(pagination, "totalPages");
    let total_items = numeric_field(pagination, "totalItems");

    if rows.is_empty() {
        return view! {
            <TableEmpty message="No requests match these filters." columns=6 />
        }
        .into_any();
    }

    view! {
        <div class="space-y-3">
            <p class="text-xs text-muted-foreground">
                {format!("{total_items} matching requests")}
            </p>
            <TableFrame>
                <Table>
                    <TableHead>
                        <tr>
                            <TableHeaderCell>"Provider"</TableHeaderCell>
                            <TableHeaderCell>"Model"</TableHeaderCell>
                            <TableHeaderCell>"Endpoint"</TableHeaderCell>
                            <TableHeaderCell>"Status"</TableHeaderCell>
                            <TableHeaderCell>"Tokens"</TableHeaderCell>
                            <TableHeaderCell>"Latency"</TableHeaderCell>
                        </tr>
                    </TableHead>
                    <tbody>
                        {rows
                            .into_iter()
                            .map(|row| {
                                let provider = text_field(&row, "provider");
                                let model = text_field(&row, "model");
                                let endpoint = text_field(&row, "endpoint");
                                let code = numeric_field(&row, "statusCode");
                                let tokens = row
                                    .get("tokens")
                                    .and_then(|tokens| tokens.get("total_tokens"))
                                    .and_then(Value::as_u64)
                                    .map_or_else(|| "—".to_owned(), |value| value.to_string());
                                let latency = row
                                    .get("latency")
                                    .and_then(|value| value.get("total"))
                                    .and_then(Value::as_u64)
                                    .map_or_else(|| "—".to_owned(), |value| format!("{value} ms"));
                                view! {
                                    <TableRow>
                                        <TableCell>{provider}</TableCell>
                                        <TableCell class="font-mono text-xs">{model}</TableCell>
                                        <TableCell class="font-mono text-xs">{endpoint}</TableCell>
                                        <TableCell>
                                            <Badge variant=status_variant(code)>
                                                {if code == 0 { "—".to_owned() } else { code.to_string() }}
                                            </Badge>
                                        </TableCell>
                                        <TableCell class="font-mono text-xs tabular-nums">{tokens}</TableCell>
                                        <TableCell class="font-mono text-xs tabular-nums">{latency}</TableCell>
                                    </TableRow>
                                }
                            })
                            .collect_view()}
                    </tbody>
                </Table>
            </TableFrame>
            {if total_pages > 1 {
                view! {
                    <Pagination
                        page=Signal::derive(move || page.get() as usize)
                        page_count=Signal::derive(move || total_pages as usize)
                        on_change=Callback::new(move |next: usize| set_page.set(next as u64))
                        label="Request detail pages"
                    />
                }
                    .into_any()
            } else {
                view! { <span /> }.into_any()
            }}
        </div>
    }
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::{BadgeVariant, details_query, numeric_field, status_variant, text_field};

    #[test]
    fn empty_filters_are_not_sent() {
        assert_eq!(details_query(2, 20, "", "", ""), "?page=2&pageSize=20");
    }

    #[test]
    fn filters_are_encoded_and_keep_a_stable_order() {
        assert_eq!(
            details_query(1, 10, "open ai", "gpt/4", "429"),
            "?page=1&pageSize=10&provider=open%20ai&model=gpt%2F4&status=429"
        );
    }

    #[test]
    fn missing_fields_are_not_reported_as_zero_values() {
        let row = serde_json::json!({ "provider": "openai", "statusCode": 503 });
        assert_eq!(text_field(&row, "provider"), "openai");
        assert_eq!(text_field(&row, "model"), "—");
        assert_eq!(numeric_field(&row, "statusCode"), 503);
        assert_eq!(numeric_field(&row, "latencyMs"), 0);
    }

    #[test]
    fn status_tones_follow_http_classes() {
        assert_eq!(status_variant(200), BadgeVariant::Success);
        assert_eq!(status_variant(429), BadgeVariant::Warning);
        assert_eq!(status_variant(503), BadgeVariant::Destructive);
        assert_eq!(status_variant(0), BadgeVariant::Secondary);
    }
}

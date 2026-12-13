use leptos::prelude::*;

use crate::t;
use crate::ui::{
    Card, CardContent, CardHeader, CardTitle, Table, TableCell, TableHead, TableHeaderCell,
    TableRow,
};

pub(super) fn applied_configuration_card(
    require_api_key: bool,
    outbound_proxy_enabled: bool,
    pxpipe_enabled: bool,
) -> impl IntoView {
    let rows = [
        (t!("settings.require_api_key"), require_api_key),
        (t!("settings.outbound_proxy"), outbound_proxy_enabled),
        (t!("settings.pxpipe"), pxpipe_enabled),
    ];

    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Applied configuration status"</CardTitle>
            </CardHeader>
            <CardContent class="space-y-4">
                <div class="overflow-x-auto">
                    <Table>
                        <TableHead>
                            <TableRow hoverable=false>
                                <TableHeaderCell>"Setting"</TableHeaderCell>
                                <TableHeaderCell>{t!("import.stored")}</TableHeaderCell>
                                <TableHeaderCell>"Serving"</TableHeaderCell>
                            </TableRow>
                        </TableHead>
                        <tbody>
                            {rows.into_iter().map(|(label, stored)| view! {
                                <TableRow hoverable=false>
                                    <th scope="row" class="px-3 py-2.5 text-left font-medium">{label}</th>
                                    <TableCell><ConfigurationValue value=Some(stored) /></TableCell>
                                    <TableCell class="text-muted-foreground">
                                        <ConfigurationValue value=None />
                                    </TableCell>
                                </TableRow>
                            }).collect_view()}
                        </tbody>
                    </Table>
                </div>
                <div class="space-y-1">
                    <h3 class="text-sm font-medium">"Rejected resources"</h3>
                    <p class="text-sm text-muted-foreground"><ConfigurationValue value=None /></p>
                </div>
            </CardContent>
        </Card>
    }
}

/// Missing evidence is distinct from an explicitly disabled setting.
#[component]
fn ConfigurationValue(value: Option<bool>) -> impl IntoView {
    match value {
        Some(true) => t!("state.enabled"),
        Some(false) => t!("state.disabled"),
        None => "Not reported by the service".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_stored_values_and_distinguishes_unreported_from_off() {
        let owner = Owner::new();
        owner.set();
        crate::i18n::provide_embedded_locale();

        for (value, expected) in [
            (Some(true), "On"),
            (Some(false), "Off"),
            (None, "Not reported by the service"),
        ] {
            let html = view! { <ConfigurationValue value=value /> }.to_html();
            assert_eq!(html, expected);
        }
    }
}

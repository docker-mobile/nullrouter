//! Small inline charts for numbers the server actually sent.
//!
//! No chart library and no canvas: a data set is a list of labelled bars sized by a ratio. That is
//! enough for the comparisons a dashboard makes (requests vs tokens, prompt vs completion) and it
//! stays legible without a network fetch, a theme-specific canvas paint, or a JavaScript runtime.
//! A chart takes data from its caller and owns none of it.

use leptos::prelude::*;

/// One bar. `amount` is the real value; `value` is its already-formatted display form.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChartDatum {
    /// What this bar counts.
    pub label: String,
    /// The number to show, formatted by the caller.
    pub value: String,
    /// The value used to size the bar.
    pub amount: u64,
}

/// The five chart hues, exposed as tokens in the stylesheet.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ChartTone {
    /// The brand hue.
    #[default]
    One,
    /// Teal.
    Two,
    /// Amber.
    Three,
    /// Blue.
    Four,
    /// Rose.
    Five,
}

impl ChartTone {
    /// Cycle through the palette by row. Out-of-range rows keep the first hue.
    pub const fn for_index(index: usize) -> Self {
        match index {
            0 => Self::One,
            1 => Self::Two,
            2 => Self::Three,
            3 => Self::Four,
            _ => Self::Five,
        }
    }

    /// A literal class so Tailwind's source scanner can find it.
    const fn bar_class(self) -> &'static str {
        match self {
            Self::One => "bg-chart-1",
            Self::Two => "bg-chart-2",
            Self::Three => "bg-chart-3",
            Self::Four => "bg-chart-4",
            Self::Five => "bg-chart-5",
        }
    }
}

/// Bar widths relative to the largest amount. A zero-valued set draws nothing rather than dividing
/// by zero; negative amounts cannot occur because [`ChartDatum::amount`] is unsigned.
pub fn ratios(data: &[ChartDatum]) -> Vec<f64> {
    let Some(max) = data.iter().map(|datum| datum.amount).max() else {
        return Vec::new();
    };
    if max == 0 {
        return vec![0.0; data.len()];
    }
    data.iter()
        .map(|datum| (datum.amount as f64 / max as f64).clamp(0.0, 1.0))
        .collect()
}

/// One line of the accessible label.
fn summary_line(datum: &ChartDatum) -> String {
    format!("{}: {}", datum.label, datum.value)
}

/// A labelled horizontal bar chart. Controlled: the caller owns the data.
#[component]
pub fn BarChart(
    /// What the chart compares.
    #[prop(into)]
    title: String,
    /// Optional sentence under the title.
    #[prop(optional, into)]
    description: Option<String>,
    /// The bars, in display order.
    #[prop(into)]
    data: Signal<Vec<ChartDatum>>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let outer = format!(
        "space-y-3 rounded-lg border border-border/70 bg-muted/25 px-3 py-3 {}",
        class.unwrap_or_default()
    );

    view! {
        <div class=outer>
            <div class="space-y-0.5">
                <p class="text-xs font-medium text-foreground">{title.clone()}</p>
                {description.map(|text| {
                    view! { <p class="text-[0.6875rem] text-muted-foreground">{text}</p> }
                })}
            </div>
            {move || {
                let entries = data.get();
                let widths = ratios(&entries);
                let label = if entries.is_empty() {
                    format!("{title}. No data.")
                } else {
                    let parts = entries.iter().map(summary_line).collect::<Vec<_>>().join(", ");
                    format!("{title}. {parts}.")
                };
                let rows = entries
                    .into_iter()
                    .enumerate()
                    .map(|(index, datum)| {
                        let width = widths.get(index).copied().unwrap_or(0.0);
                        let bar = ChartTone::for_index(index).bar_class();
                        let style = format!("width: {:.1}%", width * 100.0);
                        let name = datum.label.clone();
                        let value = datum.value.clone();
                        view! {
                            <div class="space-y-1">
                                <div class="flex items-baseline justify-between gap-2">
                                    <span class="truncate text-[0.6875rem] text-muted-foreground">{name}</span>
                                    <span class="shrink-0 font-mono text-[0.6875rem] tabular-nums text-foreground">
                                        {value}
                                    </span>
                                </div>
                                <div class="h-1.5 overflow-hidden rounded-full bg-muted">
                                    <div class=format!("h-full rounded-full transition-[width] duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)] {bar}") style=style />
                                </div>
                            </div>
                        }
                    })
                    .collect_view();
                view! {
                    <div class="space-y-2.5" role="img" aria-label=label>{rows}</div>
                }
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{ChartDatum, ChartTone, ratios};

    fn datum(label: &str, amount: u64) -> ChartDatum {
        ChartDatum {
            label: label.to_owned(),
            value: amount.to_string(),
            amount,
        }
    }

    #[test]
    fn bars_are_relative_to_the_largest_value() {
        let values = vec![datum("a", 50), datum("b", 100), datum("c", 25)];
        let scaled = ratios(&values);
        assert_eq!(scaled.len(), 3);
        assert!((scaled.first().copied().unwrap_or(-1.0) - 0.5).abs() < f64::EPSILON);
        assert!((scaled.get(1).copied().unwrap_or(-1.0) - 1.0).abs() < f64::EPSILON);
        assert!((scaled.get(2).copied().unwrap_or(-1.0) - 0.25).abs() < f64::EPSILON);
    }

    #[test]
    fn an_empty_or_zero_set_draws_nothing() {
        assert!(ratios(&[]).is_empty());
        assert_eq!(
            ratios(&[datum("zero", 0), datum("also zero", 0)]),
            vec![0.0, 0.0]
        );
    }

    #[test]
    fn the_palette_cycles_without_indexing() {
        assert_eq!(ChartTone::for_index(0), ChartTone::One);
        assert_eq!(ChartTone::for_index(2), ChartTone::Three);
        assert_eq!(ChartTone::for_index(99), ChartTone::Five);
        assert!(ChartTone::for_index(4).bar_class().contains("chart-5"));
    }
}

//! Progress: a controlled bar with an honest accessible value.
//!
//! No timer and no animation of its own. The caller supplies a value; the width follows it, and the
//! ARIA attributes report the same number. A missing or non-positive maximum reads as zero rather
//! than dividing by zero.

use leptos::prelude::*;

/// Percentage of the maximum, clamped to 0–100.
pub fn percent(value: f64, max: f64) -> f64 {
    if !max.is_finite() || max <= 0.0 || !value.is_finite() {
        return 0.0;
    }
    (value / max * 100.0).clamp(0.0, 100.0)
}

/// A controlled progress bar.
#[component]
pub fn Progress(
    #[prop(into)] value: Signal<f64>,
    #[prop(optional)] max: Option<f64>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let max = max.unwrap_or(100.0);
    let classes = format!(
        "relative h-1.5 w-full overflow-hidden rounded-full bg-muted {}",
        class.unwrap_or_default()
    );

    view! {
        <div
            class=classes
            role="progressbar"
            aria-label=label
            aria-valuemin="0"
            aria-valuemax=max.to_string()
            aria-valuenow=move || value.get().to_string()
        >
            <div
                class="h-full rounded-full bg-brand transition-[width] duration-[240ms] \
                       ease-[cubic-bezier(0.22,1,0.36,1)]"
                style=move || format!("width: {:.1}%", percent(value.get(), max))
            />
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn values_are_clamped_to_the_available_range() {
        assert!((percent(50.0, 100.0) - 50.0).abs() < f64::EPSILON);
        assert!((percent(150.0, 100.0) - 100.0).abs() < f64::EPSILON);
        assert!((percent(-5.0, 100.0)).abs() < f64::EPSILON);
    }

    #[test]
    fn a_non_positive_or_non_finite_max_is_not_a_division_by_zero() {
        assert_eq!(percent(5.0, 0.0), 0.0);
        assert_eq!(percent(5.0, -1.0), 0.0);
        assert_eq!(percent(5.0, f64::NAN), 0.0);
    }
}

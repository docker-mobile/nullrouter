//! Slider: a controlled range input.
//!
//! The browser owns dragging, keyboard stepping and ARIA semantics. This component only formats the
//! value back to the caller and snaps it to the step when the caller asks for one. No internal state
//! can drift from the server setting the slider represents.

use leptos::prelude::*;

/// Snap a raw value into `[min, max]` and onto the step grid. A non-positive step means "no snapping".
pub fn clamp_step(value: f64, min: f64, max: f64, step: f64) -> f64 {
    if !value.is_finite() || !min.is_finite() || !max.is_finite() || min > max {
        return min;
    }
    let bounded = value.clamp(min, max);
    if !step.is_finite() || step <= 0.0 {
        return bounded;
    }
    let steps = ((bounded - min) / step).round();
    (min + steps * step).clamp(min, max)
}

/// A controlled slider with an optional visible label.
#[component]
pub fn Slider(
    #[prop(into)] value: Signal<f64>,
    #[prop(into)] on_change: Callback<f64>,
    #[prop(optional)] min: Option<f64>,
    #[prop(optional)] max: Option<f64>,
    #[prop(optional)] step: Option<f64>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let min = min.unwrap_or(0.0);
    let max = max.unwrap_or(1.0);
    let step = step.unwrap_or(0.0);
    let step_attr = if step > 0.0 {
        step.to_string()
    } else {
        "any".to_owned()
    };
    let classes = format!(
        "h-1.5 w-full cursor-pointer appearance-none rounded-full bg-muted \
         accent-brand outline-none focus-visible:ring-[3px] \
         focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-50 {}",
        class.unwrap_or_default()
    );

    view! {
        <label class="block space-y-1.5">
            {label.map(|text| view! { <span class="block text-xs font-medium text-muted-foreground">{text}</span> })}
            <input
                type="range"
                min=min.to_string()
                max=max.to_string()
                step=step_attr
                class=classes
                prop:value=move || value.get()
                on:input=move |event| {
                    let raw = event_target_value(&event)
                        .parse::<f64>()
                        .unwrap_or(value.get_untracked());
                    on_change.run(clamp_step(raw, min, max, step));
                }
            />
        </label>
    }
}

#[cfg(test)]
mod tests {
    use super::clamp_step;

    #[test]
    fn values_are_bounded_by_the_range() {
        assert_eq!(clamp_step(-1.0, 0.0, 10.0, 1.0), 0.0);
        assert_eq!(clamp_step(11.0, 0.0, 10.0, 1.0), 10.0);
        assert_eq!(clamp_step(4.0, 0.0, 10.0, 0.0), 4.0);
    }

    #[test]
    fn snapping_uses_the_step_grid_and_never_overshoots() {
        assert!((clamp_step(3.4, 0.0, 10.0, 0.5) - 3.5).abs() < f64::EPSILON);
        assert_eq!(clamp_step(9.9, 0.0, 10.0, 0.5), 10.0);
        assert_eq!(clamp_step(f64::NAN, 0.0, 10.0, 1.0), 0.0);
    }
}

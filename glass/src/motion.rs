//! Keep visual feedback separate from hit testing and the underlying values.
use super::*;
use std::hash::Hash;

pub(super) fn value(ui: &mut Ui, id: Id, target: f32, tuning: Tuning) -> f32 {
    if ui.ctx.theme.reduce_motion {
        return target;
    }
    ui.ctx.animate(id, target, tuning)
}

#[derive(Clone, Copy)]
struct Transition {
    key: Id,
    start: f64,
}

pub(super) fn reveal(ui: &mut Ui, id: Id, key: impl Hash, seconds: f32) -> f32 {
    let now = ui.ctx.time;
    let key = Id::new(key);
    let state = ui.ctx.try_get::<Transition>(id);
    let start = if ui.ctx.theme.reduce_motion || seconds <= 0. {
        now - seconds as f64
    } else {
        state.filter(|s| s.key == key).map_or(now, |s| s.start)
    };
    ui.ctx.set(id, Transition { key, start });
    if ui.ctx.theme.reduce_motion || seconds <= 0. {
        return 1.;
    }
    let elapsed = ((now - start) as f32 / seconds).clamp(0., 1.);
    if elapsed < 1. {
        ui.ctx.request_repaint_after(Duration::from_millis(16));
    }
    1. - (1. - elapsed).powi(3)
}

/// Briefly accent a changed value without counting through incorrect values.
pub(super) fn feedback(ui: &mut Ui, id: Id, text: &str, size: f32, color: Color) {
    let t = reveal(ui, id, text, 0.32);
    let style = TextStyle::new(size).wrap(ui.available_width());
    ui.styled_text(text, style, MINT.lerp(color, t));
}

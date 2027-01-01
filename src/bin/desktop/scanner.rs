use gtk::cairo::{Context, LinearGradient, RadialGradient};
use gtk::prelude::*;
use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

fn color(c: &Context, r: f64, g: f64, b: f64, a: f64) {
    c.set_source_rgba(r, g, b, a);
}
fn rounded(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -PI / 2., 0.);
    c.arc(x + w - r, y + h - r, r, 0., PI / 2.);
    c.arc(x + r, y + h - r, r, PI / 2., PI);
    c.arc(x + r, y + r, r, PI, 3. * PI / 2.);
    c.close_path();
}
fn face_transform(c: &Context, y: f64) {
    c.translate(0., y);
    // Project the square onto a shallow isometric plane.
    c.transform(gtk::cairo::Matrix::new(1., 0.44, -1., 0.44, 0., 0.));
}
fn tile(c: &Context, y: f64, size: f64, depth: f64, top: bool, glass: bool) {
    let h = size / 2.;
    // Stacked silhouettes provide a continuous rounded edge.
    for i in (0..=18).rev() {
        let d = depth * i as f64 / 18.;
        c.save().ok();
        face_transform(c, y + d);
        rounded(c, -h, -h, size, size, 15.);
        let t = i as f64 / 18.;
        color(
            c,
            0.27 + 0.28 * (1. - t),
            0.09 + 0.19 * (1. - t),
            0.63 + 0.22 * (1. - t),
            1.,
        );
        let _ = c.fill();
        let _ = c.restore();
    }
    c.save().ok();
    face_transform(c, y);
    rounded(c, -h, -h, size, size, 15.);
    let g = LinearGradient::new(-h, -h, h, h);
    if top {
        g.add_color_stop_rgba(0., 0.98, 1., 1., 1.);
        g.add_color_stop_rgba(0.26, 0.72, 0.91, 1., 1.);
        g.add_color_stop_rgba(0.60, 0.49, 0.54, 0.98, 1.);
        g.add_color_stop_rgba(1., 0.73, 0.35, 0.97, 1.);
    } else {
        g.add_color_stop_rgba(0., 0.82, 0.77, 1., 1.);
        g.add_color_stop_rgba(0.4, 0.50, 0.40, 0.97, 1.);
        g.add_color_stop_rgba(1., 0.80, 0.26, 0.92, 1.);
    }
    let _ = c.set_source(&g);
    let _ = c.fill_preserve();
    color(c, 0.92, 0.96, 1., 0.82);
    c.set_line_width(1.7);
    let _ = c.stroke();
    if glass {
        rounded(c, -h + 4., -h + 4., size - 8., size - 8., 12.);
        color(c, 0.96, 0.98, 1., 0.30);
        c.set_line_width(1.2);
        let _ = c.stroke();
        c.save().ok();
        rounded(c, -h + 2., -h + 2., size - 4., size - 4., 13.);
        c.clip();
        let sheen = LinearGradient::new(-h, -h, h, h);
        sheen.add_color_stop_rgba(0., 1., 1., 1., 0.65);
        sheen.add_color_stop_rgba(0.37, 1., 1., 1., 0.06);
        sheen.add_color_stop_rgba(0.40, 1., 1., 1., 0.26);
        sheen.add_color_stop_rgba(0.53, 1., 1., 1., 0.);
        c.rectangle(-h, -h, size, size);
        let _ = c.set_source(&sheen);
        let _ = c.fill();
        let _ = c.restore();
    }
    if top {
        // Original angular Aurora mark, cut from an open triangular ribbon.
        c.move_to(-29., 23.);
        c.line_to(-5., -28.);
        c.line_to(8., -28.);
        c.line_to(34., 23.);
        c.line_to(18., 23.);
        c.line_to(1., -12.);
        c.line_to(-15., 23.);
        c.close_path();
        color(c, 0.98, 1., 1., 0.96);
        let _ = c.fill();
        c.move_to(-10., 14.);
        c.line_to(2., 2.);
        c.line_to(14., 14.);
        c.close_path();
        color(c, 0.94, 0.98, 1., 0.92);
        let _ = c.fill();
    }
    let _ = c.restore();
}
fn star(c: &Context, x: f64, y: f64, r: f64, a: f64) {
    color(c, 0.91, 0.97, 1., a);
    c.move_to(x, y - r);
    c.curve_to(
        x + 0.12 * r,
        y - 0.16 * r,
        x + 0.16 * r,
        y - 0.12 * r,
        x + r,
        y,
    );
    c.curve_to(
        x + 0.16 * r,
        y + 0.12 * r,
        x + 0.12 * r,
        y + 0.16 * r,
        x,
        y + r,
    );
    c.curve_to(
        x - 0.12 * r,
        y + 0.16 * r,
        x - 0.16 * r,
        y + 0.12 * r,
        x - r,
        y,
    );
    c.curve_to(
        x - 0.16 * r,
        y - 0.12 * r,
        x - 0.12 * r,
        y - 0.16 * r,
        x,
        y - r,
    );
    let _ = c.fill();
}
fn orbit(c: &Context, t: f64, front: bool, busy: bool) {
    for k in 0..2 {
        let rx = 119. + k as f64 * 15.;
        let ry = 36. + k as f64 * 9.;
        let start = if front { 0. } else { PI };
        c.save().ok();
        c.translate(0., if k == 0 { 9. } else { 12. });
        c.rotate(if k == 0 { -0.13 } else { 0.10 });
        c.scale(rx, ry);
        c.arc(0., 0., 1., start, start + PI);
        color(c, 0.76, 0.80, 1., if k == 0 { 0.47 } else { 0.23 });
        c.set_line_width(if k == 0 { 0.013 } else { 0.009 });
        let _ = c.stroke();
        let a = t * (if busy { 1.8 } else { 0.65 }) + k as f64 * 2.7;
        if (a.rem_euclid(TAU) < PI) == front {
            c.arc(a.cos(), a.sin(), 0.022, 0., TAU);
            color(c, 0.89, 0.96, 1., 0.95);
            let _ = c.fill();
        }
        let _ = c.restore();
    }
}
fn draw(c: &Context, w: i32, h: i32, t: f64, busy: bool, glass: bool) {
    let s = (h as f64 / 215.).min(w as f64 / 310.);
    c.translate(w as f64 / 2., h as f64 / 2.);
    c.scale(s, s);
    let bob = (t * 1.35).sin() * 3.;
    // Soft pools of light, clipped only by the drawing area.
    c.save().ok();
    c.translate(0., 70.);
    c.scale(1., 0.24);
    let shadow = RadialGradient::new(0., 0., 2., 0., 0., 88.);
    shadow.add_color_stop_rgba(0., 0.12, 0.04, 0.37, 0.42);
    shadow.add_color_stop_rgba(1., 0.18, 0.06, 0.46, 0.);
    c.arc(0., 0., 88., 0., TAU);
    let _ = c.set_source(&shadow);
    let _ = c.fill();
    let _ = c.restore();
    orbit(c, t, false, busy);
    c.save().ok();
    c.translate(0., bob);
    let lift = if busy {
        8. * (t * 4.1).sin()
    } else {
        2. * (t * 1.35).sin()
    };
    tile(c, 29. + lift, 90., 10., false, glass);
    tile(c, 5., 90., 9., false, glass);
    tile(c, -22. - lift, 90., 10., true, glass);
    let _ = c.restore();
    orbit(c, t, true, busy);
    if busy {
        let p = (t * 0.42).fract();
        let x = -93. + 186. * p;
        c.save().ok();
        c.move_to(x - 13., -68.);
        c.line_to(x + 6., -68.);
        c.line_to(x + 36., 56.);
        c.line_to(x + 17., 56.);
        c.close_path();
        let g = LinearGradient::new(x - 13., 0., x + 36., 0.);
        g.add_color_stop_rgba(0., 0.4, 0.94, 1., 0.);
        g.add_color_stop_rgba(0.5, 0.62, 0.97, 1., 0.27 * (PI * p).sin());
        g.add_color_stop_rgba(1., 0.4, 0.94, 1., 0.);
        let _ = c.set_source(&g);
        let _ = c.fill();
        let _ = c.restore();
    }
    for (x, y, r, phase) in [
        (-91., -39., 5., 0.),
        (88., -45., 6., 1.4),
        (-67., 48., 3., 2.),
        (104., 21., 3.5, 3.),
        (43., -78., 3., 4.),
    ] {
        let a = 0.56 + 0.32 * (t * 1.8 + phase).sin();
        star(c, x, y, r * (0.85 + 0.15 * (t + phase).sin()), a);
    }
}
pub(super) fn artwork(scanning: bool, reduced: bool, glass: bool) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_height(246);
    area.set_hexpand(true);
    let elapsed = Rc::new(Cell::new(0.0_f64));
    let state = elapsed.clone();
    area.set_draw_func(move |_, c, w, h| draw(c, w, h, state.get(), scanning, glass));
    if !reduced {
        let origin = Cell::new(None);
        area.add_tick_callback(move |widget, clock| {
            let start = origin.get().unwrap_or_else(|| {
                let now = clock.frame_time();
                origin.set(Some(now));
                now
            });
            elapsed.set((clock.frame_time() - start) as f64 / 1_000_000.);
            widget.queue_draw();
            gtk::glib::ControlFlow::Continue
        });
    }
    area
}

use gtk::cairo::{Context, LinearGradient};
use gtk::prelude::*;
use std::f64::consts::PI;

type Color = (f64, f64, f64);
fn color(c: &Context, v: Color) {
    c.set_source_rgb(v.0, v.1, v.2);
}
fn round(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    c.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    c.arc(x + r, y + h - r, r, PI / 2.0, PI);
    c.arc(x + r, y + r, r, PI, 1.5 * PI);
    c.close_path();
}
fn glaze(c: &Context, top: Color, mid: Color, low: Color, y: f64, end: f64) {
    let g = LinearGradient::new(0.0, y, 2.0, end);
    for (p, v) in [(0.0, top), (0.43, mid), (1.0, low)] {
        g.add_color_stop_rgb(p, v.0, v.1, v.2);
    }
    let _ = c.set_source(&g);
    let _ = c.fill();
}
fn disk(c: &Context, x: f64, y: f64, r: f64) {
    c.new_sub_path();
    c.arc(x, y, r, 0.0, 2.0 * PI);
}
fn shine(c: &Context) {
    c.set_source_rgba(1.0, 1.0, 1.0, 0.5);
    c.set_line_width(0.65);
    c.set_line_cap(gtk::cairo::LineCap::Round);
}
fn star(c: &Context, x: f64, y: f64, r: f64) {
    c.move_to(x, y - r);
    c.curve_to(
        x + 0.15 * r,
        y - 0.18 * r,
        x + 0.18 * r,
        y - 0.15 * r,
        x + r,
        y,
    );
    c.curve_to(
        x + 0.18 * r,
        y + 0.15 * r,
        x + 0.15 * r,
        y + 0.18 * r,
        x,
        y + r,
    );
    c.curve_to(
        x - 0.15 * r,
        y + 0.18 * r,
        x - 0.18 * r,
        y + 0.15 * r,
        x - r,
        y,
    );
    c.curve_to(
        x - 0.18 * r,
        y - 0.15 * r,
        x - 0.15 * r,
        y - 0.18 * r,
        x,
        y - r,
    );
    c.close_path();
}
fn tile(
    c: &Context,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: f64,
    (top, mid, low): (Color, Color, Color),
) {
    round(c, x, y + 0.8, w, h, r);
    c.set_source_rgba(0.04, 0.02, 0.12, 0.38);
    let _ = c.fill();
    round(c, x, y, w, h, r);
    glaze(c, top, mid, low, y, y + h);
}
pub(super) fn icon(kind: &str, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    let kind = kind.to_owned();
    a.set_draw_func(move |_, c, w, h| {
        let s = f64::from(w.min(h)) / 24.0;
        c.scale(s, s);
        if kind == "brand" {
            c.move_to(1.6, 20.0);
            c.line_to(9.2, 3.8);
            c.curve_to(10.5, 0.9, 13.3, 0.9, 14.7, 3.8);
            c.line_to(22.5, 20.0);
            c.curve_to(20.0, 22.7, 17.1, 20.6, 15.2, 16.9);
            c.line_to(12.0, 10.5);
            c.line_to(7.5, 20.0);
            c.curve_to(5.5, 23.0, 3.0, 22.2, 1.6, 20.0);
            c.close_path();
            glaze(
                c,
                (0.57, 1.0, 0.98),
                (0.46, 0.48, 1.0),
                (0.93, 0.27, 0.64),
                1.0,
                23.0,
            );
            star(c, 12.0, 19.5, 2.1);
            color(c, (0.65, 0.92, 1.0));
            let _ = c.fill();
            return;
        }
        let (top, mid, low) = match kind.as_str() {
            "overview" => ((0.65, 0.48, 1.0), (0.37, 0.20, 0.78), (0.17, 0.10, 0.42)),
            "apps" => ((1.0, 0.70, 0.35), (0.90, 0.32, 0.13), (0.53, 0.13, 0.15)),
            "storage" => ((0.55, 0.64, 1.0), (0.25, 0.35, 0.80), (0.13, 0.15, 0.45)),
            "photos" => ((1.0, 0.57, 0.76), (0.75, 0.20, 0.52), (0.39, 0.10, 0.36)),
            _ => ((0.37, 0.94, 0.84), (0.04, 0.52, 0.52), (0.03, 0.24, 0.33)),
        };
        tile(c, 0.8, 0.7, 22.4, 22.0, 6.0, (top, mid, low));
        round(c, 1.2, 1.1, 21.6, 21.2, 5.6);
        c.set_source_rgba(1.0, 1.0, 1.0, 0.25);
        c.set_line_width(0.65);
        let _ = c.stroke();
        match kind.as_str() {
            "overview" => {
                // A beveled, faceted sparkle.
                star(c, 10.2, 13.0, 7.2);
                glaze(
                    c,
                    (1.0, 0.95, 1.0),
                    (0.87, 0.72, 1.0),
                    (0.57, 0.43, 1.0),
                    5.0,
                    21.0,
                );
                star(c, 17.8, 6.5, 3.3);
                color(c, (1.0, 0.93, 0.77));
                let _ = c.fill();
            }
            "apps" => {
                for (x, y, t, m, l) in [
                    (
                        4.5,
                        4.7,
                        (1.0, 0.91, 0.59),
                        (1.0, 0.64, 0.25),
                        (0.87, 0.34, 0.15),
                    ),
                    (
                        13.0,
                        4.7,
                        (1.0, 0.80, 0.64),
                        (1.0, 0.48, 0.35),
                        (0.81, 0.22, 0.23),
                    ),
                    (
                        4.5,
                        13.0,
                        (0.81, 0.91, 1.0),
                        (0.52, 0.70, 1.0),
                        (0.29, 0.39, 0.82),
                    ),
                    (
                        13.0,
                        13.0,
                        (1.0, 0.81, 0.84),
                        (0.99, 0.46, 0.61),
                        (0.77, 0.23, 0.44),
                    ),
                ] {
                    tile(c, x, y, 6.4, 6.2, 1.7, (t, m, l));
                    shine(c);
                    c.move_to(x + 1.4, y + 1.0);
                    c.line_to(x + 4.4, y + 1.0);
                    let _ = c.stroke();
                }
            }
            "storage" => {
                // A compact drive with a metallic top and a lit status LED.
                c.move_to(5.0, 10.0);
                c.line_to(8.1, 5.7);
                c.line_to(18.5, 5.7);
                c.line_to(20.0, 11.0);
                c.line_to(18.5, 14.0);
                c.line_to(4.5, 14.0);
                c.close_path();
                glaze(
                    c,
                    (0.89, 0.92, 1.0),
                    (0.59, 0.69, 0.96),
                    (0.32, 0.40, 0.75),
                    5.0,
                    15.0,
                );
                round(c, 4.4, 12.1, 15.2, 5.8, 1.8);
                glaze(
                    c,
                    (0.58, 0.68, 0.98),
                    (0.30, 0.39, 0.75),
                    (0.18, 0.22, 0.52),
                    12.0,
                    18.0,
                );
                shine(c);
                c.move_to(6.2, 12.5);
                c.line_to(17.5, 12.5);
                let _ = c.stroke();
                disk(c, 16.9, 15.3, 0.9);
                color(c, (0.47, 1.0, 0.83));
                let _ = c.fill();
                c.set_source_rgba(0.12, 0.16, 0.39, 0.8);
                c.set_line_width(0.7);
                c.move_to(7.0, 15.5);
                c.line_to(11.5, 15.5);
                let _ = c.stroke();
            }
            "photos" => {
                c.save().ok();
                c.translate(12.0, 12.0);
                c.rotate(-0.13);
                c.translate(-12.0, -12.0);
                tile(
                    c,
                    4.2,
                    4.8,
                    15.6,
                    15.0,
                    2.5,
                    ((1.0, 0.93, 0.88), (1.0, 0.75, 0.72), (0.75, 0.40, 0.57)),
                );
                round(c, 5.6, 6.2, 12.8, 10.4, 1.3);
                glaze(
                    c,
                    (0.34, 0.69, 1.0),
                    (0.57, 0.43, 0.91),
                    (0.88, 0.38, 0.66),
                    6.2,
                    17.0,
                );
                disk(c, 15.3, 9.0, 1.65);
                color(c, (1.0, 0.86, 0.48));
                let _ = c.fill();
                c.move_to(5.7, 15.4);
                c.line_to(9.5, 10.8);
                c.line_to(13.3, 14.6);
                c.line_to(15.3, 12.6);
                c.line_to(18.3, 15.4);
                c.line_to(18.3, 16.5);
                c.line_to(5.7, 16.5);
                c.close_path();
                glaze(
                    c,
                    (0.49, 0.92, 0.88),
                    (0.24, 0.69, 0.74),
                    (0.24, 0.42, 0.70),
                    10.0,
                    17.0,
                );
                c.restore().ok();
            }
            "data" => {
                round(c, 4.0, 5.6, 7.8, 5.4, 1.8);
                color(c, (0.31, 1., 0.87));
                let _ = c.fill();
                round(c, 4.0, 7.5, 16., 10.8, 2.);
                glaze(
                    c,
                    (0.66, 1., 0.91),
                    (0.14, 0.83, 0.8),
                    (0.04, 0.47, 0.60),
                    7.5,
                    18.3,
                );
                round(c, 4., 9., 16., 9.2, 2.);
                glaze(
                    c,
                    (0.91, 1., 1.),
                    (0.67, 1., 0.94),
                    (0.31, 0.92, 0.83),
                    9.,
                    18.2,
                );
            }
            _ => {
                // A luminous instrument display.
                round(c, 4.4, 5.1, 15.2, 13.6, 3.0);
                glaze(
                    c,
                    (0.09, 0.40, 0.46),
                    (0.04, 0.28, 0.34),
                    (0.03, 0.18, 0.27),
                    5.0,
                    19.0,
                );
                c.set_line_join(gtk::cairo::LineJoin::Round);
                c.set_line_cap(gtk::cairo::LineCap::Round);
                c.move_to(6.1, 12.3);
                c.line_to(9.0, 12.3);
                c.line_to(10.5, 8.4);
                c.line_to(13.0, 15.9);
                c.line_to(15.0, 10.8);
                c.line_to(17.8, 10.8);
                c.set_line_width(2.6);
                c.set_source_rgba(0.20, 1.0, 0.78, 0.23);
                let _ = c.stroke_preserve();
                c.set_line_width(1.3);
                color(c, (0.52, 1.0, 0.83));
                let _ = c.stroke();
            }
        }
    });
    a
}

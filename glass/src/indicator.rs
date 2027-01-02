use std::sync::{LazyLock, mpsc::Sender};

use ksni::Tray;

use super::tray::Action;

pub(super) struct Indicator {
    pub(super) tx: Sender<Action>,
}

impl Indicator {
    fn send(&self, action: Action) {
        let _ = self.tx.send(action);
    }

    fn item(label: &str, action: fn() -> Action) -> ksni::MenuItem<Self> {
        ksni::menu::StandardItem {
            label: label.into(),
            activate: Box::new(move |tray: &mut Self| tray.send(action())),
            ..Default::default()
        }
        .into()
    }
}

impl Tray for Indicator {
    fn id(&self) -> String {
        "io.github.chikobara.Aurora".into()
    }

    fn title(&self) -> String {
        "Aurora".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(Action::Open);
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        ICONS.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Aurora".into(),
            description: "System maintenance".into(),
            icon_pixmap: self.icon_pixmap(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            Self::item("Open Aurora", || Action::Open),
            Self::item("Scan now", || Action::Scan),
            ksni::MenuItem::Separator,
            Self::item("Packages", || Action::Packages),
            Self::item("Files", || Action::Files),
            Self::item("Activity", || Action::Activity),
            ksni::MenuItem::Separator,
            Self::item("Quit Aurora", || Action::Quit),
        ]
    }
}

// Render in a 64-unit coordinate system. The three slanted strokes match the
// application wordmark; a rounded night-sky tile keeps them visible on light
// and dark panels alike.
static ICONS: LazyLock<Vec<ksni::Icon>> = LazyLock::new(|| vec![render_icon(32), render_icon(64)]);

fn segment_distance(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((x - ax - t * dx).powi(2) + (y - ay - t * dy).powi(2)).sqrt()
}

fn sample(x: f32, y: f32) -> Option<[u8; 3]> {
    // Rounded rectangle with a four-unit transparent margin.
    let qx = (x - 32.0).abs() - 19.0;
    let qy = (y - 32.0).abs() - 19.0;
    let edge = qx.max(0.0).hypot(qy.max(0.0));
    if edge > 11.0 {
        return None;
    }
    let strokes = [
        (17.0, 36.0, [0x71, 0xf2, 0xc4]),
        (27.0, 30.0, [0x85, 0xd5, 0xff]),
        (37.0, 30.0, [0xb7, 0xa3, 0xff]),
    ];
    for (ax, ay, color) in strokes {
        if segment_distance(x, y, ax, ay + 15.0, ax + 8.0, ay - 8.0) <= 2.8 {
            return Some(color);
        }
    }
    let t = ((x + y) / 128.0).clamp(0.0, 1.0);
    let top = [0x17 as f32, 0x29 as f32, 0x47 as f32];
    let bottom = [0x30 as f32, 0x22 as f32, 0x54 as f32];
    let rim = edge > 10.1;
    let mut color = [0; 3];
    for i in 0..3 {
        color[i] = (top[i] * (1.0 - t) + bottom[i] * t + if rim { 15.0 } else { 0.0 }) as u8;
    }
    Some(color)
}

fn render_icon(size: i32) -> ksni::Icon {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    let scale = 64.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let mut rgb = [0u32; 3];
            let mut count = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    if let Some(color) = sample(
                        (x as f32 + (sx as f32 + 0.5) / 4.0) * scale,
                        (y as f32 + (sy as f32 + 0.5) / 4.0) * scale,
                    ) {
                        count += 1;
                        for i in 0..3 {
                            rgb[i] += u32::from(color[i]);
                        }
                    }
                }
            }
            // StatusNotifierItem expects network-order ARGB, with straight alpha.
            data.push((count * 255 / 16) as u8);
            for channel in rgb {
                data.push(if count == 0 {
                    0
                } else {
                    (channel / count) as u8
                });
            }
        }
    }
    ksni::Icon {
        width: size,
        height: size,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn icons_have_argb_layout_and_transparency() {
        for icon in ICONS.iter() {
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
            assert_eq!(&icon.data[..4], &[0, 0, 0, 0]);
            assert!(
                icon.data
                    .chunks_exact(4)
                    .any(|p| p[0] == 255 && p[1..] == [0x71, 0xf2, 0xc4])
            );
            assert!(icon.data.chunks_exact(4).any(|p| p[0] > 0 && p[0] < 255));
        }
    }

    #[test]
    fn activation_and_menu_send_expected_actions() {
        let (tx, rx) = mpsc::channel();
        let mut tray = Indicator { tx };
        tray.activate(0, 0);
        assert!(matches!(rx.recv().unwrap(), Action::Open));
        let menu = tray.menu();
        let mut labels = Vec::new();
        for item in menu {
            if let ksni::MenuItem::Standard(item) = item {
                labels.push(item.label);
                (item.activate)(&mut tray);
            }
        }
        assert_eq!(
            labels,
            [
                "Open Aurora",
                "Scan now",
                "Packages",
                "Files",
                "Activity",
                "Quit Aurora"
            ]
        );
        let actions: Vec<_> = rx.try_iter().collect();
        assert!(matches!(
            actions.as_slice(),
            [
                Action::Open,
                Action::Scan,
                Action::Packages,
                Action::Files,
                Action::Activity,
                Action::Quit
            ]
        ));
    }
}

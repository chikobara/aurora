use super::*;
use rust_glass::{headless::Headless, input::Event};

fn click(h: &mut Headless, a: &mut Aurora, x: f32, y: f32) {
    for evt in [
        Event::PointerMoved(vec2(x, y)),
        Event::PointerDown,
        Event::PointerUp,
    ] {
        h.step(a, 1. / 60., &[evt]);
    }
}
fn capture(h: &mut Headless, a: &mut Aurora, name: &str) {
    h.settle(a, 0.65);
    image::save_buffer(
        format!("target/{name}.png"),
        &h.pixels(),
        1120,
        760,
        image::ColorType::Rgba8,
    )
    .unwrap();
}
#[test]
#[ignore = "requires Vulkan"]
fn render_demo() {
    let mut a = Aurora::new(true);
    let mut h = Headless::new(1120, 760, 1.).unwrap();
    println!("{}", h.describe());
    a.setup(&mut h.ctx);
    capture(&mut h, &mut a, "overview");
    click(&mut h, &mut a, 150., 385.);
    assert!(a.pending.is_some());
    for _ in 0..50 {
        h.step(&mut a, 0.04, &[]);
    }
    assert!(a.scan.is_some());
    capture(&mut h, &mut a, "results");
    click(&mut h, &mut a, 205., 600.);
    assert_eq!(a.tab, 1);
    capture(&mut h, &mut a, "packages");
    click(&mut h, &mut a, 220., 381.);
    assert_eq!(a.entries[0][a.detail.unwrap()].name, "linux");
    click(&mut h, &mut a, 125., 260.);
    assert!(a.updates_only);
    click(&mut h, &mut a, 125., 260.);
    assert!(!a.updates_only);
    click(&mut h, &mut a, 900., 136.);
    assert!(a.orphans);
    click(&mut h, &mut a, 546., 136.);
    h.step(&mut a, 0.05, &[Event::Text("lib".into())]);
    assert_eq!(a.query, "lib");
    click(&mut h, &mut a, 484., 50.);
    assert!(!a.orphans && a.query.is_empty());
    assert_eq!(a.tab, 2);
    capture(&mut h, &mut a, "caches");
    click(&mut h, &mut a, 560., 50.);
    assert_eq!(a.tab, 3);
    capture(&mut h, &mut a, "data");
    click(&mut h, &mut a, 335., 258.);
    assert!(a.resources_only);
    capture(&mut h, &mut a, "resources");
    for (i, name) in ["files", "activity", "rules"].into_iter().enumerate() {
        click(&mut h, &mut a, 637. + 77. * i as f32, 52.);
        assert_eq!(a.tab, i + 4);
        capture(&mut h, &mut a, name);
        if i == 0 {
            for (j, sub) in ["copies", "photos", "trash"].iter().enumerate() {
                click(&mut h, &mut a, 820. + 92. * j as f32, 137.);
                assert_eq!(a.files.selected_page(), j + 1);
                capture(&mut h, &mut a, sub);
                if j == 2 {
                    click(&mut h, &mut a, 226., 389.);
                    assert_eq!(a.files.demo_state(), (1, None, 1));
                    capture(&mut h, &mut a, "selected");
                    click(&mut h, &mut a, 155., 464.);
                    capture(&mut h, &mut a, "restore");
                    assert_eq!(a.files.demo_state(), (1, Some(false), 1));
                    click(&mut h, &mut a, 124., 661.);
                    assert_eq!(a.files.demo_state(), (1, None, 1));
                    click(&mut h, &mut a, 158., 495.);
                    capture(&mut h, &mut a, "purge");
                    assert_eq!(a.files.demo_state(), (1, Some(true), 1));
                    click(&mut h, &mut a, 254., 665.);
                    assert_eq!(a.files.demo_state(), (1, Some(true), 1));
                    click(&mut h, &mut a, 125., 665.);
                    assert_eq!(a.files.demo_state(), (1, None, 1));
                    click(&mut h, &mut a, 155., 456.);
                    click(&mut h, &mut a, 245., 661.);
                    assert_eq!(a.files.demo_state(), (0, None, 0));
                }
            }
        }
    }
    // Appearance now lives under Settings. The old header slots are inert.
    click(&mut h, &mut a, 930., 52.);
    click(&mut h, &mut a, 1008., 52.);
    assert!(!a.solid && !a.reduced);
    click(&mut h, &mut a, 170., 242.);
    click(&mut h, &mut a, 329., 242.);
    assert!(a.solid && a.reduced);
    capture(&mut h, &mut a, "solid");
}

#[test]
#[ignore = "reads the current machine, without changing settings"]
fn live_inventory() {
    let s = data::scan(false).unwrap();
    assert!(!s.packages.packages.is_empty());
    let groups = review::index(&s);
    assert_eq!(s.packages.packages.len(), groups[0].len());
    println!(
        "{} packages, {} cache locations, {} app data candidates, {} warnings",
        groups[0].len(),
        groups[1].len(),
        groups[2].len(),
        s.warnings.len()
    );
}

#[test]
#[ignore = "records a synthetic walkthrough using Vulkan and ffmpeg"]
fn record_demo() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut a = Aurora::new(true);
    let mut h = Headless::new(1120, 760, 1.).unwrap();
    a.setup(&mut h.ctx);
    h.settle(&mut a, 0.6);
    let mut movie = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-video_size",
            "1120x760",
            "-framerate",
            "30",
            "-i",
            "pipe:0",
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "17",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
            "target/checkup.mp4",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = movie.stdin.take().unwrap();
    for frame in 0..390 {
        let input = match frame {
            22 => vec![Event::PointerMoved(vec2(151., 385.))],
            101 => vec![Event::PointerMoved(vec2(204., 586.))],
            123 => vec![Event::PointerMoved(vec2(220., 381.))],
            145 => vec![Event::PointerMoved(vec2(901., 136.))],
            182 => vec![Event::PointerMoved(vec2(484., 51.))],
            224 => vec![Event::PointerMoved(vec2(637., 51.))],
            263 => vec![Event::PointerMoved(vec2(912., 137.))],
            303 => vec![Event::PointerMoved(vec2(714., 51.))],
            344 => vec![Event::PointerMoved(vec2(330., 51.))],
            27 | 113 | 127 | 152 | 187 | 230 | 267 | 308 | 349 => vec![Event::PointerDown],
            31 | 117 | 131 | 157 | 192 | 234 | 271 | 312 | 353 => vec![Event::PointerUp],
            _ => vec![],
        };
        h.step(&mut a, 1. / 30., &input);
        if frame == 130 {
            assert_eq!(a.tab, 1);
        }
        if frame == 142 {
            assert_eq!(a.entries[0][a.detail.unwrap()].name, "linux");
        }
        if frame == 168 {
            assert!(a.orphans);
        }
        if frame == 206 {
            assert_eq!(a.tab, 2);
        }
        pipe.write_all(&h.pixels()).unwrap();
    }
    drop(pipe);
    assert!(movie.wait().unwrap().success());
    assert_eq!(a.tab, 0);
}

#[test]
#[ignore = "requires Vulkan"]
fn files_header_at_minimum_size() {
    let mut a = Aurora::new(true);
    a.tab = 4;
    let mut h = Headless::new(920, 680, 1.).unwrap();
    a.setup(&mut h.ctx);
    h.settle(&mut a, 0.6);
    for page in [3, 1, 2, 0] {
        let x = 541. + 92. * page as f32;
        click(&mut h, &mut a, x, 137.);
        assert_eq!(a.files.selected_page(), page);
        // The gap below the rightmost tab must not activate Trash.
        click(&mut h, &mut a, 817., 163.);
        assert_eq!(a.files.selected_page(), page);
    }
}

#[test]
#[ignore = "requires Vulkan"]
fn package_selection_motion() {
    let mut a = Aurora::new(true);
    a.tab = 1;
    let scan = data::scan(true).unwrap();
    a.entries = review::index(&scan);
    a.scan = Some(scan);
    let mut h = Headless::new(1120, 760, 1.).unwrap();
    a.setup(&mut h.ctx);
    h.settle(&mut a, 0.6);
    // Compare only the left hand highlight, independent of the pointer,
    // detail text, animations elsewhere in the window or the background.
    let marker = |h: &mut Headless| {
        let pixels = h.pixels();
        (371..389)
            .flat_map(|y| {
                let start = (y * 1120 + 86) * 4;
                pixels[start..start + 16].iter().copied()
            })
            .collect::<Vec<_>>()
    };
    click(&mut h, &mut a, 220., 381.);
    assert_eq!(a.entries[0][a.detail.unwrap()].name, "linux");
    let start = marker(&mut h);
    h.settle(&mut a, 0.6);
    assert_ne!(start, marker(&mut h), "selection should ease into place");
    a.reduced = true;
    click(&mut h, &mut a, 230., 441.);
    click(&mut h, &mut a, 220., 381.);
    let start = marker(&mut h);
    h.settle(&mut a, 0.6);
    assert_eq!(
        start,
        marker(&mut h),
        "Still mode must snap to the final state"
    );
    assert!(!a.actions.selected("linux"));
}

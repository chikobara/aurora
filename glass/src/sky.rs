//! An original procedural night sky. Bake once per device, never per frame.
use rust_glass::prelude::*;

fn hash(mut n: u32) -> f32 {
    n ^= n >> 16;
    n = n.wrapping_mul(0x7feb352d);
    n ^= n >> 15;
    n = n.wrapping_mul(0x846ca68b);
    (n ^ (n >> 16)) as f32 / u32::MAX as f32
}

fn terrain(x: f32, seed: u32) -> f32 {
    let mut total = 0.;
    let mut amplitude = 0.1;
    let mut t = x * 7.;
    for i in 0..10 {
        let n = t as u32 + seed + i * 982;
        total += amplitude * (hash(n) * (1. - t.fract()) + hash(n + 1) * t.fract() - 0.5);
        amplitude *= 0.56;
        t *= 2.1;
    }
    total
}

pub fn bake(ctx: &mut Context) -> ImageId {
    const W: u32 = 1600;
    const H: u32 = 1000;
    let mut pix = vec![0u8; (W * H * 4) as usize];
    for i in 0..W {
        let x = i as f32 / W as f32;
        let peaks: Vec<_> = (0..5)
            .map(|k| 0.62 + 0.045 * k as f32 + terrain(x, 3189 * k + 3) - 0.23 * (x - 0.60).abs())
            .collect();
        for j in 0..H {
            let y = j as f32 / H as f32;
            let seed = j * W + i;
            let noise = hash(seed);
            let mut rgb = [6., 13., 31.];
            let mut add = |c: [f32; 3], a: f32| {
                for k in 0..3 {
                    rgb[k] += c[k] * a;
                }
            };
            let glow = |d: f32| (-d * d).exp();
            add(
                [18., 56., 110.],
                glow((x - 0.6) * 2.) * glow((y - 0.54) * 3.1),
            );
            add(
                [128., 64., 89.],
                glow((x - 0.64) * 3.) * glow((y - 0.64) * 10.),
            );
            add(
                [45., 22., 110.],
                glow((x - 0.93) * 3.) * glow((y - 0.22) * 3.),
            );
            // Tilt the field lines and fold each curtain back on itself.
            let u = x + 0.24 * y + 0.12 * y * y;
            let density = 0.84
                + 0.055 * (u * 281.).sin()
                + 0.028 * (u * 512.).sin()
                + 0.08 * (u * 89.).sin()
                + hash((u * 1020.) as u32) * 0.07;
            let curve = 0.35 + 0.12 * (u * 7.9 - 3.).sin() + 0.036 * (u * 19. + 1.).cos();
            for (offset, light, alpha) in [
                (0., [8., 209., 158.], 1.),
                (-0.104, [40., 106., 217.], 0.65),
                (0.074, [0., 130., 190.], 0.46),
            ] {
                let d = y - curve - offset * (1.3 + (u * 10.).sin());
                let intensity = glow((x - 0.76) * 3.2) * alpha * density;
                add(
                    light,
                    intensity
                        * (0.78 * glow(d * if d > 0. { 38. } else { 9. }) + 0.22 * glow(d * 4.)),
                );
            }
            add(
                [36., 16., 78.],
                glow((x - 0.18) * 3.5) * glow((y - 0.8) * 4.),
            );
            if noise > 0.9989 && y < 0.58 {
                add([180., 205., 225.], hash(seed + 1) * 0.9);
            }
            for (layer, h) in peaks.iter().enumerate() {
                if y > *h {
                    let k = layer as f32;
                    let light = glow((x - 0.67) * 2.8) * (1. - k * 0.18) * glow((y - h) * 7.);
                    rgb = [7. + light * 52., 14. + light * 61., 33. + light * 100.];
                    if layer == 4 {
                        rgb = [6., 12., 26.];
                    }
                }
            }
            let at = seed as usize * 4;
            for k in 0..3 {
                pix[at + k] = (rgb[k] + noise * 3. - 1.5) as u8;
            }
            pix[at + 3] = 255;
        }
    }
    ctx.add_image(W, H, pix)
}

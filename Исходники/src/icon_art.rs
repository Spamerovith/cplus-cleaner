// Процедурная иконка «C+». Подключается и в build.rs (для .ico), и в приложение (иконка окна).

#[allow(dead_code)]
pub fn icon_rgba(size: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let s = size as f32;
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let c1 = [0x22 as f32, 0xD3 as f32, 0xEE as f32];
    let c2 = [0x8B as f32, 0x5C as f32, 0xF6 as f32];
    for y in 0..size {
        for x in 0..size {
            let mut rgb = [0f32; 3];
            let mut cov = 0f32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = (x as f32 + (sx as f32 + 0.5) / SS as f32) / s;
                    let py = (y as f32 + (sy as f32 + 0.5) / SS as f32) / s;
                    if !in_round_rect(px, py, 0.03, 0.97, 0.23) {
                        continue;
                    }
                    let t = ((px + py) * 0.5).clamp(0.0, 1.0);
                    let mut c = [
                        c1[0] + (c2[0] - c1[0]) * t,
                        c1[1] + (c2[1] - c1[1]) * t,
                        c1[2] + (c2[2] - c1[2]) * t,
                    ];
                    if is_glyph(px, py) {
                        c = [255.0, 255.0, 255.0];
                    }
                    rgb[0] += c[0];
                    rgb[1] += c[1];
                    rgb[2] += c[2];
                    cov += 1.0;
                }
            }
            let i = ((y * size + x) * 4) as usize;
            if cov > 0.0 {
                buf[i] = (rgb[0] / cov) as u8;
                buf[i + 1] = (rgb[1] / cov) as u8;
                buf[i + 2] = (rgb[2] / cov) as u8;
                buf[i + 3] = (cov / (SS * SS) as f32 * 255.0) as u8;
            }
        }
    }
    buf
}

fn in_round_rect(px: f32, py: f32, lo: f32, hi: f32, r: f32) -> bool {
    if px < lo || px > hi || py < lo || py > hi {
        return false;
    }
    let cx = px.clamp(lo + r, hi - r);
    let cy = py.clamp(lo + r, hi - r);
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= r * r
}

fn is_glyph(px: f32, py: f32) -> bool {
    // «C»: кольцо с разрывом справа
    let (cx, cy, r, w) = (0.42, 0.5, 0.235, 0.072);
    let dx = px - cx;
    let dy = py - cy;
    let d = (dx * dx + dy * dy).sqrt();
    let ang = dy.atan2(dx).abs();
    let gap = 0.78;
    if (d - r).abs() < w && ang > gap {
        return true;
    }
    // скруглённые концы кольца
    for sgn in [-1.0f32, 1.0] {
        let ex = cx + r * gap.cos();
        let ey = cy + sgn * r * gap.sin();
        if (px - ex).powi(2) + (py - ey).powi(2) < w * w {
            return true;
        }
    }
    // «+»
    let (pxc, pyc, len, th) = (0.735, 0.5, 0.105, 0.042);
    ((px - pxc).abs() < len && (py - pyc).abs() < th) || ((px - pxc).abs() < th && (py - pyc).abs() < len)
}

use crate::canvas::CanvasBuffer;
use std::fmt::Write;

/// Exports `canvas` as a crisp pixel-art SVG using horizontal run-length merging.
pub fn export_svg(canvas: &CanvasBuffer, scale: u32) -> String {
    let scale = scale.max(1);
    let w = canvas.width();
    let h = canvas.height();
    // Grow as needed: a large mostly empty frame must not reserve memory for every pixel.
    let mut svg = String::with_capacity(256);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}\" height=\"{}\" shape-rendering=\"crispEdges\">",
        w,
        h,
        w * scale,
        h * scale
    );

    for y in 0..h {
        let mut x = 0u32;
        while x < w {
            let px = canvas.get_pixel(x as i32, y as i32);
            if px.a == 0 {
                x += 1;
                continue;
            }
            let mut run = 1u32;
            while x + run < w && canvas.get_pixel((x + run) as i32, y as i32) == px {
                run += 1;
            }
            let hex = px.to_hex(false);
            if px.a == 255 {
                let _ = writeln!(
                    svg,
                    "  <rect x=\"{x}\" y=\"{y}\" width=\"{run}\" height=\"1\" fill=\"{hex}\"/>"
                );
            } else {
                let op = (px.a as f32 / 255.0 * 1000.0).round() / 1000.0;
                let _ = writeln!(
                    svg,
                    "  <rect x=\"{x}\" y=\"{y}\" width=\"{run}\" height=\"1\" fill=\"{hex}\" fill-opacity=\"{op}\"/>"
                );
            }
            x += run;
        }
    }
    svg.push_str("</svg>\n");
    svg.shrink_to_fit();
    svg
}

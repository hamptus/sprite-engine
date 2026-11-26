use crate::canvas::CanvasBuffer;
use std::fmt::Write;

/// Exports `canvas` as a crisp pixel-art SVG using horizontal run-length merging. The text is
/// measured first and allocated once at its exact size, so a large SVG never holds a doubled
/// buffer (in WebAssembly, memory once grown is never returned). [`SvgPieces`] makes the same
/// text in bounded pieces instead.
pub fn export_svg(canvas: &CanvasBuffer, scale: u32) -> String {
    let mut svg = String::with_capacity(svg_len(canvas, scale));
    write_header(canvas, scale, &mut svg);
    for y in 0..canvas.height() {
        write_row(canvas, y, &mut svg);
    }
    write_footer(&mut svg);
    svg
}

/// The length in bytes of `export_svg(canvas, scale)`, computed without building it.
pub fn svg_len(canvas: &CanvasBuffer, scale: u32) -> usize {
    let mut counter = ByteCounter(0);
    write_header(canvas, scale, &mut counter);
    for y in 0..canvas.height() {
        write_row(canvas, y, &mut counter);
    }
    write_footer(&mut counter);
    counter.0
}

/// The text of `export_svg`, made a few rows at a time so a large SVG is never held whole.
pub struct SvgPieces {
    canvas: CanvasBuffer,
    scale: u32,
    /// The next row to write; `None` before the header.
    next_row: Option<u32>,
    done: bool,
}

impl SvgPieces {
    pub fn new(canvas: CanvasBuffer, scale: u32) -> Self {
        Self { canvas, scale, next_row: None, done: false }
    }

    /// The total length of every piece, as `svg_len`.
    pub fn len(&self) -> usize {
        svg_len(&self.canvas, self.scale)
    }

    /// True when the SVG is empty, which never happens: it always has its header and footer.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The next piece: whole rows until it reaches about `target` bytes (one row can be longer),
    /// or `None` once everything has been returned. Joined, the pieces equal `export_svg`.
    pub fn next_piece(&mut self, target: usize) -> Option<String> {
        if self.done {
            return None;
        }
        let mut piece = String::with_capacity(target.min(1 << 20) + 4096);
        let mut y = match self.next_row {
            Some(y) => y,
            None => {
                write_header(&self.canvas, self.scale, &mut piece);
                0
            }
        };
        while y < self.canvas.height() && piece.len() < target {
            write_row(&self.canvas, y, &mut piece);
            y += 1;
        }
        self.next_row = Some(y);
        if y >= self.canvas.height() && piece.len() < target {
            write_footer(&mut piece);
            self.done = true;
        }
        Some(piece)
    }
}

/// Counts the bytes written to it.
struct ByteCounter(usize);

impl Write for ByteCounter {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0 += s.len();
        Ok(())
    }
}

fn write_header<W: Write>(canvas: &CanvasBuffer, scale: u32, svg: &mut W) {
    let scale = scale.max(1);
    let (w, h) = (canvas.width(), canvas.height());
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}\" height=\"{}\" shape-rendering=\"crispEdges\">",
        w,
        h,
        w * scale,
        h * scale
    );
}

fn write_footer<W: Write>(svg: &mut W) {
    let _ = svg.write_str("</svg>\n");
}

/// One rectangle per run of same-colored, non-transparent pixels in row `y`.
fn write_row<W: Write>(canvas: &CanvasBuffer, y: u32, svg: &mut W) {
    let w = canvas.width();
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
            let _ = writeln!(svg, "  <rect x=\"{x}\" y=\"{y}\" width=\"{run}\" height=\"1\" fill=\"{hex}\"/>");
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

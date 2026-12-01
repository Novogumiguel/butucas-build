//! Shapes for the button prompts, made here in the title's shape space: a
//! box of -32768..32768 on each axis, y down. Nothing is copied from the
//! title or from anyone: discs, rings, bars and a dot font, put together
//! as triangles with a fringe of alpha that smooths their edges as the
//! title's meshes have.

/// Half the box.
pub(crate) const BOX: f32 = 32768.0;

pub(crate) type P = (f32, f32);

/// One vertex of a made shape: position, and whether it is inside (opaque)
/// or on the fringe (no alpha).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct V {
    pub x: f32,
    pub y: f32,
    pub inside: bool,
}

/// A made shape of one colour.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shape {
    pub verts: Vec<V>,
    pub tris: Vec<[u32; 3]>,
    /// How wide the fringe is, in shape units (a pixel is `px` of them).
    pub fringe: f32,
}

impl Shape {
    /// An empty shape whose edges fade over three quarters of a pixel of
    /// `px` shape units.
    pub fn new(px: f32) -> Shape {
        Shape { verts: Vec::new(), tris: Vec::new(), fringe: 0.75 * px.max(1.0) }
    }

    fn push(&mut self, x: f32, y: f32, inside: bool) -> u32 {
        self.verts.push(V { x, y, inside });
        (self.verts.len() - 1) as u32
    }

    /// The points of a closed loop, with the fringe's points beside them,
    /// `outward` along the loop's normals (from `centre`) or the other way.
    /// Returns the indices of the points and of the fringe's.
    fn loop_points(&mut self, points: &[P], centre: P, outward: bool) -> (Vec<u32>, Vec<u32>) {
        let sign = if outward { 1.0 } else { -1.0 };
        let inner: Vec<u32> = points.iter().map(|p| self.push(p.0, p.1, true)).collect();
        let fringe = self.fringe;
        let edge: Vec<u32> = points
            .iter()
            .map(|p| {
                let (dx, dy) = (p.0 - centre.0, p.1 - centre.1);
                let n = (dx * dx + dy * dy).sqrt().max(1e-3);
                self.push(p.0 + sign * fringe * dx / n, p.1 + sign * fringe * dy / n, false)
            })
            .collect();
        (inner, edge)
    }

    /// A convex polygon, filled, with its fringe outside it.
    pub fn fill(&mut self, points: &[P]) {
        let n = points.len() as u32;
        if n < 3 {
            return;
        }
        let c = centroid(points);
        let (inner, edge) = self.loop_points(points, c, true);
        for i in 1..n - 1 {
            self.tris.push([inner[0], inner[i as usize], inner[i as usize + 1]]);
        }
        self.band(&inner, &edge);
    }

    /// The band between two closed loops of as many points each, the
    /// `outer` one around the `inner` one; both edges fade.
    pub fn ring(&mut self, outer: &[P], inner: &[P]) {
        let n = outer.len();
        if n < 3 || inner.len() != n {
            return;
        }
        let c = centroid(outer);
        let (o, oe) = self.loop_points(outer, c, true);
        let (i, ie) = self.loop_points(inner, c, false);
        self.band(&o, &i);
        self.band(&o, &oe);
        self.band(&i, &ie);
    }

    /// Two triangles for each side between two loops of equal length.
    fn band(&mut self, a: &[u32], b: &[u32]) {
        let n = a.len();
        for k in 0..n {
            let l = (k + 1) % n;
            self.tris.push([a[k], b[k], b[l]]);
            self.tris.push([a[k], b[l], a[l]]);
        }
    }

    /// A bar of width `w` from `a` to `b`.
    pub fn bar(&mut self, a: P, b: P, w: f32) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (nx, ny) = (-dy / n * w / 2.0, dx / n * w / 2.0);
        self.fill(&[(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]);
    }

    /// An axis-aligned rectangle.
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.fill(&[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    }

    /// The shape's bounds: x0, y0, x1, y1.
    #[cfg(test)]
    pub fn bounds(&self) -> Option<[f32; 4]> {
        let first = self.verts.first()?;
        let mut b = [first.x, first.y, first.x, first.y];
        for v in &self.verts {
            b = [b[0].min(v.x), b[1].min(v.y), b[2].max(v.x), b[3].max(v.y)];
        }
        Some(b)
    }
}

fn centroid(points: &[P]) -> P {
    let n = points.len() as f32;
    (points.iter().map(|p| p.0).sum::<f32>() / n, points.iter().map(|p| p.1).sum::<f32>() / n)
}

/// `n` points of a circle (or an ellipse), the first at angle `start` (radians, y down).
pub(crate) fn circle(c: P, rx: f32, ry: f32, n: usize, start: f32) -> Vec<P> {
    (0..n)
        .map(|i| {
            let a = start + std::f32::consts::TAU * i as f32 / n as f32;
            (c.0 + rx * a.cos(), c.1 + ry * a.sin())
        })
        .collect()
}

/// A rounded rectangle of half sizes `hw`, `hh`: `per` points to a corner.
pub(crate) fn rounded_rect(c: P, hw: f32, hh: f32, radius: f32, per: usize) -> Vec<P> {
    let r = radius.min(hw).min(hh);
    let mut out = Vec::with_capacity(per * 4);
    // Corners clockwise on screen from the top right, each a quarter turn.
    let corners = [(1.0, -1.0, -90.0_f32), (1.0, 1.0, 0.0), (-1.0, 1.0, 90.0), (-1.0, -1.0, 180.0)];
    for (sx, sy, from) in corners {
        let cc = (c.0 + sx * (hw - r), c.1 + sy * (hh - r));
        for k in 0..per {
            let a = (from + 90.0 * k as f32 / (per - 1).max(1) as f32).to_radians();
            out.push((cc.0 + r * a.cos(), cc.1 + r * a.sin()));
        }
    }
    out
}

/// The same loop, `d` smaller all round (`d` may be negative).
fn inset(points: &[P], d: f32) -> Vec<P> {
    let c = centroid(points);
    points
        .iter()
        .map(|p| {
            let (dx, dy) = (p.0 - c.0, p.1 - c.1);
            let n = (dx * dx + dy * dy).sqrt().max(1e-3);
            (p.0 - d * dx / n, p.1 - d * dy / n)
        })
        .collect()
}

/// The four PlayStation face buttons' symbols, by the console pad button
/// they stand where: cross for A, circle for B, square for X, triangle for Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Symbol {
    Cross,
    Circle,
    Square,
    Triangle,
}

/// A symbol in the middle of the box (`px`: shape units to a pixel).
pub(crate) fn symbol(s: Symbol, px: f32) -> Shape {
    let mut shape = Shape::new(px);
    let stroke = 5200.0;
    match s {
        Symbol::Cross => {
            let h = 12500.0;
            shape.bar((-h, -h), (h, h), stroke);
            shape.bar((-h, h), (h, -h), stroke);
        }
        Symbol::Circle => {
            let outer = circle((0.0, 0.0), 14500.0, 14500.0, 40, 0.0);
            shape.ring(&outer, &inset(&outer, stroke));
        }
        Symbol::Square => {
            let h = 12500.0;
            let outer = [(-h, -h), (h, -h), (h, h), (-h, h)];
            shape.ring(&outer, &inset(&outer, stroke * 1.2));
        }
        Symbol::Triangle => {
            // Apex up (y down): the points of a circle a third of a turn apart.
            let r = 16500.0;
            let outer = circle((0.0, 2000.0), r, r, 3, -std::f32::consts::FRAC_PI_2);
            shape.ring(&outer, &inset(&outer, stroke * 2.0));
        }
    }
    shape
}

/// Seven rows of five dots, the leftmost the highest bit.
#[rustfmt::skip]
const fn glyph(c: u8) -> [u8; 7] {
    match c {
        b'0' => [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110],
        b'1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        b'3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        b'4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        b'5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        b'6' => [0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110],
        b'7' => [0b11111, 0b00001, 0b00010, 0b00010, 0b00100, 0b00100, 0b00100],
        b'8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        b'9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100],
        b'A' => [0b00100, 0b01010, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001],
        b'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        b'C' => [0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111],
        b'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        b'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        b'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        b'G' => [0b01111, 0b10000, 0b10000, 0b10011, 0b10001, 0b10001, 0b01111],
        b'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        b'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        b'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        b'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        b'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        b'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        b'N' => [0b10001, 0b11001, 0b11001, 0b10101, 0b10011, 0b10011, 0b10001],
        b'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        b'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        b'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        b'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        b'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        b'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        b'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        b'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        b'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        b'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        b'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        b'.' => [0, 0, 0, 0, 0, 0b01100, 0b01100],
        b'/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        b'-' => [0, 0, 0, 0b11111, 0, 0, 0],
        b' ' => [0; 7],
        _ => [0b11111, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11111],
    }
}

/// Text as dots (runs of lit dots in a row are one rectangle), centred on
/// the origin in a box `width` by `height` at most, the dots square.
pub(crate) fn text(label: &str, width: f32, height: f32, px: f32) -> Shape {
    let mut shape = Shape::new(px);
    let chars = label.to_ascii_uppercase().into_bytes();
    if chars.is_empty() {
        return shape;
    }
    // The columns the ink covers (letters differ in width), to centre it.
    let lit = |c: usize, dx: usize, row: usize| dx < 5 && glyph(chars[c])[row] & (0b10000 >> dx) != 0;
    let ink: Vec<usize> = (0..chars.len() * 6)
        .filter(|&col| (0..7).any(|row| lit(col / 6, col % 6, row)))
        .collect();
    let (Some(&first), Some(&last)) = (ink.first(), ink.last()) else {
        return shape;
    };
    let columns = (last - first + 1) as f32;
    let dot = (width / columns).min(height / 7.0);
    let (left, top) = (-((first + last + 1) as f32) * dot / 2.0, -7.0 * dot / 2.0);
    for row in 0..7 {
        let mut run: Option<usize> = None;
        let cells = chars.len() * 6;
        for col in 0..=cells {
            let on = col < cells && lit(col / 6, col % 6, row);
            match (on, run) {
                (true, None) => run = Some(col),
                (false, Some(from)) => {
                    shape.rect(
                        left + from as f32 * dot,
                        top + row as f32 * dot,
                        left + col as f32 * dot,
                        top + (row + 1) as f32 * dot,
                    );
                    run = None;
                }
                _ => {}
            }
        }
    }
    shape
}

/// What a key cap is made of: the cap's fill (white), the rim around it
/// (the title's rings are drawn in the dark colour) and the label (dark).
pub(crate) struct Cap {
    pub fill: Shape,
    pub rim: Shape,
    pub label: Shape,
}

/// A key cap for `label`, as tall as the title's button disc and as wide as
/// the label wants (up to two and a half times).
pub(crate) fn key_cap(label: &str, px: f32) -> Cap {
    let n = label.chars().count().max(1) as f32;
    let aspect = (0.5 + 0.3 * n).clamp(1.0, 2.5);
    let (hh, hw) = (BOX - 1500.0, (BOX - 1500.0) * aspect);
    let outline = rounded_rect((0.0, 0.0), hw, hh, hh * 0.38, 6);
    let mut fill = Shape::new(px);
    // A convex loop: filled as a fan.
    fill.fill(&outline);
    let mut rim = Shape::new(px);
    rim.ring(&outline, &inset(&outline, hh * 0.09));
    let label = text(label, hw * 2.0 * 0.78, hh * 2.0 * 0.5, px);
    Cap { fill, rim, label }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(s: &Shape) {
        assert!(!s.tris.is_empty());
        for t in &s.tris {
            assert!(t.iter().all(|&i| (i as usize) < s.verts.len()));
        }
        assert!(s.verts.iter().all(|v| v.x.is_finite() && v.y.is_finite()));
    }

    fn area(s: &Shape) -> f32 {
        s.tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| s.verts[i as usize]);
                ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() / 2.0
            })
            .sum()
    }

    /// Writes the made shapes as triangles, one line each (`<label> x y x y
    /// x y ...`), to `VICTORY_SHAPES_OUT`, to be drawn by a script:
    /// `cargo test -p victory-gpu --lib dump_made_shapes -- --ignored`.
    #[test]
    #[ignore = "writes a file for a script"]
    fn dump_made_shapes() {
        use std::fmt::Write as _;
        let mut out = String::new();
        let mut put = |label: &str, shape: &Shape| {
            for t in &shape.tris {
                let _ = write!(out, "{label}");
                for &i in t {
                    let v = shape.verts[i as usize];
                    let _ = write!(out, " {} {}", v.x, v.y);
                }
                out.push('\n');
            }
        };
        for (name, s) in [("cross", Symbol::Cross), ("circle", Symbol::Circle), ("square", Symbol::Square), ("triangle", Symbol::Triangle)] {
            put(name, &symbol(s, 1400.0));
        }
        for label in ["L1", "R1", "L2", "R2", "L3", "R3"] {
            put(label, &text(label, 40000.0, 20000.0, 1400.0));
        }
        for label in ["E", "SPACE", "ENTER", "SHIFT", "Q"] {
            let cap = key_cap(label, 1400.0);
            put(&format!("cap-{label}-fill"), &cap.fill);
            put(&format!("cap-{label}-rim"), &cap.rim);
            put(&format!("cap-{label}-label"), &cap.label);
        }
        std::fs::write(std::env::var("VICTORY_SHAPES_OUT").unwrap(), out).unwrap();
    }

    #[test]
    fn every_symbol_is_a_shape_inside_the_box() {
        for s in [Symbol::Cross, Symbol::Circle, Symbol::Square, Symbol::Triangle] {
            let shape = symbol(s, 1400.0);
            valid(&shape);
            let b = shape.bounds().unwrap();
            assert!(b.iter().all(|v| v.abs() < BOX), "{s:?} {b:?}");
        }
    }

    #[test]
    fn the_four_symbols_differ() {
        let areas: Vec<f32> = [Symbol::Cross, Symbol::Circle, Symbol::Square, Symbol::Triangle]
            .iter()
            .map(|&s| area(&symbol(s, 1400.0)))
            .collect();
        for i in 0..4 {
            for j in i + 1..4 {
                assert!((areas[i] - areas[j]).abs() > 1.0e6, "{areas:?}");
            }
        }
    }

    #[test]
    fn a_circle_symbol_is_a_hollow_ring() {
        let ring = symbol(Symbol::Circle, 1400.0);
        let inside = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| ring.verts[i as usize]);
            let side = |p: V, q: V| (q.x - p.x) * (0.0 - p.y) - (q.y - p.y) * (0.0 - p.x);
            let (s1, s2, s3) = (side(a, b), side(b, c), side(c, a));
            (s1 >= 0.0 && s2 >= 0.0 && s3 >= 0.0) || (s1 <= 0.0 && s2 <= 0.0 && s3 <= 0.0)
        };
        assert!(!ring.tris.iter().any(inside), "the middle is covered");
        assert!(area(&ring) > 1.0e8);
    }

    #[test]
    fn text_is_centred_and_fits() {
        for label in ["E", "SPACE", "L1", "WASD"] {
            let shape = text(label, 40000.0, 20000.0, 1400.0);
            valid(&shape);
            let [x0, y0, x1, y1] = shape.bounds().unwrap();
            assert!(x1 - x0 <= 40000.0 + 2.0 * shape.fringe, "{label}");
            assert!(y1 - y0 <= 20000.0 + 2.0 * shape.fringe, "{label}");
            assert!(((x0 + x1) / 2.0).abs() < 200.0 + shape.fringe, "{label}");
        }
    }

    #[test]
    fn a_longer_label_makes_a_wider_cap() {
        let width = |l: &str| {
            let b = key_cap(l, 1400.0).fill.bounds().unwrap();
            b[2] - b[0]
        };
        assert!(width("E") < width("SPACE"));
        assert!(width("SPACE") <= width("BACKSPACE"));
        let cap = key_cap("E", 1400.0);
        valid(&cap.fill);
        valid(&cap.rim);
        valid(&cap.label);
    }
}

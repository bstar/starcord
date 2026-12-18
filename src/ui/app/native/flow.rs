//! Cells into proportional text.
//!
//! The widgets measure and wrap in cells, and a cell is a fixed width. A
//! proportional face is not, so a row of cells cannot be copied across glyph
//! for glyph: a column of `i`s and a column of `W`s are the same number of
//! cells and nothing like the same number of pixels. What a row of cells does
//! say reliably is *which runs of text belong together* and *where each run
//! starts*, and that is what this keeps:
//!
//! - text separated by two or more blank cells is two runs, each anchored at
//!   the pixel its first cell would have had;
//! - inside a run the glyphs are set at their own widths, one styled piece
//!   after another;
//! - a run that ends on the last column is anchored by its right edge instead,
//!   which is what a clock at the end of a status line is;
//! - a row that still does not fit is set a size smaller rather than cut.
//!
//! Code keeps its cells. A monospaced block set proportionally stops being
//! aligned, and alignment is the reason it was in a block.
//!
//! Every piece records the columns it stands for and the pixels it got, so a
//! pointer is turned back into the cell the widget would have been clicked
//! in. The widgets' own hit testing is the only hit testing there is.

use starcore::native_surface::{PixelRect as R, Primitive, Surface};
use starcore::ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
};
use starcore::terminal_graphics::text::ui_sans_width;

/// Primitives a surface is allowed, with room left for the chrome around the
/// text. Past this a row is dropped rather than the whole surface refused.
const BUDGET: usize = 3900;
/// The smallest a crowded row is set.
const SMALLEST: u16 = 9;
/// Pixels kept between two runs that would otherwise touch.
const APART: u16 = 6;

pub struct Opts<'a> {
    /// Width of a cell, in pixels.
    pub cw: u16,
    /// Height of a row, in pixels.
    pub row: u16,
    /// Size of the proportional text.
    pub size: u16,
    /// Backgrounds that are the panel itself and are not painted.
    pub ground: &'a [Color],
    /// Backgrounds whose text keeps its cells.
    pub code: &'a [Color],
    /// Cells a picture owns. Whatever the widget drew there is left out.
    pub skip: &'a [Rect],
    /// The text caret, as a cell.
    pub caret: Option<(u16, u16)>,
    /// Text that reaches the last column was put there to end there: a
    /// time, a count. Not so in a dialogue, where a long line just is long.
    pub ends: bool,
    /// Colours for a cell that names none.
    pub ink: &'a str,
    pub accent: &'a str,
}

/// The columns a piece stood for and the pixels it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub c0: u16,
    pub c1: u16,
    pub x0: u16,
    pub x1: u16,
}

/// Where a region of cells went, so a pointer can be sent back to them.
#[derive(Debug, Clone, Default)]
pub struct Map {
    /// Top left of the region, in the pixels the pointer is reported in.
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub area: Rect,
    pub cw: u16,
    pub row: u16,
    pub rows: Vec<Vec<Run>>,
}

impl Map {
    pub fn height(&self) -> u16 {
        self.area.height.saturating_mul(self.row)
    }

    pub fn contains(&self, px: u16, py: u16) -> bool {
        px >= self.x
            && py >= self.y
            && px < self.x.saturating_add(self.width)
            && py < self.y.saturating_add(self.height())
    }

    /// The cell under a pixel, held inside the region.
    pub fn cell(&self, px: u16, py: u16) -> (u16, u16) {
        if self.area.width == 0 || self.area.height == 0 || self.cw == 0 || self.row == 0 {
            return (self.area.x, self.area.y);
        }
        let x = px.saturating_sub(self.x);
        let line = (py.saturating_sub(self.y) / self.row).min(self.area.height - 1);
        let last = self.area.width - 1;
        let runs = self
            .rows
            .get(usize::from(line))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let column = match runs.iter().find(|r| x >= r.x0 && x < r.x1) {
            Some(run) => {
                let span = u32::from(run.c1 - run.c0);
                let into = u32::from(x - run.x0) * span / u32::from((run.x1 - run.x0).max(1));
                run.c0 + (into as u16).min(run.c1 - run.c0 - 1)
            }
            None => {
                // Not on any text. The cell it would have been in, unless
                // that cell's text was set somewhere else: then the blank
                // beside it, on the side the pointer is.
                let plain = (x / self.cw).min(last);
                match runs.iter().find(|r| plain >= r.c0 && plain < r.c1) {
                    Some(run) if x < run.x0 => run.c0.saturating_sub(1),
                    Some(run) => run.c1.min(last),
                    None => plain,
                }
            }
        };
        (self.area.x + column.min(last), self.area.y + line)
    }
}

pub fn hex(color: Color, fallback: &str) -> String {
    match color {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => fallback.to_string(),
    }
}

#[derive(Clone, PartialEq)]
struct Look {
    fg: String,
    bg: Option<String>,
    bold: bool,
    under: bool,
    struck: bool,
    code: bool,
}

struct Piece {
    c0: u16,
    c1: u16,
    text: String,
    look: Look,
    caret: bool,
}

struct Segment {
    pieces: Vec<Piece>,
}

/// How a cell that is a line or a block rather than a letter is drawn.
enum Mark {
    /// A rule down the cell: `left` hugs the left edge, otherwise centred.
    Down {
        left: bool,
    },
    Across,
    Full,
    Upper,
    Lower,
    LeftHalf,
    RightHalf,
}

fn mark(symbol: &str) -> Option<Mark> {
    let mut chars = symbol.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(match c {
        '\u{2502}' | '\u{2503}' | '\u{254e}' | '\u{2506}' | '\u{250a}' | '\u{2551}' => {
            Mark::Down { left: false }
        }
        '\u{258f}' | '\u{258e}' | '\u{258d}' | '\u{2595}' => Mark::Down { left: true },
        '\u{2500}' | '\u{2501}' | '\u{254c}' | '\u{2504}' | '\u{2508}' | '\u{2550}' => Mark::Across,
        '\u{2588}' | '\u{2589}' | '\u{258a}' => Mark::Full,
        '\u{2580}' => Mark::Upper,
        '\u{2584}' => Mark::Lower,
        '\u{258c}' | '\u{258b}' => Mark::LeftHalf,
        '\u{2590}' => Mark::RightHalf,
        _ => return None,
    })
}

/// Set a region of cells on a surface, with its top left at `(ox, oy)` and
/// `width` pixels to set it in. `at` is where `(ox, oy)` is in the pixels the
/// pointer is reported in.
pub fn flow(
    surface: &mut Surface,
    (ox, oy): (u16, u16),
    width: u16,
    at: (u16, u16),
    buffer: &Buffer,
    area: Rect,
    opts: &Opts<'_>,
) -> Map {
    let area = area.intersection(buffer.area);
    let mut map = Map {
        x: at.0,
        y: at.1,
        width,
        area,
        cw: opts.cw,
        row: opts.row,
        rows: Vec::with_capacity(usize::from(area.height)),
    };
    for line in 0..area.height {
        let y = oy + line * opts.row;
        let runs = if area.width > 0
            && u32::from(y) + u32::from(opts.row) <= u32::from(surface.height)
            && surface.nodes.len() < BUDGET
        {
            row(surface, (ox, y), width, buffer, area, area.y + line, opts)
        } else {
            Vec::new()
        };
        map.rows.push(runs);
    }
    map
}

fn row(
    surface: &mut Surface,
    (ox, y): (u16, u16),
    width: u16,
    buffer: &Buffer,
    area: Rect,
    line: u16,
    opts: &Opts<'_>,
) -> Vec<Run> {
    let (cw, rh) = (opts.cw, opts.row);
    let grounded = |c: Color| c == Color::Reset || opts.ground.contains(&c);
    // A row painted from end to end -- the chosen message -- is one fill, and
    // its colour is then the row's own ground.
    let first = buffer[(area.x, line)].bg;
    let last = buffer[(area.right() - 1, line)].bg;
    let tint = (first == last && !grounded(first) && !opts.code.contains(&first)).then_some(first);
    if let Some(tint) = tint {
        surface.fill(R::new(ox, y, width, rh), &hex(tint, opts.ink), 0);
    }
    let ground = |c: Color| grounded(c) || tint == Some(c);

    let mut segments: Vec<Segment> = Vec::new();
    let mut open = false;
    let mut blanks = 0u16;
    let mut x = area.x;
    while x < area.right() {
        let cell = &buffer[(x, line)];
        let symbol = cell.symbol();
        let wide = (starcore::wrap::width_of(symbol).max(1) as u16).min(area.right() - x);
        let column = x - area.x;
        let here = x;
        x += wide;
        if opts
            .skip
            .iter()
            .any(|r| here >= r.x && here < r.right() && line >= r.y && line < r.bottom())
        {
            blanks = blanks.saturating_add(wide);
            continue;
        }
        let caret = opts.caret == Some((here, line));
        let mut modifier = cell.modifier;
        if caret {
            modifier.remove(Modifier::REVERSED);
        }
        let (mut fg, mut bg) = (cell.fg, cell.bg);
        if modifier.contains(Modifier::REVERSED) {
            std::mem::swap(&mut fg, &mut bg);
        }
        let px = ox + column * cw;
        if let Some(mark) = mark(symbol) {
            let ink = hex(fg, opts.ink);
            let paper = (!ground(bg)).then(|| hex(bg, opts.ink));
            let w = (wide * cw).min(width.saturating_sub(column * cw));
            if w > 0 && surface.nodes.len() < BUDGET {
                if let (Some(paper), false) = (&paper, matches!(mark, Mark::Full)) {
                    surface.fill(R::new(px, y, w, rh), paper, 0);
                }
                match mark {
                    Mark::Down { left } => {
                        let bar = 3.min(w);
                        let at = if left { px } else { px + (w - bar) / 2 };
                        surface.fill(R::new(at, y, bar, rh), &ink, 0);
                    }
                    Mark::Across => surface.fill(R::new(px, y + rh / 2, w, 1), &ink, 0),
                    Mark::Full => surface.fill(R::new(px, y, w, rh), &ink, 0),
                    Mark::Upper => surface.fill(R::new(px, y, w, rh / 2), &ink, 0),
                    Mark::Lower => surface.fill(R::new(px, y + rh / 2, w, rh - rh / 2), &ink, 0),
                    Mark::LeftHalf => surface.fill(R::new(px, y, w / 2, rh), &ink, 0),
                    Mark::RightHalf => surface.fill(R::new(px + w / 2, y, w - w / 2, rh), &ink, 0),
                }
            }
            open = false;
            blanks = 0;
            continue;
        }
        let blank = symbol.trim().is_empty()
            && ground(bg)
            && !caret
            && !modifier.intersects(Modifier::UNDERLINED | Modifier::CROSSED_OUT);
        if blank {
            blanks = blanks.saturating_add(wide);
            continue;
        }
        let code = opts.code.contains(&bg);
        let look = Look {
            fg: hex(fg, opts.ink),
            bg: (!ground(bg)).then(|| hex(bg, opts.ink)),
            bold: modifier.contains(Modifier::BOLD),
            under: modifier.contains(Modifier::UNDERLINED),
            struck: modifier.contains(Modifier::CROSSED_OUT),
            code,
        };
        if !open || blanks >= 2 {
            segments.push(Segment { pieces: Vec::new() });
            open = true;
        } else if blanks == 1 {
            // One blank between two words is the space between them.
            let pieces = &mut segments.last_mut().expect("open segment").pieces;
            match pieces.last_mut() {
                Some(piece) if piece.look.bg.is_none() && !piece.look.code => {
                    piece.text.push(' ');
                    piece.c1 = column;
                }
                _ => pieces.push(Piece {
                    c0: column - 1,
                    c1: column,
                    text: " ".into(),
                    look: Look {
                        bg: None,
                        under: false,
                        struck: false,
                        code: false,
                        ..look.clone()
                    },
                    caret: false,
                }),
            }
        }
        blanks = 0;
        let pieces = &mut segments.last_mut().expect("open segment").pieces;
        let text = if symbol.is_empty() { " " } else { symbol };
        match pieces.last_mut() {
            Some(piece) if piece.look == look && piece.c1 == column && !caret => {
                piece.text.push_str(text);
                piece.c1 = column + wide;
            }
            _ => pieces.push(Piece {
                c0: column,
                c1: column + wide,
                text: text.to_string(),
                look,
                caret,
            }),
        }
    }

    // Measure at the asked size, and one smaller for as long as it overruns.
    let columns = area.width;
    let mut size = opts.size;
    let placed = loop {
        let placed = place(&segments, columns, width, cw, size, opts.ends);
        let over = placed.iter().flatten().any(|&(x, w)| x + w > width);
        if !over || size <= SMALLEST {
            break placed;
        }
        size -= 1;
    };

    let mut runs = Vec::new();
    for (segment, spots) in segments.iter().zip(&placed) {
        for (piece, &(px, pw)) in segment.pieces.iter().zip(spots) {
            if px >= width || surface.nodes.len() >= BUDGET {
                continue;
            }
            let pw = pw.min(width - px);
            if pw == 0 {
                continue;
            }
            let x = ox + px;
            runs.push(Run {
                c0: piece.c0,
                c1: piece.c1,
                x0: px,
                x1: px + pw,
            });
            if let Some(bg) = &piece.look.bg {
                if piece.look.code {
                    surface.fill(R::new(x, y, pw, rh), bg, 0);
                } else {
                    surface.fill(R::new(x, y + 1, pw, rh.saturating_sub(2)), bg, 4);
                }
            }
            if piece.caret {
                surface.fill(
                    R::new(x, y + 2, 2.min(pw), rh.saturating_sub(4)),
                    opts.accent,
                    0,
                );
            }
            if !piece.text.trim().is_empty() {
                let mut text = piece.text.clone();
                while text.len() > 8000 {
                    text.pop();
                }
                surface.text(
                    R::new(x, y, pw, rh),
                    text,
                    &piece.look.fg,
                    size_of(piece, size),
                    piece.look.bold,
                );
                if piece.look.code {
                    if let Some(Primitive::Text { mono, .. }) = surface.nodes.last_mut() {
                        *mono = true;
                    }
                }
            }
            if piece.look.under {
                surface.fill(R::new(x, y + rh - 3, pw, 1), &piece.look.fg, 0);
            }
            if piece.look.struck {
                surface.fill(R::new(x, y + rh / 2, pw, 1), &piece.look.fg, 0);
            }
        }
    }
    runs
}

/// Code is set to its cells, a touch under the cell height so it sits inside.
fn size_of(piece: &Piece, size: u16) -> u16 {
    if piece.look.code {
        size.saturating_sub(2).max(SMALLEST)
    } else {
        size
    }
}

fn measure(piece: &Piece, cw: u16, size: u16) -> u16 {
    if piece.look.code {
        return (piece.c1 - piece.c0) * cw;
    }
    let pad = if piece.look.bg.is_some() { 2 } else { 0 };
    ui_sans_width(&piece.text, f32::from(size), piece.look.bold).ceil() as u16 + pad
}

/// Where every piece goes: `(x, width)` in pixels from the region's left.
fn place(
    segments: &[Segment],
    columns: u16,
    width: u16,
    cw: u16,
    size: u16,
    ends: bool,
) -> Vec<Vec<(u16, u16)>> {
    let mut out = Vec::with_capacity(segments.len());
    let mut edge = 0u16;
    for (index, segment) in segments.iter().enumerate() {
        let widths: Vec<u16> = segment
            .pieces
            .iter()
            .map(|p| measure(p, cw, size))
            .collect();
        let total: u16 = widths.iter().fold(0u16, |a, w| a.saturating_add(*w));
        let (Some(first), Some(last)) = (segment.pieces.first(), segment.pieces.last()) else {
            out.push(Vec::new());
            continue;
        };
        let anchor = first.c0.saturating_mul(cw);
        // Text that ended on the last column was put there to end there.
        let ends = ends && last.c1 + 1 >= columns && first.c0 > 0 && !first.look.code;
        let mut x = if ends {
            width
                .saturating_sub((columns - last.c1) * cw)
                .saturating_sub(total)
        } else {
            anchor
        };
        if index > 0 {
            x = x.max(edge.saturating_add(APART));
        }
        let mut spots = Vec::with_capacity(widths.len());
        for (piece, w) in segment.pieces.iter().zip(widths) {
            // Code never drifts left of its own cells.
            if piece.look.code {
                x = x.max(piece.c0.saturating_mul(cw));
            }
            spots.push((x, w));
            x = x.saturating_add(w);
        }
        edge = x;
        out.push(spots);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use starcore::ratatui::style::Style;

    const GROUND: Color = Color::Rgb(10, 10, 10);
    const CODE: Color = Color::Rgb(30, 30, 30);

    fn opts<'a>(skip: &'a [Rect], caret: Option<(u16, u16)>) -> Opts<'a> {
        Opts {
            cw: 8,
            row: 20,
            size: 14,
            ground: &[GROUND],
            code: &[CODE],
            skip,
            caret,
            ends: true,
            ink: "#ffffff",
            accent: "#00ff00",
        }
    }

    fn buffer(rows: &[&str]) -> Buffer {
        let width = rows
            .iter()
            .map(|r| r.chars().count())
            .max()
            .unwrap_or(1)
            .max(1) as u16;
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, rows.len() as u16));
        buffer.set_style(buffer.area, Style::default().bg(GROUND));
        for (y, text) in rows.iter().enumerate() {
            buffer.set_string(0, y as u16, text, Style::default().bg(GROUND));
        }
        buffer
    }

    fn set(buffer: &Buffer, opts: &Opts<'_>) -> (Surface, Map) {
        let width = buffer.area.width * 8;
        let mut surface =
            Surface::new(width, buffer.area.height * 20, "#0a0a0a".into()).with_ui_sans();
        let map = flow(
            &mut surface,
            (0, 0),
            width,
            (0, 0),
            buffer,
            buffer.area,
            opts,
        );
        surface.validate().expect("a surface CORE accepts");
        (surface, map)
    }

    fn texts(surface: &Surface) -> Vec<(u16, String)> {
        surface
            .nodes
            .iter()
            .filter_map(|n| match n {
                Primitive::Text { rect, text, .. } => Some((rect.x, text.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn words_one_blank_apart_are_one_run_and_two_apart_are_two() {
        let (surface, _) = set(&buffer(&["  hello there    09:20   "]), &opts(&[], None));
        let texts = texts(&surface);
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert_eq!(texts[0], (16, "hello there".into()));
        assert_eq!(texts[1].1, "09:20");
        assert_eq!(
            texts[1].0,
            17 * 8,
            "the second run starts on its own column"
        );
    }

    #[test]
    fn text_ending_on_the_last_column_keeps_its_right_edge() {
        let (surface, map) = set(&buffer(&["left            right"]), &opts(&[], None));
        let run = map.rows[0].last().copied().unwrap();
        assert_eq!(run.x1, surface.width, "{run:?}");
        assert!(run.x0 >= 15 * 8, "it only ever moves right: {run:?}");
    }

    #[test]
    fn a_pointer_on_set_text_is_the_cell_the_text_came_from() {
        let (_, map) = set(&buffer(&["  iiiiiiiiii      end"]), &opts(&[], None));
        let run = map.rows[0][0];
        assert_eq!((run.c0, run.c1), (2, 12));
        assert!(run.x1 - run.x0 < 80, "ten i's are narrower than ten cells");
        assert_eq!(map.cell(run.x0, 5), (2, 0));
        assert_eq!(map.cell(run.x1 - 1, 5), (11, 0));
        // Just past the text is no longer the text, though the cells there
        // were: the blank after it.
        assert_eq!(map.cell(run.x1 + 1, 5), (12, 0));
        // And an empty stretch is the plain cell.
        assert_eq!(map.cell(15 * 8 + 2, 5), (15, 0));
        // Held inside the region whatever is asked.
        assert_eq!(map.cell(9000, 9000), (20, 0));
    }

    #[test]
    fn code_keeps_its_cells_and_its_face() {
        let mut b = buffer(&["    let x = 1;      "]);
        b.set_style(Rect::new(4, 0, 12, 1), Style::default().bg(CODE));
        let (surface, map) = set(&b, &opts(&[], None));
        assert_eq!(
            map.rows[0],
            vec![Run {
                c0: 4,
                c1: 16,
                x0: 32,
                x1: 128
            }]
        );
        assert!(surface.nodes.iter().any(|n| matches!(
            n,
            Primitive::Text { mono: true, rect, .. } if rect.x == 32 && rect.width == 96
        )));
    }

    #[test]
    fn bars_and_blocks_are_drawn_not_written() {
        let (surface, map) = set(&buffer(&["\u{2502} quoted \u{2588}"]), &opts(&[], None));
        assert_eq!(texts(&surface), vec![(16, "quoted".to_string())]);
        let fills = surface
            .nodes
            .iter()
            .filter(|n| matches!(n, Primitive::Fill { .. }))
            .count();
        assert_eq!(fills, 2);
        assert_eq!(map.rows[0].len(), 1);
    }

    #[test]
    fn a_picture_s_cells_are_left_alone() {
        let b = buffer(&["\u{2580}\u{2580}\u{2580}\u{2580} name   "]);
        let skip = [Rect::new(0, 0, 4, 1)];
        let (surface, _) = set(&b, &opts(&skip, None));
        assert_eq!(surface.nodes.len(), 1);
        assert_eq!(texts(&surface), vec![(40, "name".to_string())]);
    }

    #[test]
    fn the_caret_is_a_bar_where_the_text_ends() {
        let b = buffer(&["hello     "]);
        let (surface, map) = set(&b, &opts(&[], Some((5, 0))));
        let end = map.rows[0][0].x1;
        assert!(surface.nodes.iter().any(|n| matches!(
            n,
            Primitive::Fill { rect, color, .. } if color == "#00ff00" && rect.x == end && rect.width == 2
        )));
    }

    #[test]
    fn a_painted_row_is_one_fill_under_its_text() {
        let mut b = buffer(&["  chosen   "]);
        b.set_style(b.area, Style::default().bg(Color::Rgb(50, 60, 70)));
        let (surface, _) = set(&b, &opts(&[], None));
        assert!(matches!(
            &surface.nodes[0],
            Primitive::Fill { rect, color, .. } if rect.width == surface.width && color == "#323c46"
        ));
        assert_eq!(surface.nodes.len(), 2);
    }

    proptest::proptest! {
        /// Whatever is in the cells, the surface is one CORE accepts and every
        /// pixel answers with a cell inside the region.
        #[test]
        fn any_cells_make_a_valid_surface(
            rows in proptest::collection::vec("[ -~\u{2502}\u{2580}\u{2588}\u{e9}\u{4e2d}\u{1f600}]{0,40}", 1..6),
            px in 0u16..400, py in 0u16..200,
        ) {
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let mut b = buffer(&rows);
            if b.area.width > 6 {
                b.set_style(Rect::new(2, 0, 3, 1), Style::default().bg(CODE).add_modifier(Modifier::BOLD));
            }
            let (_, map) = set(&b, &opts(&[], Some((1, 0))));
            let (x, y) = map.cell(px, py);
            proptest::prop_assert!(x < b.area.right() && y < b.area.bottom());
            for runs in &map.rows {
                for run in runs {
                    proptest::prop_assert!(run.c0 < run.c1 && run.x0 < run.x1);
                    proptest::prop_assert!(run.x1 <= map.width);
                }
            }
        }
    }
}

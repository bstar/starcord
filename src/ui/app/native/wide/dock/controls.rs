//! Video transport. The full button rectangles are also the pointer targets.
use super::*;

pub(super) const HEIGHT: u16 = 40;
const GAP: u16 = 4;

pub(super) fn buttons(card: R) -> [R; 2] {
    let y = card.y + card.height + GAP;
    let width = (card.width - GAP) / 2;
    [
        R::new(card.x, y, width, HEIGHT - GAP),
        R::new(
            card.x + width + GAP,
            y,
            card.width - width - GAP,
            HEIGHT - GAP,
        ),
    ]
}

pub(super) fn draw(
    p: &mut Pen,
    r: R,
    label: &str,
    primary: bool,
    pointer: Option<(u16, u16)>,
    pressed: bool,
) {
    let hover = pointer.is_some_and(|(x, y)| r.contains(x.saturating_sub(8), y.saturating_sub(8)));
    let (bg, edge, ink) = match (primary, hover, pressed) {
        (true, true, true) => ("#a889e2", "#e1ceff", BG),
        (true, true, _) => ("#ddcaff", "#f0e6ff", BG),
        (true, _, _) => (LILAC, "#decbff", BG),
        (false, true, true) => ("#463b5b", LILAC, "#f5eeff"),
        (false, true, _) => ("#352e45", LILAC, "#f0e7ff"),
        _ => ("#25232f", "#514761", "#dfd1fa"),
    };
    p.fill(r, bg, 0);
    p.ring(r, edge, 0);
    let size = if r.width < 88 { 12 } else { 13 };
    let width = width_of(label, size, true);
    let offset = u16::from(hover && pressed);
    if width + 30 > r.width {
        p.centred(r, label, ink, size, true);
        return;
    }
    let x = r.x + (r.width - width - 20) / 2;
    let y = r.y + r.height / 2 - 6 + offset;
    icon(p, x, y, label, ink);
    p.centred(
        R::new(x + 19, r.y + offset, width + 2, r.height),
        label,
        ink,
        size,
        true,
    );
}

// Pixel-aligned symbols stay legible without a particular icon font.
fn icon(p: &mut Pen, x: u16, y: u16, label: &str, ink: &str) {
    let mut line = |dx, dy, w, h| p.fill(R::new(x + dx, y + dy, w, h), ink, 0);
    match label {
        "Larger" => {
            for dx in [0, 7] {
                for dy in [0, 7] {
                    line(dx, if dy == 0 { 0 } else { 10 }, 5, 2);
                    line(if dx == 0 { 0 } else { 10 }, dy, 2, 5);
                }
            }
        }
        "Pause" => {
            line(1, 0, 3, 12);
            line(8, 0, 3, 12);
        }
        "Inline" => {
            p.ring(R::new(x, y + 1, 13, 10), ink, 0);
            p.fill(R::new(x + 6, y + 5, 5, 4), ink, 0);
        }
        "Loading" => {
            for dx in [0, 5, 10] {
                line(dx, 5, 2, 2)
            }
        }
        "Browser" => {
            line(3, 0, 9, 2);
            line(10, 0, 2, 9);
            for i in 0..9 {
                line(i, 9 - i, 3, 2)
            }
        }
        _ => {
            for i in 0..10 {
                let inset = (i + 1) / 2;
                line(2 + i, inset, 1, 12 - inset * 2)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn targets_stay_inside_the_card_at_every_width() {
        for width in 160..=432 {
            let r = R::new(22, 100, width, 180);
            let [a, b] = buttons(r);
            assert_eq!(a.x, r.x);
            assert_eq!(b.x + b.width, r.x + width);
            assert_eq!(a.y + a.height, r.y + r.height + HEIGHT);
            assert_eq!(a.x + a.width + GAP, b.x);
            assert!(a.width >= 78 && b.width >= 78 && a.height == 36 && b.height == 36);
        }
    }
}

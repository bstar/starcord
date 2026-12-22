//! Video transport. The full button rectangles are also the pointer targets.
use super::*;

const HEIGHT: u16 = 36;
const WIDTH: u16 = 168;
const INSET: u16 = 6;

/// Center the transport over the lower edge, even when the video grows.
pub(super) fn bar(card: R) -> R {
    let w = WIDTH.min(card.width - 2 * INSET);
    let bottom = card.y + card.height;
    R::new(
        card.x + (card.width - w) / 2,
        bottom - HEIGHT - INSET.min((card.height - HEIGHT) / 2),
        w,
        HEIGHT,
    )
}

pub(super) fn buttons(bar: R) -> [R; 2] {
    let w = bar.width / 2;
    [
        R::new(bar.x, bar.y, w, bar.height),
        R::new(bar.x + w, bar.y, bar.width - w, bar.height),
    ]
}

pub(super) fn draw(p: &mut Pen, r: R, label: &str, hover: bool, pressed: bool) {
    let ink = if hover { LILAC } else { INK };
    if hover {
        p.fill(r, if pressed { "#423653" } else { "#302b3c" }, 0);
        p.fill(R::new(r.x, r.y + r.height - 2, r.width, 2), LILAC, 0);
    }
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
pub(super) fn icon(p: &mut Pen, x: u16, y: u16, label: &str, ink: &str) {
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
    fn transport_never_extends_the_card_or_overlaps_targets() {
        for width in 160..=432 {
            for height in [36, 37, 48, 160, 220, 360] {
                let r = R::new(22, 100, width, height);
                let bar = bar(r);
                let [a, b] = buttons(bar);
                assert!(a.x >= r.x && b.x + b.width <= r.x + width);
                assert!(a.y >= r.y && a.y + a.height <= r.y + height);
                assert_eq!(a.x + a.width, b.x);
                assert!(a.width >= 74 && b.width >= 74 && a.height == 36 && b.height == 36);
            }
        }
    }
}

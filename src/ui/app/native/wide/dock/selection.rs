//! Offsets are UTF-8 bytes into one unwrapped string. A visual wrap has no
//! character of its own, so only genuine line breaks reach the clipboard.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Draft,
    Bubble(MessageId),
}
#[derive(Clone)]
struct Span {
    source: Source,
    anchor: usize,
    end: usize,
}
impl Span {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.end)..self.anchor.max(self.end)
    }
}
struct Line {
    source: Source,
    r: R,
    start: usize,
    text: String,
    bold: bool,
}
#[derive(Debug, PartialEq)]
enum MenuAction {
    Copy,
    Link(String),
    Message,
    More,
}

impl MenuAction {
    fn rows(source: Source, selected: bool, link: Option<String>) -> Vec<Self> {
        if source == Source::Draft {
            return vec![Self::Copy];
        }
        let mut rows = Vec::new();
        if selected {
            rows.push(Self::Copy);
        }
        if let Some(url) = link {
            rows.push(Self::Link(url));
        }
        rows.extend([Self::Message, Self::More]);
        rows
    }

    fn label(&self) -> &str {
        match self {
            Self::Copy => "Copy",
            Self::Link(_) => "Copy Media URL",
            Self::Message => "Copy Message",
            Self::More => "More…",
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    lines: Vec<Line>,
    span: Option<Span>,
    drag: Option<(u16, u16)>,
    moved: bool,
    pub(super) link: Option<(MessageId, String)>,
    popup: Option<(R, Source, Vec<MenuAction>)>,
    pub(super) clipboard: Option<String>,
}
impl Selection {
    pub(super) fn frame(&mut self) {
        self.lines.clear();
    }
    pub(super) fn reset(&mut self) {
        self.span = None;
        self.drag = None;
        self.popup = None;
    }
    pub(super) fn cancel(&mut self) {
        self.drag = None;
    }
    fn range(&self, source: Source) -> Option<Range<usize>> {
        self.span
            .as_ref()
            .filter(|s| s.source == source && s.anchor != s.end)
            .map(Span::range)
    }
    pub(super) fn line(
        &mut self,
        p: &mut Pen,
        source: Source,
        r: R,
        start: usize,
        text: &str,
        bold: bool,
    ) {
        let size = if source == Source::Draft { 13 } else { 14 };
        if let Some(range) = self.range(source) {
            let a = range.start.saturating_sub(start).min(text.len());
            let b = range.end.saturating_sub(start).min(text.len());
            if a < b && text.is_char_boundary(a) && text.is_char_boundary(b) {
                let left = width_of(&text[..a], size, bold).min(r.width);
                let right = width_of(&text[..b], size, bold).min(r.width);
                p.fill(
                    R::new(r.x + left, r.y, right.saturating_sub(left), r.height),
                    if bold { "#ab90df" } else { "#514562" },
                    0,
                );
            }
        }
        self.lines.push(Line {
            source,
            r: R::new(r.x + 8, r.y + 8, r.width, r.height),
            start,
            text: text.into(),
            bold,
        });
    }
    fn offset(&self, source: Source, x: u16, y: u16) -> Option<usize> {
        let line = self
            .lines
            .iter()
            .filter(|l| l.source == source)
            .min_by_key(|l| (l.r.y + l.r.height / 2).abs_diff(y))?;
        let size = if source == Source::Draft { 13 } else { 14 };
        let dx = x.saturating_sub(line.r.x);
        let mut prev = 0;
        for (at, c) in line.text.char_indices() {
            let next = width_of(&line.text[..at + c.len_utf8()], size, line.bold);
            if dx < prev + (next.saturating_sub(prev)) / 2 {
                return Some(line.start + at);
            }
            prev = next;
        }
        Some(line.start + line.text.len())
    }
    pub(super) fn begin(&mut self, source: Source, x: u16, y: u16, app: &mut App) {
        self.reset();
        if let Some(at) = self.offset(source, x, y) {
            self.span = Some(Span {
                source,
                anchor: at,
                end: at,
            });
            self.drag = Some((x, y));
            self.moved = false;
            if source == Source::Draft {
                app.composer.input.set_cursor(at);
            }
        }
    }
    pub(super) fn motion(
        &mut self,
        x: u16,
        y: u16,
        release: bool,
        app: &mut App,
        measured: &std::collections::HashMap<MessageId, Bubble>,
    ) {
        let Some((sx, sy)) = self.drag else { return };
        self.moved |= sx.abs_diff(x) > 2 || sy.abs_diff(y) > 2;
        if release {
            self.drag = None;
        }
        let Some(src) = self.span.as_ref().map(|s| s.source) else {
            return;
        };
        let Some(at) = self.offset(src, x, y) else {
            return;
        };
        let span = self.span.as_mut().unwrap();
        span.end = at;
        if src == Source::Draft {
            app.composer.input.set_cursor(at);
        }
        if release && !self.moved && span.anchor == at {
            if let Source::Bubble(id) = src {
                if let Some(b) = measured.get(&id) {
                    let text = &b.text;
                    let start = text[..at]
                        .rfind(char::is_whitespace)
                        .map_or(0, |i| i + text[i..].chars().next().unwrap().len_utf8());
                    let end = at
                        + text[at..]
                            .find(char::is_whitespace)
                            .unwrap_or(text.len() - at);
                    let word = text[start..end].trim_matches(['<', '>', ',', '.']);
                    if word.starts_with("https://") || word.starts_with("http://") {
                        self.link = Some((id, word.into()));
                    }
                }
            }
        }
    }
    pub(super) fn context(
        &mut self,
        source: Source,
        link: Option<String>,
        x: u16,
        y: u16,
        v: Viewport,
    ) {
        let rows = MenuAction::rows(source, self.range(source).is_some(), link);
        let height = rows.len() as u16 * 30;
        self.popup = Some((
            R::new(
                x.clamp(8, v.width as u16 - 160),
                y.clamp(8, v.height as u16 - height),
                152,
                height,
            ),
            source,
            rows,
        ));
    }
    pub(super) fn paint(&self, p: &mut Pen, places: &mut Vec<Placement>) {
        let Some((r, _, rows)) = &self.popup else {
            return;
        };
        places.retain(|place| {
            !place
                .rect
                .intersects(Rect::new(r.x, r.y, r.width, r.height))
        });
        let local = R::new(r.x - 8, r.y - 8, r.width, r.height);
        p.fill(local, PANEL, 0);
        p.ring(local, LINE, 0);
        for (i, action) in rows.iter().enumerate() {
            p.text(
                R::new(local.x + 12, local.y + 30 * i as u16 + 5, 128, 20),
                action.label(),
                INK,
                13,
                false,
            );
        }
    }
    pub(super) fn popup_open(&self) -> bool {
        self.popup.is_some()
    }
    pub(super) fn dismiss(&mut self) -> bool {
        self.popup.take().is_some()
    }
}

impl Dock {
    pub(super) fn copy_text(&mut self, app: &App, src: Source, whole: bool) {
        let text = match src {
            Source::Draft => app.composer.input.text(),
            Source::Bubble(id) => {
                let Some(b) = self.measured.get(&id) else {
                    if whole {
                        self.selection.clipboard = app
                            .nav
                            .channel
                            .and_then(|ch| app.core.state().message(ch, id))
                            .map(|m| m.content.clone())
                            .filter(|s| !s.is_empty());
                    }
                    return;
                };
                if whole && !b.message.content.is_empty() {
                    &b.message.content
                } else {
                    &b.text
                }
            }
        };
        let value = if whole {
            Some(text)
        } else {
            self.selection.range(src).and_then(|range| text.get(range))
        };
        self.selection.clipboard = value.filter(|v| !v.is_empty()).map(str::to_string);
    }
    pub(super) fn popup_click(&mut self, app: &mut App, x: u16, y: u16, button: u8) -> bool {
        let Some((r, src, rows)) = self.selection.popup.take() else {
            return false;
        };
        if button == 0 && r.contains(x, y) {
            let row = (y - r.y) / 30;
            match rows.into_iter().nth(usize::from(row)) {
                Some(MenuAction::Copy) => self.copy_text(app, src, false),
                Some(MenuAction::Link(url)) => self.selection.clipboard = Some(url),
                Some(MenuAction::Message) => self.copy_text(app, src, true),
                Some(MenuAction::More) => {
                    if let Source::Bubble(id) = src {
                        self.activate(app, Target::Message(id));
                        app.open_menu(u16::MAX, u16::MAX);
                    }
                }
                None => {}
            }
        }
        true
    }
    pub(super) fn replace_selected(&mut self, app: &mut App) -> bool {
        let Some(range) = self.selection.range(Source::Draft) else {
            return false;
        };
        self.selection.reset();
        let input = &mut app.composer.input;
        let mut text = input.text().to_owned();
        if text.get(range.clone()).is_none() {
            return false;
        }
        let at = range.start;
        text.replace_range(range, "");
        input.set_text(text);
        input.set_cursor(at);
        app.composer.retrigger(&app.view.sources);
        app.draft_changed();
        true
    }
    pub(super) fn selection_key(&mut self, app: &mut App, k: K, m: M) -> bool {
        if self.selection.dismiss() && k == K::Esc {
            return true;
        }
        if self.searching {
            return false;
        }
        if m.contains(M::CONTROL) && k == K::Char('c') {
            if let Some(s) = &self.selection.span {
                self.copy_text(app, s.source, false);
            }
            return true;
        }
        if app.layout.focus() != ModuleId::Compose {
            return false;
        }
        let input = &mut app.composer.input;
        if m == M::CONTROL && k == K::Char('a') {
            let end = input.text().len();
            input.set_cursor(end);
            self.selection.span = Some(Span {
                source: Source::Draft,
                anchor: 0,
                end,
            });
            return true;
        }
        if m.contains(M::SHIFT) && matches!(k, K::Left | K::Right | K::Home | K::End) {
            let anchor = self
                .selection
                .span
                .as_ref()
                .filter(|s| s.source == Source::Draft)
                .map_or(input.cursor(), |s| s.anchor);
            input.handle(starcore::crossterm::event::KeyEvent::new(k, m - M::SHIFT));
            self.selection.span = Some(Span {
                source: Source::Draft,
                anchor,
                end: input.cursor(),
            });
            return true;
        }
        if m == M::CONTROL && k == K::Char('x') {
            self.copy_text(app, Source::Draft, false);
            self.replace_selected(app);
            return true;
        }
        if matches!(k, K::Backspace | K::Delete) && self.replace_selected(app) {
            return true;
        }
        if matches!(k, K::Char(_)) && !m.intersects(M::ALT | M::CONTROL | M::SUPER) {
            self.replace_selected(app);
        }
        self.selection.reset();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_menu_preserves_the_clicked_url_and_selection_actions() {
        use MenuAction::*;
        let src = Source::Bubble(serde_json::from_str(r#""42""#).unwrap());
        let url = "https://vm.tiktok.com/second/?a=1&b=2";
        assert_eq!(
            MenuAction::rows(src, false, Some(url.into())),
            [Link(url.into()), Message, More]
        );
        assert_eq!(
            MenuAction::rows(src, true, Some(url.into())),
            [Copy, Link(url.into()), Message, More]
        );
        assert_eq!(MenuAction::rows(src, false, None), [Message, More]);
        assert_eq!(MenuAction::rows(Source::Draft, true, None), [Copy]);
    }

    #[test]
    fn visual_wraps_do_not_change_the_selected_bytes() {
        let text = "Café 🌙 — tomorrow at noon?\nhttps://example.invalid/notes";
        let m = std::sync::Arc::new(
            serde_json::from_value(serde_json::json!({"id":"42","content":text})).unwrap(),
        );
        for width in [120, 400] {
            let b = Bubble::new(&m, width, false);
            let mut sel = Selection::default();
            let mut p = Pen::new(512, 600, BG);
            let src = Source::Bubble(m.id);
            for (i, r) in b.lines.iter().enumerate() {
                sel.line(
                    &mut p,
                    src,
                    R::new(10, 10 + i as u16 * 19, width, 19),
                    r.start,
                    &b.text[r.clone()],
                    false,
                );
            }
            let start = sel
                .offset(src, 18 + width_of("Café ", 14, false), 20)
                .unwrap();
            let end = sel.offset(src, 500, 550).unwrap();
            sel.span = Some(Span {
                source: src,
                anchor: end,
                end: start,
            });
            assert_eq!(
                &b.text[sel.range(src).unwrap()],
                "🌙 — tomorrow at noon?\nhttps://example.invalid/notes"
            );
            assert_eq!(b.text, text);
        }
    }
}

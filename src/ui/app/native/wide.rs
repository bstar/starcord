//! The graphical presentation proper: four columns in a proportional face.
//!
//! ```text
//! ┌──┐ ┌────────┐ ┌──────────────────────────┐ ┌────────┐
//! │  │ │ server │ │ # channel       ‹ › …    │ │ members│
//! │  │ ├────────┤ ├──────────────────────────┤ ├────────┤
//! │  │ │ # one  │ │ (·) name  09:20          │ │ ONLINE │
//! │  │ │ # two  │ │     what was said        │ │ (·) a  │
//! │  │ │        │ │ ╭──────────────────────╮ │ │ (·) b  │
//! │  │ │ (·) me │ │ ╰ message #channel ────╯ │ │        │
//! └──┘ └────────┘ └──────────────────────────┘ └────────┘
//!  status
//! ```
//!
//! The lists are drawn here from the same rows the cell widgets draw, at row
//! heights of their own. The conversation, the composer, the status line and
//! every overlay are still measured, wrapped and hit-tested by their widgets:
//! they draw into cells nobody sees, and [`flow`] sets those cells in the
//! interface face. There is one message model and one set of hit regions.
//!
//! Everything is laid out on an eight by four pixel lattice, because that is
//! the grid the scene is declared on: a picture is addressed in scene cells,
//! and a lattice that fine lets one sit where the text beside it is.

use std::collections::HashSet;

use starcore::chrome::header::Word as _;
use starcore::native_surface::{PixelRect as R, Primitive, Surface};
use starcore::ratatui::{buffer::Buffer, layout::Rect, style::Color};
use starcore::terminal_graphics::{
    protocol::{Component, ImageScale, Rect as Cells, Scene, Viewport, MAX_CELLS},
    text::ui_sans_width,
};
use starcore::theme::color::Rgb;

use super::flow::{self, Map};
use super::{Geometry, Native, Visual};
use crate::discord::media::{Decoded, MediaKey};
use crate::discord::model::PresenceStatus;
use crate::ui::app::Plan;
use crate::ui::panels::{
    self, channels,
    chat::media::{Placement, Shape},
    dms, guilds, members, ModuleId, Word, COLUMN,
};
use crate::ui::theme::Theme;

/// The lattice: scene cells, in pixels.
const UX: u16 = 8;
const UY: u16 = 4;
/// A cell of the widgets' own drawing, in pixels.
const CW: u16 = 8;
const ROW: u16 = 20;

const GAP: u16 = 8;
const RAIL: u16 = 64;
const SIDE: u16 = 240;
const MEMBERS: u16 = 224;
const HEAD: u16 = 48;
const STATUS: u16 = 40;
const FOOT: u16 = 56;
const RAIL_ROW: u16 = 56;
const CHANNEL_ROW: u16 = 32;
const DM_ROW: u16 = 40;
const MEMBER_ROW: u16 = 32;
const ROUND: u16 = 10;

/// Below this the columns do not fit and the stacked presentation is used.
const MIN_WIDTH: u16 = 760;
const MIN_HEIGHT: u16 = 440;
/// Above this the member list has a column.
const MEMBERS_FROM: u16 = 1040;

const TEXT: u16 = 15;
const LIST: u16 = 14;
const SMALL: u16 = 12;
const TINY: u16 = 11;

/// What a pointer can land on.
pub(super) enum Zone {
    /// Cells a widget drew: the pointer goes back to the widget as a cell.
    Cells(Map),
    /// A list drawn here, `row` pixels a row; a click is sent to the cell
    /// widget as the row it stands for, `step` cells apart.
    List {
        rect: R,
        module: ModuleId,
        row: u16,
        step: u16,
    },
    Word {
        rect: R,
        module: ModuleId,
        word: Word,
    },
    Pane {
        rect: R,
        module: ModuleId,
    },
}

struct Tones {
    window: String,
    card: String,
    raised: String,
    line: String,
    ink: String,
    dim: String,
    faint: String,
    accent: String,
    selected: String,
    alert: String,
    card_rgb: Rgb,
    fg_rgb: Rgb,
}

impl Tones {
    fn of(theme: &Theme) -> Self {
        let card = theme.panel_bg;
        let fg = theme.fg;
        let window = if card.is_dark() {
            card.mix(starcore::theme::BLACK, 0.3)
        } else {
            card.mix(starcore::theme::BLACK, 0.08)
        };
        Self {
            window: window.to_hex(),
            card: card.to_hex(),
            raised: card.mix(fg, 0.07).to_hex(),
            line: card.mix(fg, 0.11).to_hex(),
            ink: fg.to_hex(),
            dim: card.mix(fg, 0.66).to_hex(),
            faint: card.mix(fg, 0.42).to_hex(),
            accent: theme.accent.to_hex(),
            selected: card.mix(fg, 0.13).to_hex(),
            alert: theme.error.to_hex(),
            card_rgb: card,
            fg_rgb: fg,
        }
    }

    /// Whichever of the panel and the text reads better on a colour.
    fn on(&self, colour: Rgb) -> String {
        if colour.contrast(self.card_rgb) >= colour.contrast(self.fg_rgb) {
            self.card.clone()
        } else {
            self.ink.clone()
        }
    }
}

/// A surface and the bounds every primitive has to stay inside.
struct Pen {
    s: Surface,
}

impl Pen {
    fn new(width: u16, height: u16, background: &str) -> Self {
        Self {
            s: Surface::new(width, height, background.to_string()).with_ui_sans(),
        }
    }

    fn clip(&self, r: R) -> Option<R> {
        if r.x >= self.s.width || r.y >= self.s.height {
            return None;
        }
        let width = r.width.min(self.s.width - r.x);
        let height = r.height.min(self.s.height - r.y);
        (width > 0 && height > 0).then(|| R::new(r.x, r.y, width, height))
    }

    fn fill(&mut self, r: R, colour: &str, radius: u16) {
        if let Some(r) = self.clip(r) {
            self.s.fill(r, colour, radius);
        }
    }

    fn ring(&mut self, r: R, colour: &str, radius: u16) {
        if let Some(r) = self.clip(r) {
            self.s.nodes.push(Primitive::Border {
                rect: r,
                color: colour.to_string(),
                radius,
            });
        }
    }

    /// Text cut to its rectangle with an ellipsis. Returns the width it took.
    fn text(&mut self, r: R, text: &str, colour: &str, size: u16, bold: bool) -> u16 {
        let Some(r) = self.clip(r) else { return 0 };
        let (text, width) = fit(text, r.width, size, bold);
        if text.is_empty() {
            return 0;
        }
        self.s.text(r, text, colour, size, bold);
        width
    }

    fn centred(&mut self, r: R, text: &str, colour: &str, size: u16, bold: bool) {
        let Some(r) = self.clip(r) else { return };
        let (text, _) = fit(text, r.width, size, bold);
        if !text.is_empty() {
            self.s.text_centered(r, text, colour, size, bold);
        }
    }

    /// A glyph the interface face may not have, in the terminal's.
    fn glyph(&mut self, r: R, text: &str, colour: &str, size: u16) {
        if let Some(r) = self.clip(r) {
            self.s.text_centered(r, text, colour, size, false);
            if let Some(Primitive::Text { mono, .. }) = self.s.nodes.last_mut() {
                *mono = true;
            }
        }
    }
}

fn width_of(text: &str, size: u16, bold: bool) -> u16 {
    ui_sans_width(text, f32::from(size), bold).ceil() as u16
}

/// `text`, shortened until it is no wider than `room`.
fn fit(text: &str, room: u16, size: u16, bold: bool) -> (String, u16) {
    let text: String = text.chars().filter(|c| !c.is_control()).take(400).collect();
    let width = width_of(&text, size, bold);
    if width <= room {
        return (text, width);
    }
    let mut cut: Vec<char> = text.chars().collect();
    while cut.pop().is_some() {
        let candidate: String = cut.iter().collect::<String>().trim_end().to_string() + "\u{2026}";
        let width = width_of(&candidate, size, bold);
        if width <= room {
            return (candidate, width);
        }
    }
    (String::new(), 0)
}

fn cells(r: R) -> Cells {
    Cells {
        x: r.x / UX,
        y: r.y / UY,
        width: r.width / UX,
        height: r.height / UY,
    }
}

/// The module rectangle whose body is `cols` by `rows` cells, at column `x`.
fn outer(x: u16, cols: u16, rows: u16) -> Rect {
    let probe = Rect::new(0, 0, 200, 100);
    let body = panels::body(probe);
    Rect::new(
        x,
        0,
        cols.max(1) + (probe.width - body.width),
        rows.max(1) + (probe.height - body.height),
    )
}

/// A colour for somebody with no picture, the same one every time.
fn tint(theme: &Theme, name: &str) -> Rgb {
    let choices = [
        theme.accent,
        theme.warn,
        theme.chat.mention_fg,
        theme.chat.author_fg,
        theme.chat.presence_idle,
        theme.chat.link_fg,
        theme.chat.presence_online,
        theme.error,
    ];
    let hash = name.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    choices[hash as usize % choices.len()].mix(theme.panel_bg, 0.25)
}

fn initials(name: &str) -> String {
    let mut words = name
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric));
    match (words.next(), words.next()) {
        (Some(a), Some(b)) => a.chars().take(1).chain(b.chars().take(1)).collect(),
        (Some(a), None) => a.chars().take(2).collect(),
        _ => name.chars().take(1).collect(),
    }
}

fn still(decoded: &Decoded, frame: usize) -> Option<&std::sync::Arc<image::RgbaImage>> {
    match decoded {
        Decoded::Still { image, .. } => Some(image),
        Decoded::Animated { frames, .. } if !frames.is_empty() => {
            Some(&frames[frame % frames.len()])
        }
        _ => None,
    }
}

/// One picture on a composited layer: where, what, and how round.
struct Stamp {
    rect: R,
    image: std::sync::Arc<image::RgbaImage>,
    radius: u16,
}

/// How much of a pixel is inside a rounded rectangle.
fn coverage(x: u32, y: u32, w: u32, h: u32, radius: f32) -> f32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let r = radius.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let cx = px.clamp(r, w as f32 - r);
    let cy = py.clamp(r, h as f32 - r);
    let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
    (r + 0.5 - distance).clamp(0.0, 1.0)
}

fn composite(
    width: u32,
    height: u32,
    stamps: &[Stamp],
    notches: &[R],
    density: u32,
) -> image::RgbaImage {
    let mut layer = image::RgbaImage::new(width * density, height * density);
    for stamp in stamps {
        let (w, h) = (
            u32::from(stamp.rect.width) * density,
            u32::from(stamp.rect.height) * density,
        );
        if w == 0 || h == 0 {
            continue;
        }
        let scaled =
            image::imageops::resize(&*stamp.image, w, h, image::imageops::FilterType::Triangle);
        let radius = f32::from(stamp.radius) * density as f32;
        let (left, top) = (
            u32::from(stamp.rect.x) * density,
            u32::from(stamp.rect.y) * density,
        );
        for (x, y, pixel) in scaled.enumerate_pixels() {
            let (lx, ly) = (left + x, top + y);
            if lx >= layer.width() || ly >= layer.height() {
                continue;
            }
            let mut pixel = *pixel;
            pixel.0[3] = (f32::from(pixel.0[3]) * coverage(x, y, w, h, radius)) as u8;
            if pixel.0[3] > 0 {
                layer.put_pixel(lx, ly, pixel);
            }
        }
    }
    // What the surface underneath has to show through: a badge on a corner.
    for notch in notches {
        let (w, h) = (
            u32::from(notch.width) * density,
            u32::from(notch.height) * density,
        );
        let radius = h as f32 / 2.0;
        for y in 0..h {
            for x in 0..w {
                let (lx, ly) = (
                    u32::from(notch.x) * density + x,
                    u32::from(notch.y) * density + y,
                );
                if lx < layer.width() && ly < layer.height() {
                    let pixel = layer.get_pixel_mut(lx, ly);
                    pixel.0[3] =
                        (f32::from(pixel.0[3]) * (1.0 - coverage(x, y, w, h, radius))) as u8;
                }
            }
        }
    }
    layer
}

/// Everything one frame decided about where things are, in logical pixels.
struct Geo {
    density: u16,
    width: u16,
    height: u16,
    rail: R,
    side: R,
    main: R,
    members: Option<R>,
    status: R,
    /// The conversation's cells.
    chat: R,
    /// The composer's well and, inside it, its cells.
    well: R,
    compose: R,
    rail_rows: u16,
    side_rows: u16,
    side_row: u16,
    member_rows: u16,
}

impl Native {
    /// The frame in four columns, or `None` when the window has no room for
    /// them and the stacked presentation should draw it instead.
    pub(super) fn wide_scene(&mut self, viewport: Viewport) -> Option<Scene> {
        if self.app.login.is_some() {
            return None;
        }
        let visual = self.visual();
        let theme = self.app.look.theme.workspace(&visual);
        let tones = Tones::of(&theme);

        // -- geometry ----------------------------------------------------
        let mut density = 1u16;
        let grid = loop {
            let columns = viewport.width / u32::from(UX * density);
            let rows = viewport.height / u32::from(UY * density);
            if columns == 0 || rows == 0 || columns > 8000 || rows > 8000 {
                return None;
            }
            if (columns * rows) as usize <= MAX_CELLS {
                break Viewport {
                    columns: columns as u16,
                    rows: rows as u16,
                    ..viewport
                };
            }
            if density >= 2 {
                return None;
            }
            density += 1;
        };
        let (width, height) = (grid.columns * UX, grid.rows * UY);
        if width < MIN_WIDTH || height < MIN_HEIGHT {
            return None;
        }
        let home = self.app.nav.guild.is_none();
        let card_h = height - GAP - UY - STATUS;
        let rail = R::new(GAP, GAP, RAIL, card_h);
        let side = R::new(rail.x + rail.width + GAP, GAP, SIDE, card_h);
        let members =
            (width >= MEMBERS_FROM).then(|| R::new(width - GAP - MEMBERS, GAP, MEMBERS, card_h));
        let main_x = side.x + side.width + GAP;
        let main_right = members.map_or(width - GAP, |m| m.x - GAP);
        let main = R::new(main_x, GAP, main_right - main_x, card_h);

        // The composer first: how tall it is decides what the conversation
        // has left, and how tall it is depends only on how wide.
        let words_width = 184;
        let compose_cols = (main.width - 32 - 12 - words_width) / CW;
        let compose_rows = self
            .app
            .composer
            .rows(&self.app.cfg.compose, compose_cols + 2)
            .saturating_sub(3)
            .clamp(1, ((card_h - HEAD) / ROW).saturating_sub(8).max(1));
        let well_h = compose_rows * ROW + 20;
        let well = R::new(
            main.x + 16,
            main.y + main.height - 16 - well_h,
            main.width - 32,
            well_h,
        );
        let compose = R::new(
            well.x + 12,
            well.y + 10,
            compose_cols * CW,
            compose_rows * ROW,
        );
        let chat_room = well.y - (main.y + HEAD) - 8;
        let chat_rows = chat_room / ROW;
        let chat_cols = (main.width - 24) / CW;
        let chat = R::new(
            main.x + 16,
            main.y + HEAD + (chat_room - chat_rows * ROW),
            chat_cols * CW,
            chat_rows * ROW,
        );
        let side_row = if home { DM_ROW } else { CHANNEL_ROW };
        let geo = Geo {
            density,
            width,
            height,
            rail,
            side,
            main,
            members,
            status: R::new(0, height - STATUS, width, STATUS),
            chat,
            well,
            compose,
            rail_rows: (card_h - 16) / RAIL_ROW,
            side_rows: (card_h - HEAD - 8 - FOOT) / side_row,
            side_row,
            member_rows: (card_h - HEAD - 16) / MEMBER_ROW,
        };

        // -- the cells the widgets draw into -------------------------------
        let step = guilds::row_rows(self.app.pictures());
        let mut modules = [Rect::default(); 5];
        let mut x = 0;
        for module in COLUMN {
            let rect = match module {
                ModuleId::Servers => outer(x, 12, geo.rail_rows * step),
                ModuleId::Channels => outer(x, SIDE / CW, geo.side_rows),
                ModuleId::Conversation => outer(x, chat_cols, chat_rows),
                ModuleId::Compose => outer(x, compose_cols, compose_rows),
                ModuleId::Members => outer(x, MEMBERS / CW, geo.member_rows),
            };
            x = rect.right();
            modules[module.index()] = rect;
        }
        let status_cols = (width - 32) / CW;
        let tallest = modules.iter().map(|r| r.bottom()).max().unwrap_or(1);
        let area = Rect::new(0, 0, x.max(status_cols), tallest + 1);
        let status_cells = Rect::new(0, tallest, status_cols, 1);
        let overlay = Rect::new(0, 0, width / CW, height / ROW);
        self.over_area = overlay;

        // Server icons are drawn here, round, and are not the cell widget's
        // to ask for.
        let mut wants = Vec::new();
        let icon_of = |row: &guilds::Row| match (row.id, &row.icon) {
            (Some(guild), Some(hash)) => Some(MediaKey::GuildIcon {
                guild,
                hash: hash.clone(),
                size: 64,
            }),
            _ => None,
        };
        let pictures = self.app.pictures();
        if pictures {
            for row in self
                .app
                .view
                .guilds
                .iter()
                .skip(self.app.nav.guild_scroll)
                .take(usize::from(geo.rail_rows))
            {
                if let Some(key) = icon_of(row) {
                    wants.push((key, (96, 96)));
                }
            }
        }
        self.app.plan = Some(Plan {
            area,
            modules,
            status: status_cells,
            overlay,
            aspect: f32::from(ROW) / f32::from(CW),
            wants,
        });
        self.app.native_paint.as_mut().unwrap().native = true;
        let mut buffer = Buffer::empty(area);
        let original = std::mem::replace(&mut self.app.look.theme, theme.clone());
        self.app.draw(area, &mut buffer);
        self.app.look.theme = original;
        self.app.plan = None;
        let over_buffer = self.app.plan_overlay.take();
        self.revision = self.revision.wrapping_add(1);
        let regions = self.app.layout.last.clone()?;

        let modal = self.modal_bits();
        let geometry = Geometry {
            generation: viewport.generation,
            panes: modules,
            focus: self.app.layout.focus(),
            channel: self.app.nav.channel,
            view_version: self.app.view.version,
            modal,
            chat: self.app.chat.hit_regions().to_vec(),
        };
        if self.geometry.as_ref() != Some(&geometry) {
            self.geometry = Some(geometry);
            self.interaction = self.interaction.wrapping_add(1);
        }

        let mut scene = visual.scene(grid);
        scene.background = tones.window.clone();
        scene.revision = self.revision;
        scene.interaction = self.interaction;
        scene.scroll_interaction = Some(
            starcore::graphics::ImageId::of(&(
                viewport.generation,
                self.app.nav.channel,
                self.app.layout.focus(),
                modal,
                true,
            ))
            .0,
        );

        let paint = self
            .app
            .native_paint
            .as_mut()
            .expect("native frame capture");
        let placed = std::mem::take(&mut paint.pictures);
        let overlay_placed = std::mem::take(&mut paint.overlay_pictures);
        paint.base = None;

        self.zones.clear();
        self.over_map = None;
        self.density = density;
        let open = self.app.over.open();
        let focus = (!open).then(|| self.app.layout.focus());
        let ground = [
            Color::Rgb(theme.bg.r, theme.bg.g, theme.bg.b),
            Color::Rgb(theme.panel_bg.r, theme.panel_bg.g, theme.panel_bg.b),
            Color::Rgb(theme.row_bg.r, theme.row_bg.g, theme.row_bg.b),
            Color::Rgb(theme.header_bg.r, theme.header_bg.g, theme.header_bg.b),
        ];
        let code = [Color::Rgb(
            theme.chat.code_bg.r,
            theme.chat.code_bg.g,
            theme.chat.code_bg.b,
        )];

        // -- the server rail -------------------------------------------------
        let mut layers: Vec<(&'static str, R, Vec<Stamp>, Vec<R>)> = Vec::new();
        {
            let mut pen = self.card(&tones, geo.rail, focus == Some(ModuleId::Servers));
            let mut stamps = Vec::new();
            let mut notches = Vec::new();
            let scroll = self.app.nav.guild_scroll;
            for (line, (index, row)) in self
                .app
                .view
                .guilds
                .iter()
                .enumerate()
                .skip(scroll)
                .take(usize::from(geo.rail_rows))
                .enumerate()
            {
                let y = 8 + line as u16 * RAIL_ROW;
                let chosen = row.id == self.app.nav.guild;
                let face = R::new(10, y + 6, 44, 44);
                let radius = if chosen { 14 } else { 22 };
                let picture = icon_of(row)
                    .filter(|_| pictures)
                    .and_then(|key| self.app.chat.media.decoded(&key))
                    .and_then(|decoded| still(&decoded, 0).cloned());
                let plate = if chosen { &tones.accent } else { &tones.raised };
                pen.fill(face, plate, radius);
                match picture {
                    Some(image) => stamps.push(Stamp {
                        rect: face,
                        image,
                        radius,
                    }),
                    None => {
                        let ink = if chosen {
                            tones.on(theme.accent)
                        } else if row.unavailable {
                            tones.faint.clone()
                        } else {
                            tones.ink.clone()
                        };
                        pen.centred(face, &row.initials(), &ink, 15, true);
                    }
                }
                if chosen {
                    pen.fill(R::new(0, y + 10, 4, 36), &tones.ink, 2);
                } else if row.unread || row.mentions > 0 {
                    pen.fill(R::new(0, y + 22, 4, 12), &tones.ink, 2);
                }
                if focus == Some(ModuleId::Servers) && index == self.app.nav.guild_cursor {
                    pen.ring(R::new(6, y + 2, 52, 52), &tones.accent, radius + 4);
                }
                if row.mentions > 0 {
                    let count = row.mentions.min(99).to_string();
                    let w = 16 + 6 * (count.len() as u16 - 1);
                    let badge = R::new(58 - w, y + 36, w, 16);
                    let around = R::new(badge.x - 2, badge.y - 2, w + 4, 20);
                    notches.push(around);
                    pen.fill(around, &tones.card, 10);
                    pen.fill(badge, &tones.alert, 8);
                    pen.centred(badge, &count, &tones.on(theme.error), 10, true);
                }
            }
            self.zones.push(Zone::Pane {
                rect: geo.rail,
                module: ModuleId::Servers,
            });
            self.zones.push(Zone::List {
                rect: R::new(
                    geo.rail.x,
                    geo.rail.y + 8,
                    geo.rail.width,
                    geo.rail_rows * RAIL_ROW,
                ),
                module: ModuleId::Servers,
                row: RAIL_ROW,
                step,
            });
            mount(&mut scene, &visual, pen.s, geo.rail, density);
            if !stamps.is_empty() {
                layers.push(("rail", geo.rail, stamps, notches));
            }
        }

        // -- channels, or conversations --------------------------------------
        {
            let focused = focus == Some(ModuleId::Channels);
            let mut pen = self.card(&tones, geo.side, focused);
            let w = geo.side.width;
            let (_, detail) = self.app.module_title(ModuleId::Channels);
            let title = if home {
                "Direct Messages".to_string()
            } else {
                detail.unwrap_or_else(|| "Channels".into())
            };
            pen.text(R::new(16, 0, w - 32, HEAD), &title, &tones.ink, 16, true);
            pen.fill(R::new(0, HEAD - 1, w, 1), &tones.line, 0);
            let top = HEAD + 8;
            let (total, scroll) = if home {
                (self.app.view.messages.len(), self.app.nav.dm_scroll)
            } else {
                (self.app.view.channels.len(), self.app.nav.channel_scroll)
            };
            for line in 0..geo.side_rows {
                let index = scroll + usize::from(line);
                let y = top + line * geo.side_row;
                if home {
                    let Some(row) = self.app.view.messages.get(index) else {
                        break;
                    };
                    let cursor = focused && index == self.app.nav.dm_cursor;
                    self.dm_row(&mut pen, &tones, &theme, row, y, w, cursor);
                } else {
                    let Some(row) = self.app.view.channels.get(index) else {
                        break;
                    };
                    let cursor = focused && index == self.app.nav.channel_cursor;
                    self.channel_row(&mut pen, &tones, &theme, row, y, w, cursor);
                }
            }
            if total == 0 {
                let words = if home {
                    "No conversations yet"
                } else {
                    "No channels"
                };
                pen.text(
                    R::new(16, top + 4, w - 32, 24),
                    words,
                    &tones.faint,
                    SMALL + 1,
                    false,
                );
            }
            scrollbar(
                &mut pen,
                &tones,
                R::new(w - 6, top, 3, geo.side_rows * geo.side_row),
                total,
                usize::from(geo.side_rows),
                scroll,
            );

            // Who is signed in, at the foot of the column they navigate with.
            let foot = geo.side.height - FOOT;
            pen.fill(R::new(0, foot, w, 1), &tones.line, 0);
            let me = self.app.core.state().me();
            let name = me
                .as_ref()
                .map(|u| u.display_name().to_string())
                .unwrap_or_else(|| "Not signed in".into());
            let colour = tint(&theme, &name);
            pen.fill(R::new(12, foot + 12, 32, 32), &colour.to_hex(), 16);
            pen.centred(
                R::new(12, foot + 12, 32, 32),
                &initials(&name),
                &tones.on(colour),
                13,
                true,
            );
            pen.text(
                R::new(54, foot + 9, w - 66, 20),
                &name,
                &tones.ink,
                LIST,
                true,
            );
            let handle = me.as_ref().map(|u| u.tag()).unwrap_or_default();
            pen.text(
                R::new(54, foot + 28, w - 66, 18),
                &handle,
                &tones.faint,
                SMALL,
                false,
            );

            self.zones.push(Zone::Pane {
                rect: geo.side,
                module: ModuleId::Channels,
            });
            self.zones.push(Zone::List {
                rect: R::new(
                    geo.side.x,
                    geo.side.y + top,
                    w,
                    geo.side_rows * geo.side_row,
                ),
                module: ModuleId::Channels,
                row: geo.side_row,
                step: 1,
            });
            mount(&mut scene, &visual, pen.s, geo.side, density);
        }

        // -- the conversation and the composer -------------------------------
        let body = panels::body(regions.rect_of(ModuleId::Conversation));
        let mut avatars = Vec::new();
        let mut waiting: Vec<(R, bool)> = Vec::new();
        let mut owned: Vec<Rect> = Vec::new();
        let mut images: Vec<Component> = Vec::new();
        let mut visible = HashSet::new();
        let mut budget = 8_000_000;
        let to_pixels = |rect: Rect| {
            R::new(
                geo.chat.x + (rect.x - body.x) * CW,
                geo.chat.y + (rect.y - body.y) * ROW,
                rect.width * CW,
                rect.height * ROW,
            )
        };
        {
            let whole = |p: &Placement| {
                !p.clipped
                    && p.rect.intersection(p.clip) == p.rect
                    && p.rect.intersection(body) == p.rect
            };
            // Avatars go on one layer of their own, round; the rest are
            // pictures in their own right.
            let mut rest = Vec::new();
            for place in &placed {
                if !whole(place) {
                    continue;
                }
                if let Shape::Icon { initials, .. } = &place.shape {
                    owned.push(place.rect);
                    let at = to_pixels(place.rect);
                    let size = at.width.min(at.height);
                    let face = R::new(at.x, at.y + (at.height - size) / 2, size, size);
                    let frame = self.app.chat.anim.frame_of(&place.key);
                    let image = self
                        .app
                        .chat
                        .media
                        .decoded(&place.key)
                        .and_then(|d| still(&d, frame).cloned());
                    avatars.push((face, initials.clone(), image));
                } else {
                    rest.push(place.clone());
                }
            }
            {
                // An open dialogue has the picture slots; what is behind it
                // keeps its places.
                let shown = if open {
                    Vec::new()
                } else {
                    self.media(
                        &mut images,
                        &rest,
                        &|rect| cells(to_pixels(rect)),
                        &mut visible,
                        &mut budget,
                        6,
                    )
                };
                // A picture that has not arrived holds its place as a plate,
                // not as the hatching the cells would have used.
                for (index, place) in rest.iter().enumerate() {
                    if shown.contains(&index) {
                        owned.push(place.rect);
                    } else if !matches!(place.shape, Shape::Emoji { .. })
                        && (open || self.app.chat.media.decoded(&place.key).is_none())
                    {
                        owned.push(place.rect);
                        waiting.push((to_pixels(place.rect), matches!(place.shape, Shape::Play)));
                    }
                }
            }
        }
        {
            let conversing = focus == Some(ModuleId::Conversation);
            let composing = focus == Some(ModuleId::Compose);
            let mut pen = self.card(&tones, geo.main, conversing);
            let w = geo.main.width;
            let (ox, oy) = (geo.main.x, geo.main.y);
            // Before the words in its header, which are looked for first.
            self.zones.push(Zone::Pane {
                rect: geo.main,
                module: ModuleId::Conversation,
            });

            // The header: where this is, and what can be done about it.
            let mut right = w - 12;
            let words = [
                (ModuleId::Conversation, Word::Settings),
                (ModuleId::Conversation, Word::Pins),
                (ModuleId::Conversation, Word::Search),
                (ModuleId::Servers, Word::Forward),
                (ModuleId::Servers, Word::Back),
            ];
            for (module, word) in words {
                let label = word.word();
                let bw = width_of(&label, SMALL, false) + 22;
                if right < bw + 200 {
                    break;
                }
                right -= bw;
                let face = R::new(right, 10, bw, 28);
                self.tool(&mut pen, &tones, face, &label, (ox, oy), module, word);
                right -= 6;
            }
            let location = self.app.view.location.clone();
            let (name, place) = if self.app.showing_inbox() {
                ("Inbox".to_string(), String::new())
            } else {
                match location.split_once(" \u{b7} ") {
                    Some((name, place)) => (name.to_string(), place.to_string()),
                    None => (location, String::new()),
                }
            };
            let room = right.saturating_sub(32);
            let used = pen.text(R::new(20, 0, room, HEAD), &name, &tones.ink, 16, true);
            if !place.is_empty() && room > used + 40 {
                pen.text(
                    R::new(20 + used + 12, 1, room - used - 12, HEAD),
                    &place,
                    &tones.faint,
                    SMALL + 1,
                    false,
                );
            }
            pen.fill(R::new(0, HEAD - 1, w, 1), &tones.line, 0);

            // Somebody with no picture yet is a disc with their initials on.
            for (face, initials, image) in &avatars {
                if image.is_none() {
                    let local = R::new(face.x - ox, face.y - oy, face.width, face.height);
                    let colour = tint(&theme, initials);
                    pen.fill(local, &colour.to_hex(), face.width / 2);
                    pen.centred(local, initials, &tones.on(colour), 13, true);
                }
            }
            for (at, play) in &waiting {
                let local = R::new(at.x - ox, at.y - oy, at.width, at.height);
                pen.fill(local, &tones.raised, 8);
                if *play && at.width >= 40 && at.height >= 40 {
                    let mid = R::new(
                        local.x + local.width / 2 - 20,
                        local.y + local.height / 2 - 20,
                        40,
                        40,
                    );
                    pen.fill(mid, &tones.selected, 20);
                    pen.glyph(mid, "\u{25b6}", &tones.dim, 16);
                }
            }
            let map = flow::flow(
                &mut pen.s,
                (geo.chat.x - ox, geo.chat.y - oy),
                geo.chat.width,
                (geo.chat.x, geo.chat.y),
                &buffer,
                body,
                &flow::Opts {
                    cw: CW,
                    row: ROW,
                    size: TEXT,
                    ground: &ground,
                    code: &code,
                    skip: &owned,
                    caret: None,
                    ends: true,
                    ink: &tones.ink,
                    accent: &tones.accent,
                },
            );
            self.chat_zone = Some(self.zones.len());
            self.zones.push(Zone::Cells(map));

            // The composer: a well the text sits in.
            let well = R::new(
                geo.well.x - ox,
                geo.well.y - oy,
                geo.well.width,
                geo.well.height,
            );
            pen.fill(well, &tones.raised, ROUND);
            if composing {
                pen.ring(well, &tones.accent, ROUND);
            }
            self.zones.push(Zone::Pane {
                rect: geo.well,
                module: ModuleId::Compose,
            });
            let mut right = well.x + well.width - 8;
            for word in [Word::Gif, Word::Emoji, Word::Attach] {
                let label = word.word();
                let bw = width_of(&label, SMALL, false) + 22;
                right -= bw;
                let face = R::new(right, well.y + well.height - 34, bw, 28);
                self.tool(
                    &mut pen,
                    &tones,
                    face,
                    &label,
                    (ox, oy),
                    ModuleId::Compose,
                    word,
                );
                right -= 4;
            }
            let compose_body = panels::body(regions.rect_of(ModuleId::Compose));
            let map = flow::flow(
                &mut pen.s,
                (geo.compose.x - ox, geo.compose.y - oy),
                geo.compose.width,
                (geo.compose.x, geo.compose.y),
                &buffer,
                compose_body,
                &flow::Opts {
                    cw: CW,
                    row: ROW,
                    size: TEXT,
                    ground: &ground,
                    code: &code,
                    skip: &[],
                    caret: self.app.caret.filter(|_| !open),
                    ends: false,
                    ink: &tones.ink,
                    accent: &tones.accent,
                },
            );
            self.zones.push(Zone::Cells(map));
            mount(&mut scene, &visual, pen.s, geo.main, density);

            let stamps: Vec<Stamp> = avatars
                .into_iter()
                .filter_map(|(face, _, image)| {
                    Some(Stamp {
                        rect: R::new(face.x - ox, face.y - oy, face.width, face.height),
                        image: image?,
                        radius: face.width / 2,
                    })
                })
                .collect();
            if !stamps.is_empty() {
                // Every avatar is in the gutter, so the layer is the gutter.
                let left = stamps.iter().map(|s| s.rect.x).min().unwrap_or(0) / UX * UX;
                let right = stamps
                    .iter()
                    .map(|s| s.rect.x + s.rect.width)
                    .max()
                    .unwrap_or(UX)
                    .div_ceil(UX)
                    * UX;
                let strip = R::new(ox + left, oy, right - left, geo.main.height);
                let stamps = stamps
                    .into_iter()
                    .map(|s| Stamp {
                        rect: R::new(s.rect.x - left, s.rect.y, s.rect.width, s.rect.height),
                        ..s
                    })
                    .collect();
                layers.push(("avatars", strip, stamps, Vec::new()));
            }
        }
        scene.components.append(&mut images);

        // -- members ---------------------------------------------------------
        if let Some(card) = geo.members {
            let focused = focus == Some(ModuleId::Members);
            let mut pen = self.card(&tones, card, focused);
            let w = card.width;
            let rows = self.app.view.members.as_deref();
            let count = rows.map_or(0, |rows| {
                rows.iter()
                    .filter(|r| matches!(r, members::Row::Member { .. }))
                    .count()
            });
            let used = pen.text(R::new(16, 0, w - 32, HEAD), "Members", &tones.ink, 16, true);
            if count > 0 {
                pen.text(
                    R::new(16 + used + 10, 1, w - 42 - used, HEAD),
                    &count.to_string(),
                    &tones.faint,
                    SMALL + 1,
                    false,
                );
            }
            pen.fill(R::new(0, HEAD - 1, w, 1), &tones.line, 0);
            let top = HEAD + 8;
            let scroll = self.app.nav.member_scroll;
            match rows {
                Some(rows) if !rows.is_empty() => {
                    for line in 0..geo.member_rows {
                        let index = scroll + usize::from(line);
                        let Some(row) = rows.get(index) else { break };
                        let cursor = focused && index == self.app.nav.member_cursor;
                        member_row(
                            &mut pen,
                            &tones,
                            &theme,
                            row,
                            top + line * MEMBER_ROW,
                            w,
                            cursor,
                        );
                    }
                    scrollbar(
                        &mut pen,
                        &tones,
                        R::new(w - 6, top, 3, geo.member_rows * MEMBER_ROW),
                        rows.len(),
                        usize::from(geo.member_rows),
                        scroll,
                    );
                }
                Some(_) => {
                    pen.text(
                        R::new(16, top + 4, w - 32, 24),
                        "Nobody here",
                        &tones.faint,
                        SMALL + 1,
                        false,
                    );
                }
                None => {
                    let words = if home && self.app.nav.channel.is_none() {
                        "Open a conversation to see who is in it"
                    } else {
                        "No member list here"
                    };
                    pen.text(
                        R::new(16, top + 4, w - 32, 24),
                        words,
                        &tones.faint,
                        SMALL + 1,
                        false,
                    );
                }
            }
            self.zones.push(Zone::Pane {
                rect: card,
                module: ModuleId::Members,
            });
            self.zones.push(Zone::List {
                rect: R::new(card.x, card.y + top, w, geo.member_rows * MEMBER_ROW),
                module: ModuleId::Members,
                row: MEMBER_ROW,
                step: 1,
            });
            mount(&mut scene, &visual, pen.s, card, density);
        }

        // -- the status line -------------------------------------------------
        {
            let mut pen = Pen::new(geo.status.width, geo.status.height, &tones.window);
            let map = flow::flow(
                &mut pen.s,
                (16, (STATUS - ROW) / 2),
                geo.width - 32,
                (16, geo.status.y + (STATUS - ROW) / 2),
                &buffer,
                regions.status,
                &flow::Opts {
                    cw: CW,
                    row: ROW,
                    size: SMALL,
                    ground: &ground,
                    code: &[],
                    skip: &[],
                    caret: None,
                    ends: true,
                    ink: &tones.dim,
                    accent: &tones.accent,
                },
            );
            self.zones.push(Zone::Cells(map));
            mount(&mut scene, &visual, pen.s, geo.status, density);
        }

        // -- pictures that share a layer -------------------------------------
        let mut kept = HashSet::new();
        for (name, at, stamps, notches) in layers {
            if visible.len() + kept.len() >= 8 {
                break;
            }
            let id = format!(
                "cord-{name}-{:x}",
                starcore::graphics::ImageId::of(&(
                    at.width,
                    at.height,
                    density,
                    stamps
                        .iter()
                        .map(|s| (
                            s.rect.x,
                            s.rect.y,
                            s.rect.width,
                            s.rect.height,
                            s.radius,
                            s.image.as_ptr() as usize,
                            s.image.dimensions(),
                        ))
                        .collect::<Vec<_>>(),
                    notches
                        .iter()
                        .map(|n| (n.x, n.y, n.width, n.height))
                        .collect::<Vec<_>>(),
                ))
                .0
            );
            let fresh = self.layers.get(name).is_none_or(|(old, _)| *old != id);
            if fresh {
                let layer = composite(
                    u32::from(at.width),
                    u32::from(at.height),
                    &stamps,
                    &notches,
                    u32::from(density),
                );
                match starcore::terminal_graphics::assets::encode_png(&layer) {
                    Ok(png) => {
                        self.layers.insert(name, (id.clone(), png));
                    }
                    Err(_) => {
                        self.layers.remove(name);
                        continue;
                    }
                }
            }
            if let Some((id, png)) = self.layers.get(name) {
                if png.len() <= budget {
                    budget -= png.len();
                    kept.insert(name);
                    scene.components.push(Component::Image {
                        rect: cells(at),
                        id: id.clone(),
                        png: Some(png.clone()),
                        scale: ImageScale::Smooth,
                        zoom: 100,
                    });
                }
            }
        }
        self.layers.retain(|name, _| kept.contains(name));

        // -- whatever is open over all of it ---------------------------------
        if let (true, Some(over)) = (open, over_buffer) {
            self.overlay(
                &mut scene,
                &visual,
                &tones,
                &geo,
                &over,
                &ground,
                &code,
                overlay_placed,
                &mut visible,
                &mut budget,
                kept.len(),
            );
        }
        self.recycle_images(&visible);
        self.placements = scene.placements.clone();
        Some(scene)
    }

    fn modal_bits(&self) -> u16 {
        let over = &self.app.over;
        u16::from(over.help)
            | (u16::from(over.confirm.is_some()) << 1)
            | (u16::from(over.quick.is_some()) << 2)
            | (u16::from(over.settings.is_some()) << 3)
            | (u16::from(over.picker.is_some()) << 4)
            | (u16::from(over.viewer.is_some()) << 5)
            | (u16::from(over.search.is_some()) << 6)
            | (u16::from(over.attach.is_some()) << 7)
            | (u16::from(over.menu.is_some()) << 8)
    }

    fn card(&self, tones: &Tones, at: R, focused: bool) -> Pen {
        let mut pen = Pen::new(at.width, at.height, &tones.window);
        let whole = R::new(0, 0, at.width, at.height);
        pen.fill(whole, &tones.card, ROUND);
        if focused {
            pen.ring(whole, &tones.accent, ROUND);
        }
        pen
    }

    /// A word in a header: a small button, and the zone that presses it.
    #[allow(clippy::too_many_arguments)]
    fn tool(
        &mut self,
        pen: &mut Pen,
        tones: &Tones,
        face: R,
        label: &str,
        (ox, oy): (u16, u16),
        module: ModuleId,
        word: Word,
    ) {
        pen.fill(face, &tones.selected, 7);
        pen.centred(face, label, &tones.dim, SMALL, false);
        self.zones.push(Zone::Word {
            rect: R::new(ox + face.x, oy + face.y, face.width, face.height),
            module,
            word,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn channel_row(
        &self,
        pen: &mut Pen,
        tones: &Tones,
        theme: &Theme,
        row: &channels::Row,
        y: u16,
        w: u16,
        cursor: bool,
    ) {
        match row {
            channels::Row::Category {
                name, collapsed, ..
            } => {
                if cursor {
                    pen.fill(R::new(8, y + 1, w - 16, CHANNEL_ROW - 2), &tones.raised, 7);
                }
                let arrow = if *collapsed { "\u{25b8}" } else { "\u{25be}" };
                pen.glyph(
                    R::new(8, y + 6, 16, CHANNEL_ROW - 6),
                    arrow,
                    &tones.faint,
                    14,
                );
                pen.text(
                    R::new(26, y + 6, w - 42, CHANNEL_ROW - 6),
                    &name.to_uppercase(),
                    &tones.faint,
                    TINY,
                    true,
                );
            }
            channels::Row::Channel {
                id,
                name,
                kind,
                unread,
                mentions,
                muted,
                nested,
            } => {
                let open = Some(*id) == self.app.nav.channel;
                if open {
                    pen.fill(
                        R::new(8, y + 1, w - 16, CHANNEL_ROW - 2),
                        &tones.selected,
                        7,
                    );
                } else if cursor {
                    pen.fill(R::new(8, y + 1, w - 16, CHANNEL_ROW - 2), &tones.raised, 7);
                }
                if cursor {
                    pen.fill(R::new(8, y + 8, 3, CHANNEL_ROW - 16), &tones.accent, 2);
                }
                let loud = (*unread || *mentions > 0) && !*muted;
                if loud && !open {
                    pen.fill(R::new(1, y + 13, 5, 6), &tones.ink, 3);
                }
                let indent = if *nested { 20 } else { 16 };
                let ink = if open || loud {
                    &tones.ink
                } else if *muted {
                    &tones.faint
                } else {
                    &tones.dim
                };
                let mut room = w - indent - 22 - 12;
                if *mentions > 0 {
                    let count = (*mentions).min(99).to_string();
                    let bw = 18 + 6 * (count.len() as u16 - 1);
                    let badge = R::new(w - 16 - bw, y + 8, bw, 16);
                    pen.fill(badge, &tones.alert, 8);
                    pen.centred(badge, &count, &tones.on(theme.error), 10, true);
                    room = room.saturating_sub(bw + 8);
                }
                pen.centred(
                    R::new(indent, y, 18, CHANNEL_ROW),
                    &channels::sigil(*kind).to_string(),
                    &tones.faint,
                    16,
                    false,
                );
                pen.text(
                    R::new(indent + 22, y, room, CHANNEL_ROW),
                    name,
                    ink,
                    LIST,
                    loud,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dm_row(
        &self,
        pen: &mut Pen,
        tones: &Tones,
        theme: &Theme,
        row: &dms::Row,
        y: u16,
        w: u16,
        cursor: bool,
    ) {
        let (name, presence, open, loud, mentions, muted) = match row {
            dms::Row::Section { label } => {
                pen.text(
                    R::new(16, y + 12, w - 32, DM_ROW - 12),
                    &label.to_uppercase(),
                    &tones.faint,
                    TINY,
                    true,
                );
                return;
            }
            dms::Row::Dm {
                id,
                title,
                presence,
                unread,
                mentions,
                muted,
                ..
            } => (
                title,
                *presence,
                Some(*id) == self.app.nav.channel,
                (*unread || *mentions > 0) && !*muted,
                *mentions,
                *muted,
            ),
            dms::Row::Friend { name, presence, .. } => (name, *presence, false, false, 0, false),
        };
        if open {
            pen.fill(R::new(8, y + 1, w - 16, DM_ROW - 2), &tones.selected, 8);
        } else if cursor {
            pen.fill(R::new(8, y + 1, w - 16, DM_ROW - 2), &tones.raised, 8);
        }
        if cursor {
            pen.fill(R::new(8, y + 10, 3, DM_ROW - 20), &tones.accent, 2);
        }
        let ground = if open {
            &tones.selected
        } else if cursor {
            &tones.raised
        } else {
            &tones.card
        };
        person(
            pen,
            tones,
            theme,
            R::new(18, y + 6, 28, 28),
            name,
            presence,
            ground,
        );
        let ink = if open || loud {
            &tones.ink
        } else if muted {
            &tones.faint
        } else {
            &tones.dim
        };
        let mut room = w - 56 - 16;
        if mentions > 0 {
            let count = mentions.min(99).to_string();
            let bw = 18 + 6 * (count.len() as u16 - 1);
            let badge = R::new(w - 16 - bw, y + 12, bw, 16);
            pen.fill(badge, &tones.alert, 8);
            pen.centred(badge, &count, &tones.on(theme.error), 10, true);
            room = room.saturating_sub(bw + 8);
        } else if loud {
            pen.fill(R::new(w - 24, y + 16, 8, 8), &tones.ink, 4);
            room = room.saturating_sub(16);
        }
        pen.text(R::new(56, y, room, DM_ROW), name, ink, LIST, loud);
    }

    /// Send a pointer to whatever is under it. Coordinates are window pixels.
    pub(super) fn wide_pointer(
        &mut self,
        action: &str,
        button: u8,
        px: u32,
        py: u32,
        modifiers: u8,
    ) {
        use starcore::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let density = u32::from(self.density.max(1));
        let (px, py) = (
            (px / density).min(u32::from(u16::MAX)) as u16,
            (py / density).min(u32::from(u16::MAX)) as u16,
        );
        let Some(kind) = super::mouse_kind(action, button) else {
            return;
        };
        let full = self.over_area;
        let send = |app: &mut super::App, (column, row): (u16, u16)| {
            app.handle_mouse(
                MouseEvent {
                    kind,
                    column,
                    row,
                    modifiers: KeyModifiers::from_bits_truncate(modifiers),
                },
                full,
            );
        };
        if self.app.over.open() {
            let cell = match &self.over_map {
                Some(map) if map.contains(px, py) => map.cell(px, py),
                _ => (
                    (px / CW).min(full.width.saturating_sub(1)),
                    (py / ROW).min(full.height.saturating_sub(1)),
                ),
            };
            send(&mut self.app, cell);
            return;
        }
        // A drag belongs to whatever it started on, wherever it has got to.
        if matches!(kind, MouseEventKind::Drag(_) | MouseEventKind::Up(_)) {
            if let Some(Zone::Cells(map)) = self.chat_zone.and_then(|i| self.zones.get(i)) {
                send(&mut self.app, map.cell(px, py));
            }
            return;
        }
        let Some(regions) = self.app.layout.last.clone() else {
            return;
        };
        let pressed = kind == MouseEventKind::Down(MouseButton::Left);
        for zone in self.zones.iter().rev() {
            match zone {
                Zone::Cells(map) if map.contains(px, py) => {
                    let cell = map.cell(px, py);
                    send(&mut self.app, cell);
                    return;
                }
                Zone::Word { rect, module, word } if rect.contains(px, py) => {
                    if pressed {
                        self.app.word_click(*module, *word);
                    }
                    return;
                }
                Zone::List {
                    rect,
                    module,
                    row,
                    step,
                } if rect.contains(px, py) => {
                    let body = panels::body(regions.rect_of(*module));
                    let line = (py - rect.y) / (*row).max(1) * *step;
                    if line < body.height {
                        send(&mut self.app, (body.x, body.y + line));
                    }
                    return;
                }
                Zone::Pane { rect, module } if rect.contains(px, py) => {
                    if pressed {
                        self.app.focus_module(*module);
                    } else if matches!(kind, MouseEventKind::ScrollDown | MouseEventKind::ScrollUp)
                    {
                        let body = panels::body(regions.rect_of(*module));
                        send(&mut self.app, (body.x, body.y));
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn overlay(
        &mut self,
        scene: &mut Scene,
        visual: &Visual,
        tones: &Tones,
        geo: &Geo,
        over: &Buffer,
        ground: &[Color],
        code: &[Color],
        placed: Vec<Placement>,
        visible: &mut HashSet<MediaKey>,
        budget: &mut usize,
        layers: usize,
    ) {
        // The dialogue is whatever the overlay drew, and nothing else in its
        // grid was touched.
        let blank = starcore::ratatui::buffer::Cell::default();
        let mut bounds: Option<Rect> = None;
        for y in over.area.y..over.area.bottom() {
            for x in over.area.x..over.area.right() {
                if over[(x, y)] != blank {
                    let cell = Rect::new(x, y, 1, 1);
                    bounds = Some(bounds.map_or(cell, |r| r.union(cell)));
                }
            }
        }
        let Some(rect) = bounds else { return };
        let at = R::new(
            rect.x * CW,
            rect.y * ROW,
            rect.width * CW,
            rect.height * ROW,
        );
        if at.x + at.width > geo.width || at.y + at.height > geo.height {
            return;
        }
        let panel = tones.card_rgb.mix(tones.fg_rgb, 0.04).to_hex();
        let mut pen = Pen::new(at.width, at.height, &tones.card);
        let whole = R::new(0, 0, at.width, at.height);
        pen.fill(whole, &panel, 12);
        pen.ring(whole, &tones.line, 12);
        // What a border row says besides being a border: a title, a hint.
        let boxed = |c: char| ('\u{2500}'..='\u{257f}').contains(&c);
        let framed =
            rect.width > 2 && rect.height > 2 && over[(rect.x, rect.y)].symbol().chars().all(boxed);
        let inner = if framed {
            Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2)
        } else {
            rect
        };
        if framed {
            for (line, y, bold) in [
                (rect.y, 0, true),
                (rect.bottom() - 1, at.height - ROW, false),
            ] {
                let words: String = (rect.x..rect.right())
                    .map(|x| over[(x, line)].symbol())
                    .filter(|s| !s.chars().any(boxed))
                    .collect();
                let colour = if bold { &tones.ink } else { &tones.faint };
                pen.text(
                    R::new(16, y, at.width.saturating_sub(32), ROW),
                    words.trim(),
                    colour,
                    SMALL,
                    bold,
                );
            }
        }
        let owned: Vec<Rect> = placed
            .iter()
            .filter(|p| !p.clipped && p.rect.intersection(p.clip) == p.rect)
            .map(|p| p.rect)
            .collect();
        let origin = ((inner.x - rect.x) * CW, (inner.y - rect.y) * ROW);
        let map = flow::flow(
            &mut pen.s,
            origin,
            inner.width * CW,
            (at.x + origin.0, at.y + origin.1),
            over,
            inner,
            &flow::Opts {
                cw: CW,
                row: ROW,
                size: LIST,
                ground,
                code,
                skip: &owned,
                caret: None,
                ends: false,
                ink: &tones.ink,
                accent: &tones.accent,
            },
        );
        self.over_map = Some(map);
        scene.components.push(Component::Menu { rect: cells(at) });
        mount(scene, visual, pen.s, at, geo.density);
        let mut images = Vec::new();
        self.media(
            &mut images,
            &placed,
            &|r| cells(R::new(r.x * CW, r.y * ROW, r.width * CW, r.height * ROW)),
            visible,
            budget,
            8usize.saturating_sub(layers),
        );
        scene.components.append(&mut images);
    }
}

/// A disc with somebody's initials on, and whether they are about.
fn person(
    pen: &mut Pen,
    tones: &Tones,
    theme: &Theme,
    face: R,
    name: &str,
    presence: PresenceStatus,
    ground: &str,
) {
    let colour = tint(theme, name);
    pen.fill(face, &colour.to_hex(), face.width / 2);
    let size = if face.width >= 28 { 12 } else { 10 };
    pen.centred(face, &initials(name), &tones.on(colour), size, true);
    let dot = face.width * 3 / 8;
    let at = R::new(
        face.x + face.width - dot + 2,
        face.y + face.height - dot + 2,
        dot,
        dot,
    );
    pen.fill(
        R::new(at.x - 2, at.y - 2, dot + 4, dot + 4),
        ground,
        (dot + 4) / 2,
    );
    let lit = dms::presence_colour(theme, presence).to_hex();
    pen.fill(at, &lit, dot / 2);
    if matches!(
        presence,
        PresenceStatus::Offline | PresenceStatus::Invisible
    ) && dot > 6
    {
        pen.fill(
            R::new(at.x + 3, at.y + 3, dot - 6, dot - 6),
            ground,
            (dot - 6) / 2,
        );
    }
}

fn member_row(
    pen: &mut Pen,
    tones: &Tones,
    theme: &Theme,
    row: &members::Row,
    y: u16,
    w: u16,
    cursor: bool,
) {
    match row {
        members::Row::Group { label, count } => {
            pen.text(
                R::new(16, y + 8, w - 32, MEMBER_ROW - 8),
                &format!("{} \u{2014} {count}", label.to_uppercase()),
                &tones.faint,
                TINY,
                true,
            );
        }
        members::Row::Member {
            name,
            presence,
            colour,
            bot,
        } => {
            if cursor {
                pen.fill(R::new(8, y + 1, w - 16, MEMBER_ROW - 2), &tones.raised, 7);
                pen.fill(R::new(8, y + 8, 3, MEMBER_ROW - 16), &tones.accent, 2);
            }
            let ground = if cursor { &tones.raised } else { &tones.card };
            person(
                pen,
                tones,
                theme,
                R::new(18, y + 4, 24, 24),
                name,
                *presence,
                ground,
            );
            let away = matches!(
                presence,
                PresenceStatus::Offline | PresenceStatus::Invisible
            );
            let ink = if away {
                tones.faint.clone()
            } else if *colour != 0 {
                Rgb::new((*colour >> 16) as u8, (*colour >> 8) as u8, *colour as u8).to_hex()
            } else {
                tones.dim.clone()
            };
            let room = w - 52 - 16 - if *bot { 36 } else { 0 };
            let used = pen.text(R::new(52, y, room, MEMBER_ROW), name, &ink, LIST, false);
            if *bot {
                let tag = R::new(52 + used + 6, y + 9, 30, 14);
                pen.fill(tag, &tones.selected, 4);
                pen.centred(tag, "APP", &tones.dim, 9, true);
            }
        }
    }
}

/// A thumb for a list longer than its column. Not a control: the wheel and
/// the keys scroll, and this says how far.
fn scrollbar(pen: &mut Pen, tones: &Tones, track: R, total: usize, visible: usize, scroll: usize) {
    if total <= visible || visible == 0 || track.height < 16 {
        return;
    }
    let height = ((usize::from(track.height) * visible / total) as u16).max(16);
    let travel = track.height - height;
    let most = total - visible;
    let y = track.y + (usize::from(travel) * scroll.min(most) / most) as u16;
    pen.fill(R::new(track.x, y, track.width, height), &tones.line, 2);
}

/// Put a surface on the lattice at its own size.
fn mount(scene: &mut Scene, visual: &Visual, surface: Surface, at: R, density: u16) {
    let Ok(surface) = surface.at_density(density) else {
        return;
    };
    if visual
        .mount(scene, surface, at.x * density, at.y * density)
        .is_err()
    {
        return;
    }
    let source = cells(at);
    if let Some(Component::Surface { rect, .. }) = scene.components.last_mut() {
        *rect = source;
    }
    if let Some(placement) = scene.placements.last_mut() {
        placement.source = source;
    }
}
pub(in crate::ui::app::native) mod dock;

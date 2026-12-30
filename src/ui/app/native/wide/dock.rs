//! Thread First uses physical pixels throughout. The scene lattice only
//! addresses image assets. Text and hit rectangles share the same coordinates.
mod art;
mod controls;
mod selection;
mod timeline;
mod video;
use selection::Source;
mod subscriptions;
use super::*;
use crate::discord::snowflake::{ChannelId, MessageId};
use crate::ui::app::{App, ExternalKind, Kind};
use crate::ui::panels::{chat, composer};
use starcore::crossterm::event::{KeyCode as K, KeyModifiers as M};
use starcore::terminal_graphics::protocol::Input;

const BG: &str = "#16181a";
const PANEL: &str = "#1e2124";
const LINE: &str = "#373e44";
const FIELD: &str = "#141618";
const DIM: &str = "#a0acb6";
const INK: &str = "#e6e9ed";
const LILAC: &str = "#c8afff";
const MINT: &str = "#97e4d3";
const SEL: &str = "#272634";

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Servers,
    ToggleList,
    Guild(usize),
    Channel(ChannelId),
    Friend(usize),
    Fold,
    Search,
    Unread,
    Add,
    Compose,
    Attach,
    Emoji,
    Send,
    Up,
    Down,
    Message(MessageId),
    Video(MessageId, String, video::Action),
    MediaTitle(MessageId, String),
    File(MessageId, String, ExternalKind),
    Drop(usize),
}
#[derive(Default)]
pub(in crate::ui::app::native) struct Dock {
    video: video::Video,
    pressed: Option<(u16, u16, Target)>,
    strip: subscriptions::Strip,
    menu: Option<(u16, u16, ChannelId)>,
    folded: bool,
    servers: bool,
    last_guild: Option<crate::discord::snowflake::GuildId>,
    searching: bool,
    query: String,
    unread: bool,
    top: usize,
    cursor: usize,
    rows: Vec<Target>,
    count: usize,
    list_y: u16,
    channel: Option<ChannelId>,
    scroll: i32,
    limit: i32,
    hits: Vec<(R, Target)>,
    measured: std::collections::HashMap<MessageId, Bubble>,
    reveal: Option<MessageId>,
    last_selected: Option<MessageId>,
    selection: selection::Selection,
}
impl Dock {
    pub(in crate::ui::app::native) fn copied(&mut self) -> Option<String> {
        self.selection.clipboard.take()
    }
    pub(in crate::ui::app::native) fn reading(&self) -> bool {
        !self.searching && self.scroll == 0 && !self.servers
    }
    fn reset(&mut self) {
        self.top = 0;
        self.cursor = 0;
    }
    fn activate(&mut self, app: &mut App, t: Target) {
        use Target::*;
        match t {
            Fold => {
                self.folded = !self.folded;
                self.searching = false;
            }
            Servers => {
                self.servers = !self.servers;
                self.unread = false;
                self.folded = false;
                self.query.clear();
                self.reset();
                self.searching = true;
            }
            ToggleList => {
                let index = if let Some(id) = app.nav.guild {
                    self.last_guild = Some(id);
                    app.view.guilds.iter().position(|g| g.id.is_none())
                } else {
                    app.view
                        .guilds
                        .iter()
                        .position(|g| g.id.is_some() && g.id == self.last_guild)
                        .or_else(|| app.view.guilds.iter().position(|g| g.id.is_some()))
                };
                if let Some(i) = index {
                    self.folded = false;
                    self.unread = false;
                    self.activate(app, Guild(i));
                } else {
                    app.note("No servers available");
                }
            }
            Guild(i) => {
                self.last_guild = app.nav.guild.or(self.last_guild);
                app.select_guild(i);
                self.servers = false;
                self.query.clear();
                self.reset();
                self.searching = true;
            }
            Channel(id) => {
                self.last_guild = app.nav.guild.or(self.last_guild);
                self.servers = false;
                app.open_channel(id);
                self.searching = false;
                self.scroll = 0;
            }
            Friend(i) => {
                app.nav.dm_cursor = i;
                app.focus_module(ModuleId::Channels);
                app.activate();
                self.searching = false;
            }
            Search => self.searching = true,
            Unread => {
                self.unread = !self.unread;
                self.reset();
            }
            Add => app.open_quick(),
            Compose => {
                self.searching = false;
                app.focus_module(ModuleId::Compose);
            }
            Attach => app.open_attach(),
            Emoji => app.open_picker(Kind::Emoji),
            Send => {
                if let composer::Mode::Edit { id, .. } = app.composer.mode {
                    app.save_edit(id)
                } else {
                    app.send()
                }
                self.scroll = 0;
            }
            Up => self.scroll = self.limit,
            Down => self.scroll = 0,
            Message(id) => {
                self.searching = false;
                app.focus_module(ModuleId::Conversation);
                app.chat.select(id);
            }
            MediaTitle(_, url) => self.selection.clipboard = Some(url),
            Video(id, url, action) => self.video.click(app, id, url, action),
            File(id, url, kind) => app.attachment_clicked(id, url, kind, true),
            Drop(i) => app.composer.drop_attachment(i),
        }
    }
    fn key(&mut self, app: &mut App, k: K, m: M) -> bool {
        if self.selection_key(app, k, m) {
            return true;
        }
        if let Some((_, _, id)) = self.menu.take() {
            if k == K::Enter {
                self.strip.toggle(id, app);
            }
            return true;
        }
        if m == M::ALT {
            match k {
                K::Char('l') => self.activate(app, Target::Fold),
                K::Char('1') => {
                    self.servers = false;
                    self.activate(app, Target::Servers);
                }
                K::Char('2') => {
                    self.servers = false;
                    self.folded = false;
                    self.searching = true;
                    self.reset();
                }
                _ => {
                    self.searching = false;
                    return false;
                }
            }
            return true;
        }
        if k == K::Char('f') && m == M::CONTROL {
            self.folded = false;
            self.searching = true;
            return true;
        }
        if self.searching {
            match k {
                K::Esc => {
                    self.query.clear();
                    self.searching = false;
                    self.servers = false;
                    self.reset();
                }
                K::Down => self.cursor = (self.cursor + 1).min(self.rows.len().saturating_sub(1)),
                K::Up => self.cursor = self.cursor.saturating_sub(1),
                K::Enter => {
                    if let Some(t) = self.rows.get(self.cursor).cloned() {
                        self.activate(app, t)
                    }
                }
                K::Backspace => {
                    self.query.pop();
                    self.reset();
                }
                K::Char(c) if !m.intersects(M::CONTROL | M::ALT) => {
                    if self.query.len() < 256 {
                        self.query.push(c);
                        self.reset();
                    }
                }
                K::Tab => self.activate(app, Target::Compose),
                _ => return false,
            }
            self.top = self
                .top
                .min(self.cursor)
                .max((self.cursor + 1).saturating_sub(self.count.max(1)));
            return true;
        }
        match k {
            K::PageUp => {
                self.scroll =
                    (self.scroll + i32::from(self.list_y.saturating_sub(180))).min(self.limit)
            }
            K::PageDown => {
                self.scroll = (self.scroll - i32::from(self.list_y.saturating_sub(180))).max(0)
            }
            K::End if app.layout.focus() == ModuleId::Conversation => self.scroll = 0,
            K::Home if app.layout.focus() == ModuleId::Conversation => self.scroll = self.limit,
            _ => return false,
        }
        true
    }
}

impl Native {
    pub(in crate::ui::app::native) fn dock_input(&mut self, input: &Input) -> bool {
        let d = self.dock.as_mut().unwrap();
        let app = &mut self.app;
        match input {
            Input::Key { code, modifiers } => {
                app.set_terminal_focus(true);
                super::super::key_code(code)
                    .is_some_and(|k| d.key(app, k, M::from_bits_truncate(*modifiers)))
            }
            Input::Paste { text } if d.searching => {
                d.query.extend(
                    text.chars()
                        .filter(|c| !c.is_control())
                        .take(256usize.saturating_sub(d.query.len())),
                );
                d.reset();
                true
            }
            Input::CancelPointer => {
                d.pressed = None;
                d.video.pointer = None;
                d.selection.cancel();
                true
            }
            Input::Paste { .. } => {
                if app.layout.focus() == ModuleId::Compose {
                    d.replace_selected(app);
                }
                false
            }
            Input::Pointer {
                action,
                button,
                pixel,
                x,
                y,
                ..
            } => {
                let v = self.viewport;
                let [x, y] = pixel.unwrap_or([
                    u32::from(*x) * v.width / u32::from(v.columns),
                    u32::from(*y) * v.height / u32::from(v.rows),
                ]);
                if x >= v.width || y >= v.height {
                    return true;
                }
                let (x, y) = (x as u16, y as u16);
                d.video.pointer = Some((x, y));
                if action == "drag" || action == "up" {
                    if *button == 0 {
                        if let Some((sx, sy, t)) = d.pressed.take() {
                            if sx.abs_diff(x) <= 3 && sy.abs_diff(y) <= 3 {
                                if action == "drag" {
                                    d.pressed = Some((sx, sy, t))
                                } else if d
                                    .hits
                                    .iter()
                                    .any(|(r, target)| *target == t && r.contains(x, y))
                                {
                                    d.activate(app, t)
                                }
                            }
                            return true;
                        }
                        d.selection.motion(x, y, action == "up", app, &d.measured);
                        if let Some((id, url)) = d.selection.link.take() {
                            let target = d.hits.iter().find_map(|(_, t)| match t {
                                Target::Video(m, u, video::Action::Card)
                                    if *m == id && *u == url =>
                                {
                                    Some(u.clone())
                                }
                                _ => None,
                            });
                            if let Some(target) = target {
                                d.video.click(app, id, target, video::Action::Play)
                            } else if matches!(
                                timeline::site(&url),
                                Some(timeline::Site::TikTok | timeline::Site::YouTube)
                            ) {
                                d.video.click(app, id, url, video::Action::Window)
                            } else {
                                app.open_elsewhere(url, ExternalKind::Link)
                            }
                        }
                    }
                    return true;
                }
                if (40..68).contains(&y) && d.strip.height() > 0 && action.starts_with("scroll_") {
                    d.strip
                        .scroll(matches!(action.as_str(), "scroll_up" | "scroll_left"));
                    return true;
                }
                if action == "scroll_up" || action == "scroll_down" {
                    let up = action == "scroll_up";
                    if y >= d.list_y {
                        d.top = d
                            .top
                            .saturating_add_signed(if up { -3 } else { 3 })
                            .min(d.rows.len().saturating_sub(d.count));
                    } else {
                        d.scroll = (d.scroll + if up { 72 } else { -72 }).clamp(0, d.limit);
                        if up && d.scroll == d.limit {
                            if let Some(id) = app.nav.channel {
                                if app
                                    .core
                                    .state()
                                    .messages(id)
                                    .is_some_and(|store| store.has_older() && !store.loading())
                                {
                                    app.core.send(crate::discord::Command::LoadOlder(id));
                                }
                            }
                        }
                    }
                } else if action == "down" {
                    d.pressed = None;
                    app.set_terminal_focus(true);
                    if d.popup_click(app, x, y, *button) {
                        return true;
                    }
                    if let Some((mx, my, id)) = d.menu.take() {
                        if *button == 0 && R::new(mx, my, 144, 32).contains(x, y) {
                            d.strip.toggle(id, app);
                        }
                        return true;
                    }
                    if let Some((_, t)) = d
                        .hits
                        .iter()
                        .rev()
                        .find(|(r, target)| {
                            // The metadata header opens the menu on tap. Keep primary
                            // clicks on the title itself routed to the underlying player.
                            r.contains(x, y)
                                && (!matches!(target, Target::MediaTitle(..))
                                    || *button == 1
                                    || y < r.y + 24)
                        })
                        .cloned()
                    {
                        if let Target::MediaTitle(id, url) = t {
                            if matches!(*button, 0 | 1) {
                                d.selection.context(Source::Bubble(id), Some(url), x, y, v);
                            }
                        } else if *button == 0 {
                            match t {
                                Target::Compose => d.selection.begin(Source::Draft, x, y, app),
                                Target::Message(id) => {
                                    d.selection.begin(Source::Bubble(id), x, y, app)
                                }
                                _ => d.selection.reset(),
                            }
                            if matches!(t, Target::File(..) | Target::Video(..)) {
                                d.pressed = Some((x, y, t))
                            } else {
                                d.activate(app, t)
                            }
                        } else if *button == 1 && t == Target::Compose {
                            d.selection.context(Source::Draft, None, x, y, v);
                        } else if let (
                            1,
                            Target::Message(id) | Target::Video(id, ..) | Target::File(id, ..),
                        ) = (*button, &t)
                        {
                            let link = match &t {
                                Target::Video(_, url, _) | Target::File(_, url, _) => {
                                    Some(url.clone())
                                }
                                _ => None,
                            };
                            d.selection.context(Source::Bubble(*id), link, x, y, v);
                        } else if let (1, Target::Channel(id)) = (*button, &t) {
                            if app
                                .core
                                .state()
                                .channel(*id)
                                .is_some_and(|c| c.guild_id.is_some())
                            {
                                d.menu = Some((
                                    x.min(v.width as u16 - 152).max(8),
                                    y.min(v.height as u16 - 32).max(8),
                                    *id,
                                ));
                            }
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(in crate::ui::app::native) fn dock_scene(&mut self, v: Viewport) -> Scene {
        let visual = self.visual();
        // STAR/PORT accepts only scenes matching the entire requested viewport.
        let grid = v;
        let mut scene = visual.scene(grid);
        scene.background = "#191c1e".into();
        self.revision = self.revision.wrapping_add(1);
        scene.revision = self.revision;
        if v.width < 220 || v.height < 320 {
            let dock = self.dock.as_mut().unwrap();
            dock.hits.clear();
            dock.video = Default::default();
            return scene;
        }
        let (w, h) = (v.width as u16 - 16, v.height as u16);
        let d = self.dock.as_mut().unwrap();
        let app = &mut self.app;
        let old = std::mem::take(&mut d.hits);
        d.selection.frame();
        if d.channel != app.nav.channel {
            d.selection.reset();
            d.video = Default::default();
            d.pressed = None;
            d.channel = app.nav.channel;
            d.scroll = 0;
        }
        let footer = h - 40;
        d.list_y = footer
            - if d.folded {
                32
            } else {
                (h / 3).clamp(112, 264)
            };
        let mut p = Pen::new(w, h - 8, BG);
        let list = d.list_y - 8;
        let compose = list - 72;
        let mut places = vec![];
        app.chat.media.begin_frame();
        d.strip.refresh(app);
        d.video.tick();
        d.thread(app, &mut p, w, compose, &mut places);
        d.video.finish_layout();
        d.composer(app, &mut p, w, compose);
        d.list(app, &mut p, w, list, footer - 8, &mut places);
        d.footer(app, &mut p, w, footer - 8);
        if let Some((x, y, id)) = d.menu {
            let r = R::new(x - 8, y - 8, 144, 32);
            p.fill(r, SEL, 0);
            p.ring(r, LINE, 0);
            p.centred(r, d.strip.label(id), LILAC, 13, true);
            places.retain(|place| !place.rect.intersects(Rect::new(x, y, 144, 32)));
        }
        d.selection.paint(&mut p, &mut places);
        // Keep the chrome visible even when a long thread contains many authors.
        places.sort_by_key(|place| {
            if place.rect.y < 128 {
                0
            } else if place.rect.y < d.list_y && place.rect.width > 32 {
                1
            } else if place.rect.y >= d.list_y {
                2
            } else {
                3
            }
        });
        app.chat
            .anim
            .set_visible(places.iter().map(|place| place.key.clone()).collect());
        app.finish_pictures();
        for (r, _) in &mut d.hits {
            r.x += 8;
            r.y += 8;
        }
        if d.hits != old {
            self.interaction = self.interaction.wrapping_add(1);
        }
        scene.interaction = self.interaction;
        if visual.mount(&mut scene, p.s, 8, 8).is_err() {
            return scene;
        }
        // Isolate each asset in a separate source region. CORE mounts it at
        // the exact pixel target, even on a fractional display scale.
        let source = Cells {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        };
        scene.placements[0].source = source;
        if let Component::Surface { rect, .. } = &mut scene.components[0] {
            *rect = source;
        }
        // CORE allows 16 placements including the surface, but only eight
        // distinct preview IDs. Repeated icons can share a preview.
        let placement_cap = (usize::from(v.columns) * usize::from(v.rows) - 1).min(15);
        let popup = d.selection.popup_open();
        let video = d
            .video
            .image()
            .filter(|_| !popup)
            .filter(|_| placement_cap > 0)
            .map(|(r, png)| (r, png.clone()));
        let overlay = d
            .video
            .overlay
            .take()
            .filter(|_| !popup)
            .filter(|_| placement_cap > usize::from(video.is_some()));
        let image_slots = placement_cap - usize::from(overlay.is_some());
        let reserved = usize::from(video.is_some());
        let shown = self.media(
            &mut scene.components,
            &places,
            &|_| source,
            &mut HashSet::new(),
            &mut 6_000_000,
            image_slots.min(8) - reserved,
        );
        scene.components.truncate(image_slots + 1 - reserved);
        for (i, index) in shown.into_iter().take(image_slots - reserved).enumerate() {
            let r = places[index].rect;
            let slot = Cells {
                x: (i as u16 + 1) % v.columns,
                y: (i as u16 + 1) / v.columns,
                ..source
            };
            if let Component::Image { rect, .. } = &mut scene.components[i + 1] {
                *rect = slot;
            }
            scene
                .placements
                .push(starcore::terminal_graphics::placement::Placement::new(
                    slot,
                    R::new(r.x, r.y, r.width, r.height),
                ));
        }
        if let Some((target, png)) = video {
            let i = scene.components.len() as u16;
            let rect = Cells {
                x: i % v.columns,
                y: i / v.columns,
                ..source
            };
            scene.components.push(Component::Image {
                rect,
                id: format!("cord-video-{:x}", starcore::graphics::ImageId::of(&png).0),
                png: Some(png),
                scale: ImageScale::Smooth,
                zoom: 100,
            });
            scene
                .placements
                .push(starcore::terminal_graphics::placement::Placement::new(
                    rect, target,
                ));
        }
        // A single native surface sits above both thumbnails and playing
        // frames. Hovering never consumes another preview ID or re-encodes art.
        if let Some((target, surface)) = overlay {
            let i = scene.components.len() as u16;
            let rect = Cells {
                x: i % v.columns,
                y: i / v.columns,
                ..source
            };
            scene.components.push(Component::Surface { rect, surface });
            scene
                .placements
                .push(starcore::terminal_graphics::placement::Placement::new(
                    rect, target,
                ));
        }
        scene
    }
}

fn bar(p: &mut Pen, w: u16, y: u16, start: u16, end: u16) {
    p.fill(R::new(0, y, w, 32), "#25292d", 0);
    p.fill(R::new(0, y, w, 1), LINE, 0);
    for x in (start..end).step_by(4) {
        if p.s.nodes.len() > 3650 {
            break;
        }
        for dy in [12, 16, 20] {
            p.fill(R::new(x, y + dy, 1, 1), "#555c63", 0);
        }
    }
}
fn avatar(p: &mut Pen, name: &str, y: u16, size: u16) {
    p.fill(R::new(12, y, size, size), "#333044", 0);
    p.centred(R::new(12, y, size, size), &initials(name), LILAC, 11, true);
}
fn right(p: &mut Pen, x: u16, y: u16, text: &str, c: &str) {
    let n = width_of(text, 11, false).min(x);
    p.text(R::new(x - n, y, n, 18), text, c, 11, false);
}
impl Dock {
    fn list(
        &mut self,
        app: &mut App,
        p: &mut Pen,
        w: u16,
        y: u16,
        end: u16,
        places: &mut Vec<Placement>,
    ) {
        p.fill(R::new(0, y, w, end - y), PANEL, 0);
        bar(p, w, y, 126, w - 122);
        p.text(
            R::new(12, y + 7, 114, 18),
            if self.servers {
                "SERVERS"
            } else if app.nav.guild.is_some() {
                "CHANNELS"
            } else {
                "FRIENDS + DMs"
            },
            INK,
            11,
            true,
        );
        right(
            p,
            w - 39,
            y + 7,
            &format!("{} unread", app.view.unread),
            LILAC,
        );
        p.centred(
            R::new(w - 36, y + 5, 32, 22),
            if self.folded { "+" } else { "−" },
            INK,
            16,
            false,
        );
        self.hits.push((R::new(0, y, w, 32), Target::Fold));
        if self.folded {
            return;
        }
        let field = R::new(10, y + 38, w - 114, 32);
        p.fill(field, FIELD, 0);
        p.ring(field, if self.searching { LILAC } else { LINE }, 0);
        let empty = self.query.is_empty();
        let prompt = if self.servers {
            "Search servers"
        } else if app.nav.guild.is_some() {
            "Search channels"
        } else {
            "Search friends and DMs"
        };
        let len = p.text(
            R::new(19, y + 45, w - 130, 18),
            if empty { prompt } else { &self.query },
            if empty { DIM } else { INK },
            12,
            false,
        );
        if self.searching {
            p.fill(
                R::new(if empty { 18 } else { 20 + len }, y + 46, 1, 16),
                LILAC,
                0,
            );
        }
        self.hits.push((field, Target::Search));
        if self.unread {
            p.fill(R::new(w - 100, y + 38, 60, 32), SEL, 0);
        }
        p.centred(
            R::new(w - 104, y + 45, 68, 18),
            "Unread",
            if self.unread { LILAC } else { DIM },
            11,
            true,
        );
        p.centred(R::new(w - 36, y + 42, 32, 24), "+", MINT, 19, false);
        self.hits
            .push((R::new(w - 104, y + 38, 68, 32), Target::Unread));
        self.hits
            .push((R::new(w - 36, y + 38, 36, 32), Target::Add));
        let mut entries = vec![];
        let q = self.query.to_lowercase();
        let mut add = |name: &str, target: Target, n: u32| {
            if (!self.unread || n > 0) && name.to_lowercase().contains(&q) {
                entries.push((name.to_string(), target, n));
            }
        };
        if self.servers {
            for (i, g) in app.view.guilds.iter().enumerate() {
                add(&g.name, Target::Guild(i), g.mentions.max(g.unread as u32));
            }
        } else if app.nav.guild.is_some() {
            for row in &app.view.channels {
                if let channels::Row::Channel {
                    id,
                    name,
                    kind,
                    mentions,
                    unread,
                    muted,
                    ..
                } = row
                {
                    add(
                        &format!("{}{name}", channels::sigil(*kind)),
                        Target::Channel(*id),
                        (*mentions).max((*unread && !muted) as u32),
                    );
                }
            }
        } else {
            for (i, row) in app.view.messages.iter().enumerate() {
                match row {
                    dms::Row::Dm {
                        id,
                        title,
                        mentions,
                        unread,
                        muted,
                        ..
                    } => add(
                        title,
                        Target::Channel(*id),
                        (*mentions).max((*unread && !muted) as u32),
                    ),
                    dms::Row::Friend { name, .. } => add(name, Target::Friend(i), 0),
                    _ => {}
                }
            }
        }
        self.rows = entries.iter().map(|e| e.1.clone()).collect();
        self.count = usize::from((end - y - 76) / 36);
        self.top = self.top.min(entries.len().saturating_sub(self.count));
        if entries.is_empty() {
            p.centred(
                R::new(0, y + 82, w, 20),
                "No matching conversations",
                DIM,
                12,
                false,
            );
        }
        let state = app.core.state();
        for (i, (name, t, n)) in entries
            .into_iter()
            .enumerate()
            .skip(self.top)
            .take(self.count)
        {
            let ry = y + 76 + 36 * (i - self.top) as u16;
            let selected = if self.searching {
                i == self.cursor
            } else {
                matches!(t,Target::Channel(id) if Some(id)==app.nav.channel)
            };
            p.fill(R::new(0, ry, w, 35), if selected { SEL } else { BG }, 0);
            if selected {
                p.fill(R::new(0, ry, 3, 36), LILAC, 0);
            }
            avatar(p, &name, ry + 6, 24);
            if app.pictures() {
                let key = match t {
                    Target::Channel(id) => art::channel(&state, id),
                    Target::Friend(i) => match app.view.messages.get(i) {
                        Some(dms::Row::Friend { id, .. }) => {
                            state.user(*id).as_deref().and_then(art::user)
                        }
                        _ => None,
                    },
                    Target::Guild(i) => app.view.guilds.get(i).and_then(|g| {
                        Some(MediaKey::GuildIcon {
                            guild: g.id?,
                            hash: g.icon.clone()?,
                            size: 64,
                        })
                    }),
                    _ => None,
                };
                art::place(&mut app.chat.media, places, key, R::new(12, ry + 6, 24, 24));
            }
            let nw = if w < 340 {
                w - 122
            } else {
                (u16::try_from(u32::from(w) * 24 / 100).unwrap()).min(170)
            };
            p.text(
                R::new(46, ry + 8, nw, 20),
                &name,
                if selected { LILAC } else { INK },
                13,
                true,
            );
            if let Target::Channel(id) = t {
                if let Some(m) = state.recent(id, 1).last() {
                    if w >= 340 {
                        p.text(
                            R::new(54 + nw, ry + 8, w - nw - 154, 20),
                            &masked(&m.content),
                            DIM,
                            12,
                            false,
                        );
                    }
                    right(
                        p,
                        w - if n > 0 { 42 } else { 12 },
                        ry + 9,
                        &chat::when(m, &app.tz),
                        DIM,
                    );
                }
            }
            if n > 0 {
                let badge = R::new(w - 35, ry + 9, 26, 18);
                p.fill(badge, LILAC, 0);
                p.centred(badge, &n.to_string(), BG, 10, true);
            }
            self.hits.push((R::new(0, ry, w, 36), t));
        }
        if self.rows.len() > self.count {
            let unit = f32::from(end - y - 76) / self.rows.len() as f32;
            p.fill(
                R::new(
                    w - 4,
                    y + 76 + (unit * self.top as f32) as u16,
                    3,
                    (unit * self.count as f32).max(2.) as u16,
                ),
                "#525960",
                0,
            );
        }
    }
    fn footer(&self, app: &App, p: &mut Pen, w: u16, y: u16) {
        p.fill(R::new(0, y, w, 40), PANEL, 0);
        p.fill(R::new(0, y, w, 1), LINE, 0);
        let ready = app.conn.is_ready();
        p.fill(R::new(12, y + 17, 6, 6), if ready { MINT } else { DIM }, 0);
        if self.searching
            && !self.folded
            && (self.servers || app.nav.guild.is_some())
            && self.strip.height() == 0
        {
            let hint = if self.servers {
                "Choose a server to see its channels"
            } else {
                "Right-click a channel to subscribe"
            };
            p.text(R::new(25, y + 11, w - 36, 18), hint, INK, 11, false);
            return;
        }
        let label = app
            .note
            .as_ref()
            .filter(|n| n.2.elapsed().as_secs() < 4)
            .map(|n| n.0.as_str())
            .unwrap_or(if ready { "Connected" } else { "Offline" });
        p.text(R::new(25, y + 11, w - 120, 18), label, INK, 11, false);
        let index = self
            .rows
            .iter()
            .position(|t| matches!(t,Target::Channel(id) if Some(*id)==app.nav.channel));
        if let Some(i) = index {
            right(
                p,
                w - 12,
                y + 11,
                &format!("{} / {}    Discord", i + 1, self.rows.len()),
                DIM,
            );
        }
    }
    fn composer(&mut self, app: &App, p: &mut Pen, w: u16, y: u16) {
        p.fill(R::new(0, y, w, 72), PANEL, 0);
        p.fill(R::new(0, y, w, 1), LINE, 0);
        let focused = !self.searching && app.layout.focus() == ModuleId::Compose;
        let c = &app.composer;
        let field = R::new(56, y + 16, w - 108, 34);
        p.fill(field, FIELD, 0);
        p.ring(field, if focused { LILAC } else { LINE }, 0);
        self.hits.push((field, Target::Compose));
        let plus = R::new(16, y + 18, 30, 30);
        p.fill(plus, LINE, 0);
        p.centred(plus, "+", DIM, 19, false);
        self.hits.push((plus, Target::Attach));
        let emoji = R::new(w - 86, y + 16, 32, 34);
        p.glyph(emoji, "☺", DIM, 16);
        self.hits.push((emoji, Target::Emoji));
        let send = R::new(w - 50, y + 13, 40, 40);
        p.centred(
            send,
            "↑",
            if c.has_something_to_send() {
                LILAC
            } else {
                DIM
            },
            20,
            true,
        );
        self.hits.push((send, Target::Send));
        let room = w - 160;
        let prompt = format!(
            "Message {}",
            app.view.location.split(" · ").next().unwrap_or("")
        );
        let text = c.input.text();
        let before = &text[..c.input.cursor()];
        let mut start = before.rfind('\n').map_or(0, |at| at + 1);
        while start < before.len() && width_of(&before[start..], 13, false) > room - 2 {
            start += before[start..].chars().next().unwrap().len_utf8();
        }
        let line = if text.is_empty() {
            &prompt
        } else {
            text[start..].split('\n').next().unwrap_or("")
        };
        self.selection.line(
            p,
            Source::Draft,
            R::new(70, y + 24, room, 18),
            start,
            if text.is_empty() { "" } else { line },
            false,
        );
        p.text(
            R::new(70, y + 24, room, 18),
            line,
            if text.is_empty() { DIM } else { INK },
            13,
            false,
        );
        if focused {
            p.fill(
                R::new(69 + width_of(&before[start..], 13, false), y + 25, 2, 16),
                LILAC,
                0,
            );
        }
        let mode = match &c.mode {
            composer::Mode::Edit { .. } => "Editing message".to_string(),
            composer::Mode::Reply { author, .. } => format!("Reply to {author}"),
            _ => String::new(),
        };
        p.text(R::new(56, y + 51, w - 108, 18), &mode, LILAC, 11, false);
        let mut x = 56;
        for (i, a) in c.attachments.iter().enumerate() {
            if x >= w - 52 {
                break;
            }
            let chip = R::new(x, y + 51, (w - 52 - x).min(150), 18);
            p.text(chip, &format!("× {}", a.chip()), MINT, 11, false);
            self.hits.push((chip, Target::Drop(i)));
            x += chip.width;
        }
        if let Some(ac) = &c.complete {
            for (j, item) in ac.items.iter().skip(ac.cursor).take(4).enumerate() {
                let Some(top) = y.checked_sub(24 * (j + 1) as u16) else {
                    break;
                };
                let r = R::new(56, top, w - 108, 24);
                p.fill(r, SEL, 0);
                p.text(r, &item.label, if j == 0 { LILAC } else { INK }, 12, false);
            }
        }
    }
    fn thread(
        &mut self,
        app: &mut App,
        p: &mut Pen,
        w: u16,
        end: u16,
        places: &mut Vec<Placement>,
    ) {
        let state = app.core.state();
        let me = state.me().map(|u| u.id);
        let messages = self
            .channel
            .map(|id| state.recent(id, 1000))
            .unwrap_or_default();
        let channel = self.channel.and_then(|id| state.channel(id));
        let group = channel
            .as_ref()
            .is_some_and(|c| c.kind != crate::discord::model::ChannelKind::Dm);
        let title = self
            .channel
            .and_then(|id| state.channel(id))
            .map(|c| {
                c.name()
                    .map(|s| {
                        if c.guild_id.is_some() {
                            format!("{}{s}", channels::sigil(c.kind))
                        } else {
                            s.into()
                        }
                    })
                    .unwrap_or_else(|| state.dm_title(c.id))
            })
            .unwrap_or_else(|| "Choose a conversation".into());
        let guild = app
            .view
            .guilds
            .iter()
            .find(|g| g.id == app.nav.guild)
            .map(|g| g.name.as_str())
            .unwrap_or("Servers");
        let band = self.strip.height();
        let upper = i32::from(88 + band);
        let mut bottom = i32::from(end) - 10 + self.scroll;
        let max = ((f32::from(w - 44) * 0.66).clamp(120., 400.)) as u16;
        if let Some(store) = self.channel.and_then(|id| state.messages(id)) {
            for pending in store.pending().iter().rev().take(5) {
                if bottom < 110 {
                    break;
                }
                if bottom <= i32::from(end) {
                    right(
                        p,
                        w - 22,
                        (bottom - 18) as u16,
                        &fit(
                            &format!(
                                "{} {}",
                                match pending.state {
                                    crate::discord::state::messages::PendingState::Failed(_) =>
                                        "Send failed ·",
                                    crate::discord::state::messages::PendingState::Uploading {
                                        ..
                                    } => "Uploading ·",
                                    _ => "…",
                                },
                                masked(&pending.content)
                            ),
                            w - 50,
                            11,
                            false,
                        )
                        .0,
                        DIM,
                    );
                }
                bottom -= 20;
            }
        }
        let selected = app.chat.selected().map(|m| m.id);
        if selected != self.last_selected && app.layout.focus() == ModuleId::Conversation {
            self.reveal = selected;
        }
        self.last_selected = selected;
        let live: HashSet<_> = messages.iter().map(|m| m.id).collect();
        self.measured.retain(|id, _| live.contains(id));
        let mut shift = 0;
        let mut rail_below: Option<u16> = None;
        let entries = timeline::aggregate(&messages, app.pictures(), &app.tz);
        for (i, (m, entry)) in messages.iter().zip(entries).enumerate().rev() {
            let mine = me == Some(m.author.id);
            let first = i == 0 || messages[i - 1].author.id != m.author.id;
            let last = messages
                .get(i + 1)
                .is_none_or(|next| next.author.id != m.author.id);
            let shares = entry.shares;
            let only_links = shares.only_links;
            for post in shares.posts.into_iter().rev() {
                let available = (i32::from(end) - upper - 10).clamp(36, 360);
                let playing = self.video.inline(m.id, post.url);
                let normal = available.min(if w < 365 { 124 } else { 140 });
                let height = if playing {
                    (bottom - upper).clamp(normal, available)
                } else {
                    normal
                };
                let width = (w - 62).min(432);
                let x = if mine { w - 22 - width } else { 40 };
                let base = bottom;
                bottom -= height;
                if self.reveal == Some(m.id) && only_links {
                    if bottom < upper {
                        shift = upper - bottom
                    } else if base > i32::from(end) {
                        shift = i32::from(end) - base
                    }
                }
                let dot_y = bottom + 10;
                let rail = x - 14;
                if let Some(next) = rail_below {
                    let start = dot_y.max(upper) as u16;
                    if start < next {
                        p.fill(R::new(rail, start, 1, next - start), "#514762", 0);
                    }
                }
                rail_below = (dot_y >= upper).then_some(dot_y.min(i32::from(end)) as u16);
                let top = bottom.max(upper);
                let visible = base.min(i32::from(end)) - top;
                if visible >= 48 {
                    let time = m
                        .timestamp
                        .map(|t| t.to_zoned(app.tz.clone()).strftime("%H:%M").to_string())
                        .unwrap_or_default();
                    let r = R::new(x, top as u16, width, visible as u16);
                    p.fill(R::new(rail - 3, r.y + 7, 7, 7), LILAC, 4);
                    if only_links {
                        if let Some(reaction) = m.reactions.first() {
                            right(
                                p,
                                r.x + r.width,
                                r.y + 2,
                                &format!(
                                    "{} {}",
                                    reaction.emoji.name.as_deref().unwrap_or("♥"),
                                    reaction.count
                                ),
                                LILAC,
                            );
                        }
                    }
                    let art = if playing {
                        p.fill(r, PANEL, 8);
                        r
                    } else {
                        timeline::metadata(p, r, &post, &time)
                    };
                    let covered = if post.playable {
                        self.video.controls(
                            p,
                            &mut self.hits,
                            m.id,
                            post.url,
                            (r, art),
                            self.pressed.as_ref().map(|v| &v.2),
                        )
                    } else {
                        self.hits
                            .push((r, Target::File(m.id, post.url.into(), ExternalKind::Link)));
                        false
                    };
                    if !playing {
                        let title = timeline::title_region(r, art);
                        self.hits
                            .push((title, Target::MediaTitle(m.id, post.url.into())));
                    }
                    if !covered {
                        if let Some(key) = post.key {
                            app.chat
                                .media
                                .want_pixels(&key, (u32::from(art.width), u32::from(art.height)));
                            let rect = Rect::new(art.x + 8, art.y + 8, art.width, art.height);
                            places.push(Placement {
                                rect,
                                clip: rect,
                                clipped: false,
                                key,
                                shape: Shape::Picture,
                                alt: post.title.into(),
                                room: None,
                            });
                        }
                    }
                }
                bottom -= 14;
            }
            if !entry.continues {
                rail_below = None;
            }
            for item in art::items(m, app.pictures(), &app.chat.media)
                .into_iter()
                .rev()
            {
                let video = item.open.filter(|(_, kind)| *kind == ExternalKind::Video);
                if video.is_some() && i + 1 < messages.len() && !last {
                    bottom -= 10;
                }
                let base = bottom;
                let (aw, ah) = if let Some((url, _)) = video {
                    // Grow upwards from the controls without pushing an older
                    // card out of the visible thread when playback starts.
                    let playing = self.video.inline(m.id, url);
                    let height = (i32::from(end) - upper - 10).clamp(36, 360);
                    let available = if playing {
                        (bottom - upper).clamp(height.min(220), height)
                    } else {
                        height
                    };
                    item.video_size(w - 44, available as u16, playing)
                } else {
                    item.size(max)
                };
                bottom -= i32::from(ah);
                if bottom >= upper && base <= i32::from(end) {
                    let x = if mine { w - 22 - aw } else { 22 };
                    let r = R::new(x, bottom as u16, aw, ah);
                    if video.is_some() {
                        p.fill(r, PANEL, 12);
                        if ah >= 96 {
                            let cy = r.y + ah / 2;
                            p.fill(R::new(r.x + aw / 2 - 17, cy - 30, 34, 34), SEL, 17);
                            controls::icon(p, r.x + aw / 2 - 6, cy - 19, "Play", LILAC);
                            p.centred(
                                R::new(r.x + 8, cy + 8, aw - 16, 18),
                                item.label,
                                DIM,
                                12,
                                false,
                            );
                        }
                    } else {
                        p.fill(r, "#2c3034", 14);
                        p.centred(r, item.label, DIM, 12, false);
                    }
                    let playing = video.is_some_and(|(url, _)| {
                        self.video.controls(
                            p,
                            &mut self.hits,
                            m.id,
                            url,
                            (r, r),
                            self.pressed.as_ref().map(|v| &v.2),
                        )
                    });
                    if let Some(key) = item.key.filter(|_| !playing) {
                        app.chat
                            .media
                            .want_pixels(&key, (u32::from(aw), u32::from(ah)));
                        let rect = Rect::new(r.x + 8, r.y + 8, aw, ah);
                        places.push(Placement {
                            rect,
                            clip: rect,
                            clipped: false,
                            key,
                            shape: Shape::Picture,
                            alt: item.label.into(),
                            room: None,
                        });
                    }
                    if let Some((url, kind)) = item.open.filter(|_| video.is_none()) {
                        self.hits.push((r, Target::File(m.id, url.into(), kind)));
                    }
                }
                bottom -= if video.is_some() { 8 } else { 4 };
            }
            if !only_links && (!m.content.is_empty() || m.attachments.is_empty()) {
                let cached = self
                    .measured
                    .entry(m.id)
                    .or_insert_with(|| Bubble::new(m, max, mine));
                if cached.max != max
                    || cached.mine != mine
                    || !std::sync::Arc::ptr_eq(&cached.message, m)
                {
                    *cached = Bubble::new(m, max, mine);
                }
                let lines = &cached.lines;
                let bw = cached.width;
                let bh = lines.len() as i32 * 19 + 14;
                bottom -= bh;
                if self.reveal == Some(m.id) {
                    if bottom < upper {
                        shift = upper - bottom;
                    } else if bottom + bh > i32::from(end) {
                        shift = i32::from(end) - bottom - bh;
                    }
                }
                let x = if mine { w.saturating_sub(22 + bw) } else { 22 };
                let top = bottom.max(upper);
                let base = (bottom + bh).min(i32::from(end));
                if top < base && p.s.nodes.len() < 2600 {
                    let r = R::new(x, top as u16, bw, (base - top) as u16);
                    let bg = if mine { LILAC } else { "#2c3034" };
                    p.fill(r, bg, 18);
                    if last && base == bottom + bh && base - top >= 20 {
                        tail(p, x, bw, base as u16, mine, bg);
                    }
                    if !self.searching
                        && app.layout.focus() == ModuleId::Conversation
                        && selected == Some(m.id)
                    {
                        p.ring(r, LILAC, 18);
                    }
                    for (j, range) in lines.iter().enumerate() {
                        let line = &cached.text[range.clone()];
                        let y = bottom + 7 + 19 * j as i32;
                        if y >= upper && y + 19 <= base {
                            self.selection.line(
                                p,
                                Source::Bubble(m.id),
                                R::new(x + 12, y as u16, bw - 20, 19),
                                range.start,
                                line,
                                mine,
                            );
                            p.text(
                                R::new(x + 12, y as u16, bw - 20, 19),
                                line,
                                if mine { BG } else { INK },
                                14,
                                mine,
                            );
                        }
                    }
                    self.hits.push((r, Target::Message(m.id)));
                    if let Some(reaction) = m.reactions.first().filter(|_| bottom >= upper + 14) {
                        let badge = R::new(
                            if mine { x - 10 } else { x + bw - 12 },
                            bottom as u16 - 12,
                            30,
                            24,
                        );
                        p.fill(badge, LILAC, 12);
                        p.centred(
                            badge,
                            &format!(
                                "{} {}",
                                reaction.emoji.name.as_deref().unwrap_or("♥"),
                                reaction.count
                            ),
                            BG,
                            11,
                            true,
                        );
                    }
                }
                bottom -= if !m.reactions.is_empty() {
                    14
                } else if first {
                    6
                } else {
                    2
                };
            }
            if let Some(reply) = &m.referenced_message {
                bottom -= 24;
                if bottom >= upper && bottom + 24 <= i32::from(end) {
                    let r = R::new(if mine { w - 22 - max } else { 22 }, bottom as u16, max, 22);
                    p.ring(r, LINE, 0);
                    p.text(
                        r,
                        &format!(
                            "{} · {}",
                            reply.author.display_name(),
                            masked(&reply.content)
                        ),
                        DIM,
                        12,
                        false,
                    );
                }
            }
            if first && !mine && group {
                bottom -= 18;
                if bottom >= upper && bottom + 18 <= i32::from(end) {
                    let slot = R::new(22, bottom as u16 + 1, 16, 16);
                    p.fill(slot, SEL, 0);
                    p.centred(slot, &initials(m.author.display_name()), LILAC, 9, true);
                    if app.pictures() {
                        let key = state
                            .user(m.author.id)
                            .as_deref()
                            .map_or_else(|| art::user(&m.author), art::user);
                        art::place(&mut app.chat.media, places, key, slot);
                    }
                    p.text(
                        R::new(44, bottom as u16, w - 68, 18),
                        m.author.display_name(),
                        DIM,
                        11,
                        true,
                    );
                }
            }
            if i == 0
                || (!entry.continues
                    && m.timestamp
                        .zip(messages[i - 1].timestamp)
                        .is_some_and(|(a, b)| {
                            a.as_second() - b.as_second() > 3600
                                || a.to_zoned(app.tz.clone()).date()
                                    != b.to_zoned(app.tz.clone()).date()
                        }))
            {
                bottom -= 32;
                if bottom >= upper && bottom + 18 <= i32::from(end) {
                    p.centred(
                        R::new(0, bottom as u16, w, 18),
                        &chat::when(m, &app.tz),
                        DIM,
                        11,
                        true,
                    );
                }
            }
        }
        self.limit = (upper - bottom + self.scroll).max(0);
        self.scroll = (self.scroll + shift).clamp(0, self.limit);
        self.reveal = None;
        if messages.is_empty() && end > 144 {
            p.centred(
                R::new(0, end / 2 + 32, w, 24),
                if self.channel.is_none() {
                    "Select a server or conversation below"
                } else {
                    "No messages yet"
                },
                DIM,
                13,
                false,
            );
        }
        p.fill(R::new(0, 32 + band, w, 56), PANEL, 0);
        avatar(p, &title, 44 + band, 32);
        if app.pictures() {
            art::place(
                &mut app.chat.media,
                places,
                self.channel.and_then(|id| art::channel(&state, id)),
                R::new(12, 44 + band, 32, 32),
            );
        }
        p.text(R::new(54, 49 + band, w - 140, 22), &title, INK, 15, true);
        self.hits
            .push((R::new(0, 32 + band, w - 80, 56), Target::Servers));
        for (x, label, t) in [(w - 80, "↑", Target::Up), (w - 40, "↓", Target::Down)] {
            p.centred(R::new(x, 49 + band, 40, 22), label, LILAC, 16, true);
            self.hits.push((R::new(x, 32 + band, 40, 56), t));
        }
        p.fill(R::new(0, 87 + band, w, 1), LINE, 0);
        let start = self.hits.len();
        self.strip.draw(p, w, self.channel, &mut self.hits);
        if app.pictures() {
            for (rect, t) in &self.hits[start..] {
                if let Target::Channel(id) = t {
                    art::place(
                        &mut app.chat.media,
                        places,
                        art::channel(&state, *id),
                        R::new(rect.x + 4, 38, 16, 16),
                    );
                }
            }
        }
        let guild_width = if w >= 280 { (w - 220).min(140) } else { 0 };
        bar(p, w, 0, 0, w);
        for (i, ch) in "star/CORD".chars().enumerate() {
            p.text(
                R::new(12 + (i * 19 / 2) as u16, 7, 11, 18),
                &ch.to_string(),
                if i < 5 { INK } else { LILAC },
                12,
                true,
            );
            if let Some(Primitive::Text { mono, .. }) = p.s.nodes.last_mut() {
                *mono = true;
            }
        }
        if guild_width > 0 {
            right(p, w - 94, 7, &fit(guild, guild_width, 11, false).0, DIM);
        }
        let control = R::new(w - 86, 4, 80, 24);
        p.fill(control, PANEL, 0);
        p.ring(control, LINE, 0);
        p.centred(
            control,
            if app.nav.guild.is_some() {
                "Friends"
            } else {
                "Channels"
            },
            LILAC,
            11,
            true,
        );
        self.hits.push((R::new(0, 0, w, 32), Target::Servers));
        self.hits.push((
            R::new(w - 90 - guild_width, 0, 90 + guild_width, 32),
            Target::ToggleList,
        ));
    }
}

// Discord spoilers must not leak through a conversation preview.
fn masked(text: &str) -> String {
    crate::discord::markdown::plain_text_hiding_spoilers(text)
}

struct Bubble {
    message: std::sync::Arc<crate::discord::model::Message>,
    max: u16,
    mine: bool,
    width: u16,
    text: String,
    lines: Vec<std::ops::Range<usize>>,
}
impl Bubble {
    fn new(m: &std::sync::Arc<crate::discord::model::Message>, max: u16, mine: bool) -> Self {
        let mut text = if m.kind.is_system() {
            masked(&chat::render::system_text(m))
        } else {
            masked(&m.content)
        };
        for user in &m.mentions {
            let name = format!("@{}", user.display_name());
            for prefix in ["<@", "<@!"] {
                text = text.replace(&format!("{prefix}{}>", user.id.0), &name);
            }
        }
        if text.is_empty() {
            text = m
                .embeds
                .first()
                .and_then(|e| e.title.clone().or_else(|| e.description.clone()))
                .or_else(|| m.sticker_items.first().map(|s| s.name.clone()))
                .unwrap_or_else(|| "Attachment".into());
        }
        let lines = wrap(&text, max - 24, mine);
        let width = (lines
            .iter()
            .map(|l| width_of(l, 14, mine))
            .max()
            .unwrap_or(0)
            + 25)
            .max(36);
        Self {
            message: m.clone(),
            max,
            mine,
            width,
            lines: lines
                .into_iter()
                .map(|line| {
                    let start = line.as_ptr() as usize - text.as_ptr() as usize;
                    start..start + line.len()
                })
                .collect(),
            text,
        }
    }
}

fn wrap(text: &str, room: u16, bold: bool) -> Vec<&str> {
    let mut lines = vec![];
    for mut line in text.split('\n') {
        while width_of(line, 14, bold) > room {
            let mut end = 0;
            let mut space = 0;
            for (at, ch) in line.char_indices() {
                let next = at + ch.len_utf8();
                if width_of(&line[..next], 14, bold) > room && end > 0 {
                    break;
                }
                end = next;
                if ch.is_whitespace() {
                    space = end;
                }
            }
            if end == 0 {
                break;
            }
            let split = if space > 0 { space } else { end };
            lines.push(line[..split].trim_end());
            line = &line[split..];
        }
        lines.push(line);
    }
    lines
}

// Scan lines of STAR/MESSAGES' two intersecting tail ellipses, mirrored
// around the bubble edge for incoming messages.
fn tail(p: &mut Pen, x: u16, w: u16, base: u16, mine: bool, bg: &str) {
    for row in 0..20 {
        let v = row as f32 + 0.5;
        let left = 16. - 16. * (1. - ((v - 6.).max(0.) / 14.).powi(2)).sqrt();
        let right = 23. - (100. - (v - 10.).max(0.).powi(2)).sqrt();
        let (a, b) = (left.round() as u16, right.round().min(20.) as u16);
        if b > a {
            p.fill(
                R::new(
                    if mine { x + w - 13 + a } else { x + 13 - b },
                    base - 20 + row,
                    b - a,
                    1,
                ),
                bg,
                0,
            );
        }
    }
}

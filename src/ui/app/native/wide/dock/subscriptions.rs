//! Local bookmarks only. Never request a gateway subscription here.
use super::*;
use crate::discord::snowflake::UserId;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Strip {
    account: Option<UserId>,
    path: Option<PathBuf>,
    ids: Vec<ChannelId>,
    first: usize,
    shown: usize,
    active: Option<ChannelId>,
    items: Vec<(ChannelId, String, bool)>,
}

impl Strip {
    fn load(&mut self, account: Option<UserId>, path: Option<PathBuf>) {
        if self.account == account && self.path == path {
            return;
        }
        *self = Self {
            account,
            path,
            ..Default::default()
        };
        if let Some(path) = &self.path {
            self.ids = std::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default();
        }
    }
    pub(super) fn refresh(&mut self, app: &App) {
        let state = app.core.state();
        let account = state.me().map(|u| u.id);
        // Replay sessions have no session path and cannot touch real bookmarks.
        let path = account.and_then(|id| {
            app.session_path
                .as_ref()
                .map(|p| p.with_file_name(format!("subscriptions-{}.json", id.0)))
        });
        self.load(account, path);
        self.items = self
            .ids
            .iter()
            .filter_map(|id| {
                let c = state.channel(*id)?;
                c.guild_id?;
                Some((*id, format!("#{}", c.name()?), state.unread(*id).notable()))
            })
            .collect();
        self.first = self.first.min(self.items.len().saturating_sub(1));
    }
    pub(super) fn toggle(&mut self, id: ChannelId, app: &mut App) {
        if self.account.is_none()
            || app
                .core
                .state()
                .channel(id)
                .is_none_or(|c| c.guild_id.is_none())
        {
            return;
        }
        let mut ids = self.ids.clone();
        if ids.contains(&id) {
            ids.retain(|i| *i != id);
        } else {
            ids.push(id);
        }
        if let Some(path) = &self.path {
            if starcore::fs::write_private(path, &serde_json::to_vec(&ids).expect("channel IDs"))
                .is_err()
            {
                app.note("Could not save channel subscriptions");
                return;
            }
        }
        self.ids = ids;
        self.active = None;
    }
    pub(super) fn label(&self, id: ChannelId) -> &'static str {
        if self.ids.contains(&id) {
            "Unsubscribe"
        } else {
            "Subscribe"
        }
    }
    pub(super) fn height(&self) -> u16 {
        if self.items.is_empty() {
            0
        } else {
            28
        }
    }
    pub(super) fn scroll(&mut self, back: bool) {
        if back {
            self.first = self.first.saturating_sub(1)
        } else if self.first + self.shown < self.items.len() {
            self.first += 1;
        }
    }
    pub(super) fn draw(
        &mut self,
        p: &mut Pen,
        w: u16,
        current: Option<ChannelId>,
        hits: &mut Vec<(R, Target)>,
    ) {
        if self.items.is_empty() {
            return;
        }
        let width = |text: &str| (width_of(text, 12, true) + 40).min(172).min(w - 16);
        if self.active != current {
            self.active = current;
            if let Some(i) = self.items.iter().position(|item| Some(item.0) == current) {
                self.first = self.first.min(i);
                let mut used = 0;
                for j in (self.first..=i).rev() {
                    used += u32::from(width(&self.items[j].1));
                    if used > u32::from(w - 16) {
                        self.first = j + 1;
                        break;
                    }
                }
            }
        }
        p.fill(R::new(0, 32, w, 28), PANEL, 0);
        p.fill(R::new(0, 59, w, 1), LINE, 0);
        let mut x = 8;
        self.shown = 0;
        for (id, label, unread) in self.items.iter().skip(self.first) {
            let span = width(label);
            if x + span > w - 8 {
                break;
            }
            let selected = Some(*id) == current;
            let r = R::new(x, 32, span, 28);
            if selected {
                p.fill(R::new(x, 58, span, 2), LILAC, 0);
            }
            p.centred(R::new(x + 4, 38, 16, 16), "#", DIM, 11, true);
            p.text(
                R::new(x + 24, 37, span - 36, 18),
                label,
                if selected { LILAC } else { INK },
                12,
                true,
            );
            if *unread {
                p.fill(R::new(x + span - 9, 44, 4, 4), LILAC, 2);
            }
            hits.push((r, Target::Channel(*id)));
            self.shown += 1;
            x += span;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strip_tracks_selection_and_scrolls_without_wrapping() {
        for w in [280, 1250] {
            let mut strip = Strip::default();
            assert_eq!(strip.height(), 0);
            strip.items = (1..=24)
                .map(|i| (ChannelId(i), format!("#channel-{i}"), true))
                .collect();
            assert_eq!(strip.height(), 28);
            let mut p = Pen::new(w, 88, BG);
            let mut hits = vec![];
            strip.draw(&mut p, w, Some(ChannelId(24)), &mut hits);
            assert_eq!(hits.last().unwrap().1, Target::Channel(ChannelId(24)));
            assert!(hits
                .iter()
                .all(|(r, _)| r.y == 32 && r.height == 28 && r.x + r.width <= w));
            let previous = strip.first;
            strip.scroll(true);
            assert_eq!(strip.first + 1, previous);
            strip.scroll(false);
            assert_eq!(strip.first, previous);
        }
    }
}

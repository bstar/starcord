//! Fixed slots use one 64px request per distinct hash across all dock sizes.
use super::*;
use crate::discord::{
    model::{ChannelKind, User},
    state::State,
};
use chat::media::MediaStore;

pub(super) fn user(u: &User) -> Option<MediaKey> {
    Some(MediaKey::Avatar {
        user: u.id,
        hash: u.avatar.clone()?,
        size: 64,
    })
}
pub(super) fn channel(state: &State, id: ChannelId) -> Option<MediaKey> {
    let c = state.channel(id)?;
    if let Some(hash) = &c.icon {
        return Some(MediaKey::ChannelIcon {
            channel: id,
            hash: hash.clone(),
            size: 64,
        });
    }
    if c.kind == ChannelKind::Dm {
        let me = state.me().map(|u| u.id);
        let other = c.recipient_ids().into_iter().find(|id| Some(*id) != me)?;
        return state
            .user(other)
            .as_deref()
            .and_then(user)
            .or_else(|| c.recipients.iter().find(|u| u.id == other).and_then(user));
    }
    let guild = c.guild_id?;
    Some(MediaKey::GuildIcon {
        guild,
        hash: state.guild(guild)?.icon.clone()?,
        size: 64,
    })
}

pub(super) fn place(
    media: &mut MediaStore,
    places: &mut Vec<Placement>,
    key: Option<MediaKey>,
    slot: R,
) {
    let Some(key) = key else { return };
    media.want_pixels(&key, (64, 64));
    let rect = Rect::new(slot.x + 8, slot.y + 8, slot.width, slot.height);
    places.push(Placement {
        rect,
        clip: rect,
        clipped: false,
        key,
        shape: Shape::Picture,
        alt: String::new(),
        room: None,
    });
}

pub(super) struct Item<'a> {
    pub label: &'a str,
    pub key: Option<MediaKey>,
    pub open: Option<(&'a str, ExternalKind)>,
    dimensions: (Option<u32>, Option<u32>),
}

impl Item<'_> {
    pub(super) fn size(&self, max: u16) -> (u16, u16) {
        if self.key.is_none() {
            return (max.min(240), 36);
        }
        let x = self.dimensions.0.unwrap_or(240).max(1) as f32;
        let y = self.dimensions.1.unwrap_or(160).max(1) as f32;
        let scale = (f32::from(max.min(264)) / x).min(220. / y).min(1.);
        (((x * scale) as u16).max(8), ((y * scale) as u16).max(8))
    }
}

pub(super) fn items<'a>(
    m: &'a crate::discord::model::Message,
    pictures: bool,
    media: &MediaStore,
) -> Vec<Item<'a>> {
    let mut items = Vec::new();
    for a in &m.attachments {
        let visible = !a.filename.starts_with("SPOILER_");
        let kind = if a.is_image() {
            ExternalKind::Image
        } else if a.is_video() {
            ExternalKind::Video
        } else {
            ExternalKind::Link
        };
        items.push(Item {
            label: &a.filename,
            dimensions: (a.width, a.height),
            key: (visible && pictures && a.is_image()).then(|| MediaKey::Attachment {
                message: m.id,
                id: a.id.0,
                url: a.url.clone(),
            }),
            open: visible.then_some((&a.url, kind)),
        });
    }
    if !pictures || m.embeds_suppressed() || m.content.contains("||") {
        return items;
    }
    for embed in &m.embeds {
        let Some(still) = embed.still() else { continue };
        let Some(url) = still
            .proxy_url
            .as_deref()
            .filter(|u| !u.is_empty())
            .or(still.url.as_deref())
        else {
            continue;
        };
        let moving = (embed.kind == crate::discord::model::EmbedKind::Gifv)
            .then(|| chat::render::gif_url(embed))
            .flatten()
            .map(|url| MediaKey::Gif { url })
            .filter(|key| !matches!(media.state(key), chat::media::MediaState::Failed));
        let key = moving.unwrap_or_else(|| MediaKey::EmbedImage { url: url.into() });
        let target = embed.url.as_deref().unwrap_or(url);
        items.push(Item {
            label: embed.title.as_deref().unwrap_or("Preview"),
            dimensions: (still.width, still.height),
            key: Some(key),
            open: Some((target, ExternalKind::Link)),
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_share_requests_and_new_hash_replaces_failed_art() {
        let mut media = MediaStore::new();
        let mut places = vec![];
        let mut u = User {
            avatar: Some("fixture".into()),
            ..User::default()
        };
        media.begin_frame();
        for size in [16, 24, 32] {
            place(&mut media, &mut places, user(&u), R::new(0, 0, size, size));
        }
        assert_eq!(media.take_requests().len(), 1);
        media.arrived(
            user(&u).unwrap(),
            Err(crate::discord::media::MediaError::Expired),
        );
        place(&mut media, &mut places, user(&u), R::new(0, 0, 16, 16));
        assert!(media.take_requests().is_empty());
        u.avatar = Some("updated".into());
        place(&mut media, &mut places, user(&u), R::new(0, 0, 16, 16));
        assert_eq!(media.take_requests().len(), 1);
        assert_eq!(places[0].rect, places.last().unwrap().rect);
        u.avatar = None;
        assert_eq!(user(&u), None);
    }
}

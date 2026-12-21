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

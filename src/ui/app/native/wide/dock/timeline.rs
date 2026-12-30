//! Group adjacent shares at paint time. Message identity, ordering and reply
//! targets stay in the Discord store, including when history arrives late.
use super::*;
use crate::discord::model::{Embed, EmbedKind, Message};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Site {
    TikTok,
    Twitter,
    YouTube,
}
impl Site {
    fn name(self) -> &'static str {
        match self {
            Self::TikTok => "TikTok",
            Self::Twitter => "Twitter / X",
            Self::YouTube => "YouTube",
        }
    }
}

#[derive(PartialEq, Eq)]
struct Link<'a> {
    url: &'a str,
    site: Site,
    id: Option<String>,
}
fn link(s: &str) -> Option<Link<'_>> {
    if !s.starts_with("https://") {
        return None;
    }
    let u = url::Url::parse(s).ok()?;
    let host = u.domain()?;
    let domain = |d: &str| host == d || host.strip_suffix(d).is_some_and(|p| p.ends_with('.'));
    let parts: Vec<_> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let first = *parts.first()?;
    let (site, id) = if domain("tiktok.com") {
        let id = parts
            .windows(2)
            .find(|p| p[0] == "video")
            .map(|p| p[1].to_string());
        if id.is_none() && !matches!(host, "vm.tiktok.com" | "vt.tiktok.com") && first != "t" {
            return None;
        }
        (Site::TikTok, id)
    } else if domain("twitter.com") || domain("x.com") {
        (
            Site::Twitter,
            Some(
                parts
                    .windows(2)
                    .find(|p| matches!(p[0], "status" | "statuses"))?[1]
                    .to_string(),
            ),
        )
    } else if domain("youtu.be") {
        (Site::YouTube, Some(first.into()))
    } else if domain("youtube.com") || domain("youtube-nocookie.com") {
        let id = match first {
            "watch" => u.query_pairs().find(|(k, _)| k == "v")?.1.into_owned(),
            "shorts" | "live" | "embed" => parts.get(1)?.to_string(),
            _ => return None,
        };
        (Site::YouTube, Some(id))
    } else {
        return None;
    };
    Some(Link { url: s, site, id })
}
pub(super) fn site(s: &str) -> Option<Site> {
    link(s).map(|l| l.site)
}
impl Link<'_> {
    fn same(&self, other: &Self) -> bool {
        self.url == other.url || self.site == other.site && self.id.is_some() && self.id == other.id
    }
}

pub(super) struct Post<'a> {
    pub url: &'a str,
    pub site: Site,
    pub author: &'a str,
    pub title: &'a str,
    pub playable: bool,
    pub key: Option<MediaKey>,
}
impl<'a> Post<'a> {
    fn new(l: &Link<'a>, embed: Option<&'a Embed>) -> Self {
        let playable = l.site != Site::Twitter
            || embed.is_some_and(|e| e.video.is_some() || e.kind == EmbedKind::Video);
        let author = embed
            .and_then(|e| e.author.as_ref())
            .map_or("", |a| a.name.trim());
        let title = embed
            .and_then(|e| {
                let title = e.title.as_deref().filter(|t| !t.is_empty());
                let desc = e.description.as_deref().filter(|d| !d.is_empty());
                if l.site == Site::Twitter {
                    desc.or(title)
                } else {
                    title.or(desc)
                }
            })
            .unwrap_or(match l.site {
                Site::TikTok => "TikTok video",
                Site::YouTube => "YouTube video",
                Site::Twitter if playable => "Video post",
                Site::Twitter => "View post",
            });
        let key = embed
            .and_then(Embed::still)
            .and_then(|s| {
                s.proxy_url
                    .as_ref()
                    .filter(|s| !s.is_empty())
                    .or(s.url.as_ref())
            })
            .map(|url| MediaKey::EmbedImage { url: url.clone() });
        Self {
            url: l.url,
            site: l.site,
            author,
            title,
            playable,
            key,
        }
    }
}

#[derive(Default)]
pub(super) struct Shares<'a> {
    pub posts: Vec<Post<'a>>,
    pub only_links: bool,
}
pub(super) fn shares(m: &Message, pictures: bool) -> Shares<'_> {
    if !pictures
        || (m.embeds.is_empty() && !m.content.contains("https://"))
        || m.embeds_suppressed()
        || m.content.contains("||")
        || m.kind.is_system()
    {
        return Shares::default();
    }
    let mut links: Vec<Link<'_>> = vec![];
    let mut only_links = true;
    for word in m.content.split_whitespace() {
        if let Some(l) = link(word) {
            if !links.iter().any(|v| v.same(&l)) {
                links.push(l)
            }
        } else {
            only_links = false
        }
    }
    let mut embeds: Vec<_> = m
        .embeds
        .iter()
        .filter_map(|e| Some((link(e.url.as_deref()?)?, e)))
        .collect();
    // Resolve exact links first. Shortened TikTok URLs can expand to
    // canonical video IDs. Use Discord's order only for a one-to-one batch.
    let mut matched: Vec<_> = links
        .iter()
        .map(|l| {
            embeds
                .iter()
                .position(|(v, _)| l.same(v))
                .map(|i| embeds.remove(i).1)
        })
        .collect();
    embeds.retain(|(l, _)| !links.iter().any(|v| v.same(l)));
    let short = links
        .iter()
        .zip(&matched)
        .filter(|(l, e)| l.site == Site::TikTok && l.id.is_none() && e.is_none())
        .count();
    let resolved = embeds
        .iter()
        .filter(|(l, _)| l.site == Site::TikTok && l.id.is_some())
        .count();
    if short > 0 && short == resolved {
        for (l, e) in links.iter().zip(&mut matched) {
            if l.site == Site::TikTok && l.id.is_none() && e.is_none() {
                if let Some(i) = embeds
                    .iter()
                    .position(|(v, _)| v.site == Site::TikTok && v.id.is_some())
                {
                    *e = Some(embeds.remove(i).1);
                }
            }
        }
    }
    let mut posts: Vec<_> = links
        .iter()
        .zip(matched)
        .map(|(l, e)| Post::new(l, e))
        .collect();
    for (l, e) in embeds {
        if links.iter().any(|v| v.same(&l)) {
            continue;
        }
        posts.push(Post::new(&l, Some(e)));
        links.push(l);
    }
    Shares {
        only_links: only_links && !posts.is_empty(),
        posts,
    }
}

fn joinable(m: &Message, shares: &Shares<'_>) -> bool {
    shares.only_links
        && m.message_reference.is_none()
        && m.referenced_message.is_none()
        && m.attachments.is_empty()
        && m.sticker_items.is_empty()
}

fn connected(a: &Message, b: &Message, tz: &jiff::tz::TimeZone) -> bool {
    a.author.id == b.author.id
        && a.timestamp
            .zip(b.timestamp)
            .is_none_or(|(a, b)| a.to_zoned(tz.clone()).date() == b.to_zoned(tz.clone()).date())
}

pub(super) struct Entry<'a> {
    pub shares: Shares<'a>,
    pub continues: bool,
}

/// Responses are hard boundaries. Do not partition by provider or by the
/// ordinary one-hour chat timestamp, which can split a burst of shares.
pub(super) fn aggregate<'a>(
    messages: &'a [std::sync::Arc<Message>],
    pictures: bool,
    tz: &jiff::tz::TimeZone,
) -> Vec<Entry<'a>> {
    let mut previous: Option<&Message> = None;
    messages
        .iter()
        .map(|m| {
            let shares = shares(m, pictures);
            let can_join = joinable(m, &shares);
            let continues = can_join && previous.is_some_and(|prev| connected(prev, m, tz));
            previous = can_join.then_some(m.as_ref());
            Entry { shares, continues }
        })
        .collect()
}

pub(super) fn title_region(row: R, art: R) -> R {
    R::new(
        art.x + art.width + 12,
        row.y,
        row.width - art.width - 12,
        row.height,
    )
}

pub(super) fn metadata(p: &mut Pen, r: R, post: &Post<'_>, time: &str) -> R {
    let art_w = (r.width * 2 / 5).clamp(72, 176);
    let art = R::new(r.x, r.y, art_w, r.height);
    p.fill(art, PANEL, 8);
    let cx = art.x + art.width / 2;
    let cy = art.y + art.height / 2;
    p.fill(R::new(cx - 17, cy - 17, 34, 34), SEL, 17);
    controls::icon(
        p,
        cx - 6,
        cy - 6,
        if post.playable { "Play" } else { "Larger" },
        LILAC,
    );
    let title_area = title_region(r, art);
    let x = title_area.x;
    let width = title_area.width;
    let clock = p.text(
        R::new(x, r.y + 2, width.saturating_sub(26), 17),
        time,
        LILAC,
        12,
        true,
    );
    p.centred(R::new(x + clock + 2, r.y, 24, 20), "⋯", LILAC, 15, true);
    let title = post
        .title
        .split_whitespace()
        .take(24)
        .collect::<Vec<_>>()
        .join(" ");
    let title: String = title.chars().take(128).collect();
    let lines = wrap(&title, width, true);
    let rows = if r.height >= 124 {
        3
    } else if r.height >= 88 {
        2
    } else {
        1
    };
    for (i, line) in lines.iter().take(rows).enumerate() {
        let line = if i + 1 == rows && lines.len() > rows {
            format!("{line}…")
        } else {
            line.to_string()
        };
        p.text(
            R::new(x, r.y + 25 + i as u16 * 18, width, 18),
            &line,
            INK,
            14,
            true,
        );
    }
    let y = r.y + 30 + lines.len().min(rows) as u16 * 18;
    let show_author = !post.author.is_empty() && y + 33 <= r.y + r.height;
    if show_author {
        p.text(R::new(x, y, width, 16), post.author, DIM, 12, false);
    }
    if y + 16 <= r.y + r.height {
        p.text(
            R::new(x, y + if show_author { 17 } else { 0 }, width, 16),
            post.site.name(),
            DIM,
            12,
            false,
        );
    }
    art
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    fn message(content: &str) -> Message {
        serde_json::from_value(json!({"id":"500000000000000092","channel_id":"400000000000000001","author":{"id":"100000000000000002","username":"Alex"},"content":content})).unwrap()
    }
    #[test]
    fn title_menu_covers_wrapped_lines_but_not_the_poster() {
        for width in [142, 242, 432] {
            let row = R::new(40, 100, width, 140);
            let poster = R::new(row.x, row.y, (width * 2 / 5).clamp(72, 176), row.height);
            let title = title_region(row, poster);
            assert!(!title.contains(poster.x + poster.width - 1, row.y + 35));
            for dy in [10, 25, 43, 61] {
                assert!(title.contains(poster.x + poster.width + 12, row.y + dy));
                assert!(title.contains(row.x + width - 1, row.y + dy));
            }
        }
    }

    const T: &str = "https://www.tiktok.com/t/fixture/";
    const X: &str = "https://x.com/fiction/status/42";
    const Y: &str = "https://youtu.be/fixture";
    #[test]
    fn normalized_urls_match_discord_metadata_in_message_order() {
        let mut m = message(&format!("{T}\n{X} {Y}"));
        m.embeds=serde_json::from_value(json!([
          {"type":"video","url":"https://www.youtube.com/watch?v=fixture","title":"A record"},
          {"type":"rich","url":"https://twitter.com/fiction/status/42?s=20","description":"A school of fish","video":{"url":"https://example.invalid/clip.mp4"}},
          {"type":"video","url":"https://www.tiktok.com/@alice/video/123","title":"The train","thumbnail":{"proxy_url":"https://example.invalid/train.png"}}
        ])).unwrap();
        let group = shares(&m, true);
        assert!(group.only_links);
        assert_eq!(
            group
                .posts
                .iter()
                .map(|p| (p.url, p.title))
                .collect::<Vec<_>>(),
            [(T, "The train"), (X, "A school of fish"), (Y, "A record")]
        );
        assert!(group.posts[0].key.is_some());
        assert!(group.posts.iter().all(|p| p.playable));
        assert!(shares(&m, false).posts.is_empty());
        m.content = format!("||{T}||");
        assert!(shares(&m, true).posts.is_empty());
    }
    #[test]
    fn several_short_links_keep_their_order_and_do_not_double_the_timeline() {
        let mut m = message("https://vm.tiktok.com/a/ https://vm.tiktok.com/b/");
        m.embeds = serde_json::from_value(json!([
            {"url":"https://www.tiktok.com/@fiction/video/1","title":"First"},
            {"url":"https://www.tiktok.com/@fiction/video/2","title":"Second"}
        ]))
        .unwrap();
        let v = shares(&m, true);
        assert_eq!(
            v.posts.iter().map(|p| p.title).collect::<Vec<_>>(),
            ["First", "Second"]
        );
    }
    #[test]
    fn shares_between_responses_form_one_run_across_providers() {
        let mut reply = message(Y);
        reply.message_reference =
            Some(serde_json::from_value(json!({"message_id":"500000000000000090"})).unwrap());
        let mut other = message(T);
        other.author.id = crate::discord::snowflake::UserId(888);
        let messages = [
            message(T),
            message(X),
            message(Y),
            message("What time?"),
            message(T),
            message(Y),
            other,
            reply,
            message(Y),
            message(&format!("Listen to this {Y}")),
            message(T),
        ]
        .map(Arc::new);
        let groups = aggregate(&messages, true, &jiff::tz::TimeZone::UTC);
        assert_eq!(
            groups.iter().map(|e| e.continues).collect::<Vec<_>>(),
            [false, true, true, false, false, true, false, false, false, false, false]
        );
        assert!(!groups[1].shares.posts[0].playable);
        assert!(!groups[9].shares.only_links);
    }
    #[test]
    fn time_gaps_do_not_split_a_run_until_the_local_date_changes() {
        let msgs = [
            "2026-09-13T09:00:00Z",
            "2026-09-13T19:45:00Z",
            "2026-09-14T00:01:00Z",
        ]
        .map(|time| {
            let mut m = message(Y);
            m.timestamp = Some(time.parse().unwrap());
            Arc::new(m)
        });
        let v = aggregate(&msgs, true, &jiff::tz::TimeZone::UTC);
        assert!(v[1].continues);
        assert!(!v[2].continues);
    }
    #[test]
    fn profiles_and_host_lookalikes_stay_ordinary_links() {
        for u in [
            "https://www.youtube.com/@fiction",
            "http://youtube.com/watch?v=abc",
            "https://youtube.com.invalid/watch?v=abc",
            "https://x.com/fiction",
            "https://tiktok.com@invalid.example/t/foo",
            "file:///example",
        ] {
            assert_eq!(site(u), None)
        }
        for u in [
            "https://m.youtube.com/shorts/xyz",
            "https://www.youtube-nocookie.com/embed/abc",
            "https://youtube.com/live/abc",
        ] {
            assert_eq!(site(u), Some(Site::YouTube))
        }
        assert_eq!(site("https://vm.tiktok.com/fixture/"), Some(Site::TikTok));
    }
    proptest::proptest! {
        #[test]
        fn arbitrary_links_never_promote_other_domains(s in ".{0,256}") {
            if site(&s).is_some(){
                let u=url::Url::parse(&s).unwrap();
                proptest::prop_assert_eq!(u.scheme(),"https");
                proptest::prop_assert!(u.domain().is_some());
            }
        }
    }
}

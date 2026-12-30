//! One mpv session owns audio, timing and the optional window. Only requested,
//! downscaled frames cross the private pipes into CORE's native image layer.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

fn frame(mut input: impl Read) -> io::Result<String> {
    let mut png = vec![0; 8];
    input.read_exact(&mut png)?;
    if png != b"\x89PNG\r\n\x1a\n" {
        return Err(io::ErrorKind::InvalidData.into());
    }
    loop {
        let mut header = [0; 8];
        input.read_exact(&mut header)?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        if len > 512_000 || png.len() + len + 12 > 512_000 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        png.extend(header);
        let offset = png.len();
        png.resize(offset + len + 4, 0);
        input.read_exact(&mut png[offset..])?;
        if &header[4..] == b"IEND" {
            return Ok(STANDARD.encode(png));
        }
    }
}

enum Event {
    Ready,
    Frame(String),
    Failed,
}
struct Player {
    child: Child,
    ipc: UnixStream,
    events: Receiver<Event>,
    ready: bool,
    pending: bool,
    last: Instant,
    paused: bool,
    large: bool,
    png: Option<String>,
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Player {
    fn start(source: &str, large: bool) -> io::Result<Self> {
        let (ipc, client) = UnixStream::pair()?;
        ipc.set_write_timeout(Some(Duration::from_millis(5)))?;
        let reader = ipc.try_clone()?;
        let mut command = Command::new("mpv");
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            command
                .env("SDL_VIDEODRIVER", "wayland")
                .env("SDL_VIDEO_DRIVER", "wayland");
        }
        let mut child = command
            .args([
                "--no-config",
                "--load-scripts=no",
                "--really-quiet",
                "--idle=once",
                "--input-ipc-client=fd://0",
                "--no-terminal",
                "--no-resume-playback",
                "--no-save-position-on-quit",
                "--no-audio-display",
                "--no-sub-auto",
                "--audio-file-auto=no",
                "--network-timeout=15",
                "--title=STAR/CORD",
                "--autofit=80%x80%",
                "--screenshot-format=png",
                "--screenshot-png-compression=1",
                "--ytdl-raw-options=ignore-config=,no-playlist=",
                "--vo=null",
            ])
            .stdin(Stdio::from(OwnedFd::from(client)))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut output = child.stdout.take().unwrap();
        let (tx, events) = mpsc::sync_channel(4);
        let mut player = Self {
            child,
            ipc,
            events,
            ready: false,
            pending: false,
            last: Instant::now(),
            paused: false,
            large,
            png: None,
        };
        let frames = tx.clone();
        std::thread::Builder::new()
            .name("cord-video".into())
            .spawn(move || {
                while let Ok(png) = frame(&mut output) {
                    if frames.send(Event::Frame(png)).is_err() {
                        break;
                    }
                }
            })?;
        std::thread::Builder::new()
            .name("cord-player".into())
            .spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else {
                        continue;
                    };
                    let event = match v["event"].as_str() {
                        Some("playback-restart") => Event::Ready,
                        Some("end-file") if v["reason"] == "error" => Event::Failed,
                        None if v["error"] != "success" => Event::Failed,
                        _ => continue,
                    };
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            })?;
        player.output(large)?;
        player.send(json!(["loadfile", source]))?;
        Ok(player)
    }
    fn send(&mut self, command: serde_json::Value) -> io::Result<()> {
        let line = format!("{}\n", json!({"command":command}));
        self.ipc.write_all(line.as_bytes())
    }
    fn output(&mut self, large: bool) -> io::Result<()> {
        self.large = large;
        self.ready = false;
        self.last = Instant::now();
        self.send(json!([
            "set_property",
            "vf",
            if large {
                ""
            } else {
                "scale=432:360:force_original_aspect_ratio=decrease"
            }
        ]))?;
        self.send(json!([
            "set_property",
            "vo",
            // mpv's native Wayland outputs can submit a zero-sized viewport
            // on STAR/WM's initial 0x0 configure. SDL negotiates a valid size.
            if !large {
                "null"
            } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                "sdl,gpu-next,gpu,wlshm"
            } else {
                "gpu-next,gpu"
            }
        ]))
    }
    fn poll(&mut self) -> io::Result<bool> {
        for event in self.events.try_iter() {
            match event {
                Event::Ready => self.ready = true,
                Event::Failed => return Err(io::ErrorKind::InvalidData.into()),
                Event::Frame(png) => {
                    self.pending = false;
                    self.png = Some(png);
                }
            }
        }
        if let Some(status) = self.child.try_wait()? {
            return if status.success() {
                Ok(false)
            } else {
                Err(io::ErrorKind::Other.into())
            };
        }
        if (!self.ready || self.pending) && self.last.elapsed() > Duration::from_secs(30) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if self.ready
            && !self.pending
            && !self.large
            && (!self.paused || self.png.is_none())
            && self.last.elapsed() >= Duration::from_millis(50)
        {
            self.send(json!(["screenshot-to-file", "/dev/stdout", "video"]))?;
            self.pending = true;
            self.last = Instant::now();
        }
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Card,
    Play,
    Window,
}

#[derive(Default)]
pub(super) struct Video {
    active: Option<(MessageId, String)>,
    player: Option<Player>,
    slot: Option<R>,
    pub(super) pointer: Option<(u16, u16)>,
    pub(super) overlay: Option<(R, Surface)>,
    last_click: Option<Instant>,
}
impl Video {
    pub(super) fn click(&mut self, app: &App, id: MessageId, url: String, action: Action) {
        let large = action == Action::Window;
        if app.remote {
            return;
        }
        let same = self.matches(id, &url);
        if same
            && action == Action::Card
            && self
                .last_click
                .is_some_and(|t| t.elapsed() < Duration::from_millis(300))
            && self.player.as_ref().is_some_and(|p| p.large == large)
        {
            return;
        }
        self.last_click = Some(Instant::now());
        if same {
            if let Some(p) = self.player.as_mut() {
                // The two buttons always play at their named destination.
                // Only the picture toggles pause.
                let pause = action == Action::Card && !p.large && !p.paused;
                let result = (|| -> io::Result<()> {
                    if p.large != large {
                        p.output(large)?;
                    }
                    p.paused = pause;
                    p.send(json!(["set_property", "pause", pause]))
                })();
                if result.is_err() {
                    self.player = None
                }
                return;
            }
        }
        self.player = None;
        self.active = Some((id, url.clone()));
        let source = if app.session_path.is_none() {
            // Offline replay never follows a message URL.
            let Ok(path) = std::env::var("STARCORD_REPLAY_VIDEO") else {
                return;
            };
            if !std::path::Path::new(&path).is_file() {
                return;
            }
            path
        } else {
            if !url::Url::parse(&url).is_ok_and(|u| u.scheme() == "https" && u.has_host()) {
                return;
            }
            if timeline::site(&url).is_some() {
                format!("ytdl://{url}")
            } else {
                url
            }
        };
        self.player = Player::start(&source, large).ok();
    }
    pub(super) fn inline(&self, id: MessageId, url: &str) -> bool {
        self.matches(id, url) && self.player.as_ref().is_some_and(|p| !p.large)
    }
    fn matches(&self, id: MessageId, url: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(m, u)| *m == id && u == url)
    }
    pub(super) fn tick(&mut self) {
        self.slot = None;
        self.overlay = None;
        if let Some(p) = &mut self.player {
            match p.poll() {
                Ok(true) => {}
                Ok(false) => *self = Self::default(),
                Err(_) => self.player = None,
            }
        }
    }
    pub(super) fn finish_layout(&mut self) {
        // Never leave an invisible inline player producing audio.
        if self.slot.is_none() && self.player.as_ref().is_some_and(|p| !p.large) {
            *self = Self::default();
        }
    }
    pub(super) fn image(&self) -> Option<(R, &String)> {
        let p = self.player.as_ref()?;
        if p.large {
            return None;
        }
        Some((self.slot?, p.png.as_ref()?))
    }
    pub(super) fn controls(
        &mut self,
        p: &mut Pen,
        hits: &mut Vec<(R, Target)>,
        id: MessageId,
        url: &str,
        (r, preview): (R, R),
        pressed: Option<&Target>,
    ) -> bool {
        let active = self.matches(id, url);
        if active {
            self.slot = Some(R::new(r.x + 8, r.y + 8, r.width, r.height))
        }
        let failed = active && self.player.is_none();
        // The whole row responds to the pointer, but the painted transport
        // and its two hit regions share the preview's local coordinates.
        let bar = controls::bar(preview);
        let [a, b] = controls::buttons(bar);
        let at = self
            .pointer
            .map(|(x, y)| (x.saturating_sub(8), y.saturating_sub(8)));
        let hovered = at.is_some_and(|(x, y)| r.contains(x, y));
        // The entire card plays. Only a visible secondary action can
        // override it, so a first tap cannot open a hidden pop-out.
        let play = Target::Video(id, url.into(), Action::Play);
        let expand = Target::Video(id, url.into(), Action::Window);
        if failed {
            p.fill(preview, PANEL, 12);
            if preview.height > 80 {
                p.centred(
                    R::new(preview.x, preview.y, preview.width, bar.y - preview.y),
                    if preview.width < 120 {
                        "Unavailable"
                    } else {
                        "Video unavailable"
                    },
                    DIM,
                    12,
                    false,
                );
            }
        }
        hits.push((r, Target::Video(id, url.into(), Action::Card)));
        if hovered || failed {
            let mut layer = (!failed).then(|| Pen::new(bar.width, bar.height, "#191a20"));
            let (canvas, x, y) = match layer.as_mut() {
                Some(layer) => (layer, 0, 0),
                None => (p, bar.x, bar.y),
            };
            for (rect, text, target) in [(a, "Play", &play), (b, "Larger", &expand)] {
                let hot = at.is_some_and(|(x, y)| rect.contains(x, y));
                controls::draw(
                    canvas,
                    R::new(x + rect.x - bar.x, y, rect.width, rect.height),
                    text,
                    hot,
                    pressed == Some(target),
                );
            }
            canvas.fill(R::new(x + a.width, y + 9, 1, 18), "#4a4556", 0);
            if let Some(layer) = layer {
                self.overlay = Some((R::new(bar.x + 8, bar.y + 8, bar.width, bar.height), layer.s));
            }
            hits.push((a, play));
            hits.push((b, expand));
        }
        failed || (active && self.image().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hovered_preview_exposes_a_window_action() {
        let mut video = Video::default();
        let mut pen = Pen::new(320, 640, BG);
        let mut hits = Vec::new();
        let card = R::new(22, 100, 220, 220);
        let id = MessageId(42);
        for hovered in [false, true, false] {
            hits.clear();
            video.tick();
            video.pointer = hovered.then_some((190, 300));
            video.controls(
                &mut pen,
                &mut hits,
                id,
                "https://example.invalid/movie",
                (card, card),
                None,
            );
            assert_eq!(video.overlay.is_some(), hovered);
            let action = hits
                .iter()
                .rev()
                .find(|(r, _)| r.contains(182, 292))
                .unwrap();
            assert!(
                matches!(action.1,Target::Video(_,_,kind) if kind==if hovered {Action::Window}else{Action::Card})
            );
        }
    }

    #[test]
    fn timeline_toolbar_and_hits_follow_the_preview_not_the_metadata() {
        for (width, poster) in [(142, 72), (242, 96), (432, 172), (432, 432)] {
            let mut video = Video::default();
            let mut pen = Pen::new(540, 640, BG);
            let mut hits = Vec::new();
            let row = R::new(40, 100, width, 140);
            let preview = R::new(row.x, row.y, poster, row.height);
            video.pointer = Some((row.x + width - 1 + 8, row.y + 28));
            video.controls(
                &mut pen,
                &mut hits,
                MessageId(42),
                "https://example.invalid/movie",
                (row, preview),
                None,
            );
            let (overlay, _) = video.overlay.unwrap();
            let [a, b] = controls::buttons(controls::bar(preview));
            assert_eq!(hits[0].0, row);
            assert_eq!(hits[1].0, a);
            assert_eq!(hits[2].0, b);
            assert_eq!((overlay.x, overlay.y), (a.x + 8, a.y + 8));
            assert_eq!(overlay.width, a.width + b.width);
            assert!(b.x + b.width <= preview.x + poster);
            assert!((a.x - preview.x).abs_diff(preview.x + poster - b.x - b.width) <= 1);
        }
    }

    #[test]
    fn failed_video_keeps_both_playback_destinations() {
        let mut video = Video::default();
        let mut pen = Pen::new(320, 640, BG);
        let mut hits = Vec::new();
        let id = MessageId(42);
        let link = "https://example.invalid/movie";
        video.active = Some((id, link.into()));
        video.controls(
            &mut pen,
            &mut hits,
            id,
            link,
            (R::new(22, 100, 220, 220), R::new(22, 100, 220, 220)),
            None,
        );
        assert!(matches!(
            hits.as_slice(),
            [
                (_, Target::Video(_, _, Action::Card)),
                (_, Target::Video(_, _, Action::Play)),
                (_, Target::Video(_, _, Action::Window))
            ]
        ));
    }

    #[test]
    fn frame_reader_consumes_one_png_and_rejects_oversized_chunks() {
        let sample = include_bytes!("../../../../../../testdata/media/harbour.png");
        let pair = [sample.as_slice(), sample.as_slice()].concat();
        let mut input = pair.as_slice();
        assert_eq!(frame(&mut input).unwrap(), STANDARD.encode(sample));
        assert_eq!(input, sample);
        assert!(frame(&b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffIDAT"[..]).is_err());
        assert!(frame(&sample[..16]).is_err());
    }

    #[test]
    fn repeated_embed_and_text_link_share_a_single_playable_card() {
        let url = "https://www.tiktok.com/@fiction/video/123";
        let embed =
            json!({"type":"video","url":url,"video":{"url":"https://example.invalid/embed"}});
        let mut message: crate::discord::model::Message = serde_json::from_value(json!({
            "id":"500000000000000091","channel_id":"400000000000000001",
            "author":{"id":"100000000000000002","username":"Alex"},
            "content":url,"embeds":[embed,embed]
        }))
        .unwrap();
        let media = chat::media::MediaStore::new();
        for _ in 0..2 {
            let posts = timeline::shares(&message, true);
            assert_eq!(posts.posts.len(), 1);
            assert!(posts.posts[0].playable);
            assert_eq!(posts.posts[0].url, url);
            assert!(art::items(&message, true, &media).is_empty());
            message.embeds.clear();
        }
        message.content = format!("||{url}||");
        assert!(timeline::shares(&message, true).posts.is_empty());
    }
}

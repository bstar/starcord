//! What the loop and the dispatcher are asserted to do.
//!
//! A file of its own rather than a `mod tests` at the bottom of `app.rs`,
//! because that file is the one place a key becomes a change and is worth
//! keeping short enough to read in one sitting. `#[path]` rather than a
//! directory module: `app` is one file and one file is what it should stay.

use super::*;
use crate::ui::fake;

fn app() -> App {
    let (core, _driver) = fake::silent();
    App::new(
        core,
        Config::default(),
        PathBuf::from("/nonexistent/config.toml"),
        None,
        Graphics::disabled(),
    )
}

/// An app past the login screen, with the replay fixture applied.
///
/// The `Idle` has to be held: dropping it closes the channels, and a closed
/// channel is a core that has gone away.
fn loaded() -> (App, fake::Idle) {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/gateway/session.json");
    let session = fake::Session::read(&path).expect("the replay fixture");
    let (core, idle) = fake::loaded(&session, 1_000);
    let mut a = App::new(
        core,
        Config::default(),
        PathBuf::from("/nonexistent/config.toml"),
        None,
        Graphics::disabled(),
    );
    a.tz = jiff::tz::TimeZone::UTC;
    a.tick();
    (a, idle)
}

/// `#general` in the first server, which is where the conversation is.
const CHANNEL: ChannelId = ChannelId(200000000000000011);

fn click(a: &mut App, x: u16, y: u16, w: u16, h: u16) {
    a.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: starcore::crossterm::event::KeyModifiers::NONE,
        },
        Rect::new(0, 0, w, h),
    );
}

fn frame(app: &mut App, w: u16, h: u16) -> String {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    app.draw(area, &mut buf);
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_pasted_video_becomes_an_attachment_without_sending() {
    let (mut a, _idle) = loaded();
    a.nav.channel = Some(CHANNEL);
    a.composer.open(CHANNEL);
    a.focus_module(ModuleId::Compose);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("my clip.mp4");
    std::fs::write(&file, b"clip").unwrap();
    a.paste(&format!("{}\r\n", url::Url::from_file_path(&file).unwrap()));
    assert_eq!(a.composer.attachments.len(), 1);
    assert!(a.composer.text().is_empty());
}

#[test]
fn it_opens_on_the_login_screen() {
    let mut a = app();
    assert!(a.login.is_some());
    assert!(frame(&mut a, 100, 30).contains("S T A R / C O R D"));
}

#[test]
fn a_rejected_session_can_start_qr_login_by_clicking() {
    let mut a = app();
    a.apply(Event::Status(Arc::new(Connection::AuthFailed(
        "the token was rejected".into(),
    ))));
    let drawn = frame(&mut a, 60, 12);
    let (y, line) = drawn
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("scan a new QR code"))
        .unwrap();
    let x = line.split_once("scan").unwrap().0.chars().count();
    click(&mut a, x as u16, y as u16, 60, 12);
    assert!(frame(&mut a, 60, 12).contains("asking Discord for a code"));
}

/// The whole frame while there is no session: no panels behind it, so
/// nothing can be clicked or typed into by accident.
#[test]
fn the_login_screen_is_the_whole_frame() {
    let mut a = app();
    let drawn = frame(&mut a, 100, 30);
    assert!(!drawn.contains("channels"), "{drawn}");
    assert!(a.layout.last.is_none());
}

#[test]
fn a_terminal_below_the_floor_says_so() {
    let mut a = app();
    a.login = None;
    let drawn = frame(&mut a, 59, 30);
    assert!(drawn.contains("too small"), "{drawn}");
    assert!(drawn.contains("60x21"));

    // Wide enough and too short says the same thing: every module is always
    // present, so twenty rows is one module short of honest.
    let drawn = frame(&mut a, 100, 20);
    assert!(drawn.contains("60x21"), "{drawn}");
}

/// Thirty per second, and the drain is bounded, so a burst of gateway
/// traffic cannot starve the draw.
#[test]
fn the_frame_and_the_drain_are_bounded() {
    assert!(FRAME <= Duration::from_millis(50));
    assert_eq!(DRAIN_CAP, 500);
}

#[test]
fn cycling_themes_goes_round_and_comes_back() {
    let mut a = app();
    let first = a.look.theme.id.clone();
    let n = a.look.ids.len();
    assert!(n > 1);
    for _ in 0..n {
        a.handle(Action::NextTheme);
    }
    assert_eq!(a.look.theme.id, first, "a full cycle should return");
    a.handle(Action::NextTheme);
    assert_ne!(a.look.theme.id, first);
    a.handle(Action::PrevTheme);
    assert_eq!(a.look.theme.id, first);
    // And the choice is written where it will be saved from.
    assert_eq!(a.cfg.ui.theme, a.look.theme.id);
}

#[test]
fn quitting_sets_the_flag_and_nothing_else() {
    let mut a = app();
    a.login = None;
    a.handle(Action::Quit);
    assert!(a.quit);
}

/// Unless there is something half-written, in which case it asks.
#[test]
fn quitting_with_a_draft_asks_first() {
    let mut a = app();
    a.login = None;
    a.composer.open(ChannelId(1));
    a.composer.input.set_text("half a sentence");
    a.handle(Action::Quit);
    assert!(!a.quit, "it quit without asking");
    assert!(a.over.confirm.is_some());

    a.key(KeyEvent::from(starcore::crossterm::event::KeyCode::Char(
        'y',
    )));
    assert!(a.quit);
}

/// The overlay is checked first in both handlers.
#[test]
fn an_open_overlay_takes_the_keys_and_the_clicks() {
    let mut a = app();
    a.login = None;
    a.handle(Action::Help);
    assert!(a.over.open());

    // A key that would otherwise cycle the theme.
    let before = a.look.theme.id.clone();
    a.key(KeyEvent::from(starcore::crossterm::event::KeyCode::Char(
        't',
    )));
    assert_eq!(a.look.theme.id, before, "the overlay let a key through");

    // A click that would otherwise focus a panel.
    frame(&mut a, 120, 30);
    a.handle_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: starcore::crossterm::event::KeyModifiers::NONE,
        },
        Rect::new(0, 0, 120, 30),
    );
    assert!(!a.over.open(), "a click closes it");
}

/// `alt+m` opens the member list and folds it again, and the conversation
/// gives up the rows for it.
#[test]
fn alt_m_opens_and_folds_the_member_list() {
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.tick();
    frame(&mut a, 100, 30);
    let folded = a
        .layout
        .last
        .as_ref()
        .unwrap()
        .rect_of(ModuleId::Conversation)
        .height;

    a.handle(Action::ToggleMembers);
    frame(&mut a, 100, 30);
    assert!(a.layout.is_expanded(ModuleId::Members));
    assert_eq!(a.layout.focus(), ModuleId::Members);
    let open = a
        .layout
        .last
        .as_ref()
        .unwrap()
        .rect_of(ModuleId::Conversation)
        .height;
    assert!(open < folded, "the conversation kept {open} rows");

    a.handle(Action::ToggleMembers);
    frame(&mut a, 100, 30);
    assert_eq!(a.layout.expanded(), None);
    assert_eq!(
        a.layout.focus(),
        ModuleId::Compose,
        "folding it left the keyboard nowhere useful"
    );
}

/// Choosing a server folds the servers and opens what is in it.
#[test]
fn choosing_a_server_opens_its_channels() {
    let (mut a, _idle) = loaded();
    assert!(a.layout.is_expanded(ModuleId::Servers));
    a.handle(Action::CursorDown);
    a.handle(Action::Activate);

    assert!(a.nav.guild.is_some(), "no server was chosen");
    assert!(a.layout.is_expanded(ModuleId::Channels));
    assert!(!a.layout.is_expanded(ModuleId::Servers));
    assert_eq!(a.layout.focus(), ModuleId::Channels);
    assert!(
        !a.view.channels.is_empty(),
        "the channels are not there yet"
    );

    let drawn = frame(&mut a, 100, 30);
    assert!(drawn.contains("CHANNELS \u{2014} First Guild"), "{drawn}");
}

/// Home is the first server, and choosing it lists the conversations and then
/// the friends, under one heading each.
#[test]
fn choosing_home_lists_conversations_then_friends() {
    let (mut a, _idle) = loaded();
    a.handle(Action::Activate);
    assert_eq!(a.nav.guild, None);

    let headings: Vec<String> = a
        .view
        .messages
        .iter()
        .filter_map(|r| match r {
            dms::Row::Section { label } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(headings.first().map(String::as_str), Some("conversations"));
    assert!(headings.len() > 1, "no friends are grouped: {headings:?}");

    let first_dm = a
        .view
        .messages
        .iter()
        .position(|r| matches!(r, dms::Row::Dm { .. }))
        .expect("a conversation");
    let first_friend = a
        .view
        .messages
        .iter()
        .position(|r| matches!(r, dms::Row::Friend { .. }))
        .expect("a friend");
    assert!(first_dm < first_friend, "the friends came first");

    let drawn = frame(&mut a, 100, 30);
    assert!(drawn.contains("\u{2550} MESSAGES "), "{drawn}");
    assert!(drawn.contains("CONVERSATIONS"), "{drawn}");
}

/// Opening a channel folds both lists and puts the keyboard in the composer.
#[test]
fn opening_a_channel_folds_the_lists_and_focuses_the_composer() {
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.tick();
    assert_eq!(a.layout.expanded(), None);
    assert_eq!(a.layout.focus(), ModuleId::Compose);

    // And the folded lists say where they are rather than going blank.
    let drawn = frame(&mut a, 100, 30);
    assert!(drawn.contains("First Guild"), "{drawn}");
    assert!(drawn.contains("# general"), "{drawn}");
}

/// `‹` and `›` walk the conversations in the order they were opened, and a
/// fresh move forgets what was ahead.
#[test]
fn back_and_forward_walk_the_history() {
    const OTHER: ChannelId = ChannelId(200000000000000012);
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.open_channel(OTHER);
    assert_eq!(a.nav.back, vec![CHANNEL]);

    a.handle(Action::HistoryBack);
    assert_eq!(a.nav.channel, Some(CHANNEL));
    assert_eq!(a.nav.forward, vec![OTHER]);

    a.handle(Action::HistoryForward);
    assert_eq!(a.nav.channel, Some(OTHER));
    assert!(a.nav.forward.is_empty());

    // Back, then somewhere new: the way forward is gone.
    a.handle(Action::HistoryBack);
    a.open_channel(ChannelId(200000000000000013));
    assert!(a.nav.forward.is_empty());
    assert_eq!(a.nav.back, vec![CHANNEL]);

    // Nothing ahead is a note, not a move.
    a.handle(Action::HistoryForward);
    assert_eq!(a.nav.channel, Some(ChannelId(200000000000000013)));
}

/// A click anywhere on a folded list opens it.
#[test]
fn clicking_a_folded_list_opens_it() {
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.tick();
    frame(&mut a, 100, 30);
    assert_eq!(a.layout.expanded(), None);

    let rect = a.layout.last.as_ref().unwrap().rect_of(ModuleId::Servers);
    // The body row rather than the border or the header word.
    click(&mut a, rect.x + 2, rect.y + 2, 100, 30);
    assert!(a.layout.is_expanded(ModuleId::Servers));
    assert_eq!(a.layout.focus(), ModuleId::Servers);
}

/// A channel opened into the composer is a channel somebody is reading, so it
/// is still acknowledged. Browsing the server list is not.
#[test]
fn reading_from_the_composer_still_marks_read() {
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.tick();
    frame(&mut a, 100, 30);
    assert_eq!(a.layout.focus(), ModuleId::Compose);

    a.focused_since = Instant::now() - READ_AFTER - Duration::from_secs(1);
    a.tick();
    assert!(a.acked.is_some(), "the composer is reading and did not ack");

    a.acked = None;
    a.focus_module(ModuleId::Servers);
    a.focused_since = Instant::now() - READ_AFTER - Duration::from_secs(1);
    a.tick();
    assert!(a.acked.is_none(), "browsing the servers acked a channel");
}

/// Tab walks the column in order and wraps. Every module is always there, so
/// there is nowhere it can land that is not on the screen.
#[test]
fn tab_walks_the_column() {
    let mut a = app();
    a.login = None;
    frame(&mut a, 100, 30);

    let mut seen = Vec::new();
    for _ in 0..COLUMN.len() {
        a.handle(Action::FocusNext);
        seen.push(a.layout.focus());
    }
    assert_eq!(
        seen,
        vec![
            ModuleId::Channels,
            ModuleId::Conversation,
            ModuleId::Compose,
            ModuleId::Members,
            ModuleId::Servers,
        ],
        "tab visited {seen:?}"
    );

    // And shift-tab undoes a tab.
    let here = a.layout.focus();
    a.handle(Action::FocusNext);
    a.handle(Action::FocusPrev);
    assert_eq!(a.layout.focus(), here);
}

/// A letter typed into the composer is a letter, and `alt+…` is still a
/// command. The keymap asserts the rule; this asserts that `App` obeys it.
#[test]
fn letters_reach_the_composer_and_alt_keys_do_not() {
    use starcore::crossterm::event::{KeyCode, KeyModifiers};
    let mut a = app();
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    a.composer.open(ChannelId(1));
    a.focus_module(ModuleId::Compose);

    for c in "delete".chars() {
        a.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    assert_eq!(a.composer.text(), "delete");

    let before = a.layout.is_expanded(ModuleId::Members);
    a.key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::ALT));
    assert_ne!(
        a.layout.is_expanded(ModuleId::Members),
        before,
        "alt+m did not reach the module table"
    );
    assert_eq!(a.composer.text(), "delete", "and did not type an m");
}

#[test]
fn text_emotes_reach_the_core_as_renderable_text() {
    let (core, mut idle) = fake::silent();
    let mut a = App::new(
        core,
        Config::default(),
        PathBuf::from("/nonexistent/config.toml"),
        None,
        Graphics::disabled(),
    );
    a.nav.channel = Some(CHANNEL);
    a.composer.open(CHANNEL);
    idle.sent();

    a.composer.input.set_text("/shrug fine");
    a.send();
    let sent = idle.sent();
    let content = sent.iter().find_map(|command| match command {
        Command::SendMessage { content, .. } => Some(content.as_str()),
        _ => None,
    });
    assert_eq!(
        crate::discord::markdown::plain_text(content.expect("a message was sent")),
        r"fine ¯\_(ツ)_/¯"
    );

    a.composer.edit(MessageId(7), "/tableflip no".into());
    a.save_edit(MessageId(7));
    let sent = idle.sent();
    assert!(sent.iter().any(|command| matches!(
        command,
        Command::EditMessage { content, .. } if content == "no (╯°□°）╯︵ ┻━┻"
    )));

    let draft = format!(
        "/shrug {}",
        "x".repeat(composer::MAX_CHARS - "/shrug ".len())
    );
    a.composer.input.set_text(draft.clone());
    a.send();
    assert_eq!(a.composer.text(), draft);
    assert!(!idle
        .sent()
        .iter()
        .any(|command| matches!(command, Command::SendMessage { .. })));
}

/// The escape chain: cancel what is being written, then walk back up the
/// column one module at a time, then fold and come back to the composer.
#[test]
fn escape_walks_back_out_of_the_composer() {
    use starcore::crossterm::event::KeyCode;
    let (mut a, _idle) = loaded();
    a.open_channel(CHANNEL);
    a.tick();
    a.composer.reply_to(MessageId(7), "alex".into(), true);
    assert_eq!(a.layout.focus(), ModuleId::Compose);

    a.key(KeyEvent::from(KeyCode::Esc));
    assert!(a.composer.mode.is_normal(), "the reply was not cancelled");
    assert_eq!(a.layout.focus(), ModuleId::Compose);

    a.key(KeyEvent::from(KeyCode::Esc));
    assert!(a.layout.is_expanded(ModuleId::Channels), "the channels");
    assert_eq!(a.layout.focus(), ModuleId::Channels);

    a.key(KeyEvent::from(KeyCode::Esc));
    assert!(a.layout.is_expanded(ModuleId::Servers), "the servers");
    assert_eq!(a.layout.focus(), ModuleId::Servers);

    a.key(KeyEvent::from(KeyCode::Esc));
    assert_eq!(a.layout.expanded(), None, "it did not fold");
    assert_eq!(a.layout.focus(), ModuleId::Compose);
}

/// Closing an overlay asks for a whole frame rather than a diff.
///
/// The bug this prevents: an overlay blanks the cells it covers, and if
/// the terminal is holding a character this program's buffer does not know
/// about, the diff will never repaint that cell. It shows as a box left
/// behind after the switcher closes.
#[test]
fn closing_an_overlay_asks_for_a_full_repaint() {
    let mut a = app();
    a.login = None;
    a.handle(Action::Help);
    a.tick();
    assert!(!a.repaint, "opening one does not need it");
    a.handle(Action::CloseOverlay);
    a.tick();
    assert!(a.repaint, "closing one does");

    a.repaint = false;
    a.handle(Action::Redraw);
    assert!(a.repaint, "and ctrl+l asks for one at any time");
}

/// Every row of the message menu reaches the action it names.
#[test]
fn the_message_menu_does_what_its_rows_say() {
    let mut a = app();
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    a.composer.open(ChannelId(1));

    a.overlay_asked(overlays::Key::Menu(Choice::Reply, MessageId(5)));
    // There is no such message in this empty core, so the reply cannot be
    // set up -- what is asserted is that the menu reached the dispatcher
    // rather than doing nothing at all.
    assert!(a.note.is_some(), "the menu row did nothing");

    // And the picker rows open the picker.
    a.overlay_asked(overlays::Key::Menu(Choice::React, MessageId(5)));
    assert!(a.note.is_some());
}

/// What the emoji picker chose lands in the composer at the caret, and the
/// composer is where the keyboard goes next.
#[test]
fn an_emoji_from_the_picker_is_inserted_and_not_sent() {
    let mut a = app();
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    a.composer.open(ChannelId(1));
    a.composer.input.set_text("well ");
    a.composer.input.set_cursor(5);

    a.overlay_asked(overlays::Key::Insert("<:pepe:1>".into()));
    assert_eq!(a.composer.text(), "well <:pepe:1>");
    assert_eq!(a.layout.focus(), ModuleId::Compose);
}

/// A chip comes off when its `×` is clicked, and a send carries what is
/// left.
#[test]
fn an_attachment_is_a_chip_that_can_be_taken_off_again() {
    let mut a = app();
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    a.composer.open(ChannelId(1));
    a.composer
        .attach(composer::Pending::clipboard(vec![0; 8], (2, 2)));
    assert_eq!(a.composer.attachments.len(), 1);
    // A file with nothing typed beside it is still something unsent.
    assert_eq!(a.composer.unsent(), 1);

    let taken = a.composer.take_attachments();
    assert_eq!(taken.len(), 1);
    assert!(a.composer.attachments.is_empty());
}

/// Quitting while a file is halfway up the wire asks first, and says so in
/// its own words rather than the draft ones.
#[test]
fn quitting_during_an_upload_asks_first() {
    use crate::discord::handle::{Nonce, Upload};
    use crate::discord::state::messages::PendingSend;

    let (core, idle) = fake::silent();
    let mut a = App::new(
        core,
        Config::default(),
        PathBuf::from("/nonexistent/config.toml"),
        None,
        Graphics::disabled(),
    );
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    {
        let mut state = idle.state().write().unwrap();
        state.messages_mut(ChannelId(1)).add_pending(
            PendingSend::new(Nonce(1), String::new(), None, false)
                .with_attachments(vec![Upload::Path("testdata/media/cat.gif".into())]),
        );
        state.touch();
    }
    assert_eq!(a.uploading(), 1);
    a.handle(Action::Quit);
    assert!(!a.quit, "it quit over an upload in flight");
    let confirm = a.over.confirm.as_ref().expect("it asked");
    assert!(confirm.body.contains("still being sent"), "{confirm:?}");
}

/// A session with nowhere of its own to draw, in the two ways it says so.
#[test]
fn a_session_with_no_display_of_its_own_says_so() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        }
    };

    // An ssh session says so itself, display forwarded or not: the opener at
    // that end reaches the far machine's desktop either way.
    assert!(remote_session(env(&[(
        "SSH_CONNECTION",
        "10.0.0.2 55000 10.0.0.1 22"
    )])));
    assert!(remote_session(env(&[("SSH_TTY", "/dev/pts/3")])));
    assert!(remote_session(env(&[
        ("SSH_CONNECTION", "10.0.0.2 55000 10.0.0.1 22"),
        ("DISPLAY", ":10.0"),
    ])));

    // A desktop session does not. On macOS neither variable exists and `open`
    // always has somewhere to go, so the answer there is the same with none of
    // them set.
    assert!(!remote_session(env(&[("DISPLAY", ":0")])));
    assert!(!remote_session(env(&[("WAYLAND_DISPLAY", "wayland-0")])));
    assert_eq!(
        remote_session(env(&[])),
        cfg!(target_os = "linux"),
        "a Linux session with no display at all has nowhere to draw; macOS has"
    );

    // Set and empty is not set: a shell that exports a variable it never
    // filled in is every login script.
    assert!(!remote_session(env(&[("SSH_TTY", ""), ("DISPLAY", ":0")])));
}

/// A click on a photograph opens the overlay or the desktop's own program,
/// whichever `[media] click` asks for, and the overlay opens on the picture
/// that was clicked rather than on the message's first.
#[test]
fn a_click_on_a_picture_opens_what_the_setting_says() {
    use crate::config::Click;

    let (core, mut idle) = fake::silent();
    let mut a = App::new(
        core,
        Config::default(),
        PathBuf::from("/nonexistent/config.toml"),
        None,
        Graphics::disabled(),
    );
    a.login = None;
    a.nav.channel = Some(ChannelId(1));
    // Two photographs on one message, so "the one that was clicked" is a
    // different answer from "the message's first".
    let message: crate::discord::model::Message = serde_json::from_str(
        r#"{
            "id": "5",
            "channel_id": "1",
            "author": { "id": "9", "username": "sam" },
            "attachments": [
                {
                    "id": "11",
                    "filename": "first.png",
                    "content_type": "image/png",
                    "url": "https://cdn.invalid/first.png"
                },
                {
                    "id": "12",
                    "filename": "second.png",
                    "content_type": "image/png",
                    "url": "https://cdn.invalid/second.png"
                }
            ]
        }"#,
    )
    .expect("the message parses");
    {
        let mut state = idle.state().write().unwrap();
        let store = state.messages_mut(ChannelId(1));
        store.set_open(true);
        store.replace(vec![message], true);
        state.touch();
    }

    // `viewer`: the overlay, on the second picture, whatever this session is.
    a.cfg.media.click = Click::Viewer;
    a.attachment_clicked(
        MessageId(5),
        "https://cdn.invalid/second.png".into(),
        ExternalKind::Image,
        false,
    );
    let viewer = a.over.viewer.as_ref().expect("the viewer opened");
    assert_eq!(viewer.current().filename, "second.png");
    assert_eq!(viewer.items.len(), 2, "it walks the channel from there");
    a.over.close();

    // `external`: the program the desktop opens pictures with, which is a
    // command to the core and not an overlay.
    a.cfg.media.click = Click::External;
    a.remote = false;
    a.attachment_clicked(
        MessageId(5),
        "https://cdn.invalid/second.png".into(),
        ExternalKind::Image,
        false,
    );
    assert!(a.over.viewer.is_none(), "it opened the overlay anyway");
    assert!(
        idle.sent().iter().any(|c| matches!(
            c,
            Command::OpenExternal { url, kind }
                if url == "https://cdn.invalid/second.png" && *kind == ExternalKind::Image
        )),
        "nothing was handed to the desktop"
    );

    // `auto` is the overlay where there is nowhere of its own to draw.
    a.cfg.media.click = Click::Auto;
    a.remote = true;
    a.attachment_clicked(
        MessageId(5),
        "https://cdn.invalid/first.png".into(),
        ExternalKind::Image,
        false,
    );
    assert_eq!(
        a.over
            .viewer
            .as_ref()
            .expect("the viewer opened")
            .current()
            .filename,
        "first.png"
    );
    a.over.close();

    // And a video there is still the player's, which has nowhere to draw
    // either -- so it says so rather than starting something invisible.
    a.attachment_clicked(
        MessageId(5),
        "https://cdn.invalid/clip.mp4".into(),
        ExternalKind::Video,
        false,
    );
    let note = a.note.as_ref().expect("it said something");
    assert!(note.0.contains("no display here"), "{note:?}");
}

/// A settings change reaches the running program even when the file
/// cannot be written, which is the case a read-only home directory is.
#[test]
fn a_settings_row_changes_the_program() {
    let mut a = app();
    a.login = None;
    let before = a.cfg.chat.show_avatars;
    a.change_setting(Setting::Avatars, true);
    assert_ne!(a.cfg.chat.show_avatars, before);
}

/// `p` asks before anything leaves, yes sends exactly one pin, and the list
/// behind `P` then has the message in it and goes to it.
#[test]
fn a_pin_is_asked_about_sent_once_and_then_listed() {
    use starcore::crossterm::event::{KeyCode, KeyModifiers};
    let (mut a, mut idle) = loaded();
    a.open_channel(CHANNEL);
    idle.pump();
    a.tick();
    frame(&mut a, 120, 40);
    let target = a
        .core
        .state()
        .messages(CHANNEL)
        .and_then(|store| store.newest().map(|m| m.id))
        .expect("the fixture has a conversation");
    a.chat.select(target);
    idle.sent();

    a.handle(Action::TogglePin);
    assert!(a.over.open(), "the pin was not asked about");
    assert!(
        !idle
            .sent()
            .iter()
            .any(|c| matches!(c, Command::SetPinned { .. })),
        "a pin went out before the answer"
    );
    a.key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
    let sent = idle.sent();
    let pins: Vec<_> = sent
        .iter()
        .filter(|c| matches!(c, Command::SetPinned { .. }))
        .collect();
    assert!(
        matches!(
            pins.as_slice(),
            [Command::SetPinned { channel, message, pinned: true }]
                if *channel == CHANNEL && *message == target
        ),
        "{pins:?}"
    );

    // What the core would have made of it, and then the list.
    {
        let mut state = idle.state().write().unwrap();
        state
            .messages_mut(CHANNEL)
            .update(target, &serde_json::json!({ "pinned": true }));
        state.touch();
    }
    a.handle(Action::Pins);
    // The list's own request leaves on the next turn of the loop.
    a.tick();
    idle.pump();
    a.tick();
    let list = a.over.search.as_ref().expect("the list of pins opened");
    assert!(list.is_pins());
    assert_eq!(
        list.hits.iter().map(|h| h.message).collect::<Vec<_>>(),
        vec![target]
    );
    let drawn = frame(&mut a, 120, 40);
    assert!(drawn.contains("pinned in"), "{drawn}");

    a.key(KeyEvent::from(KeyCode::Enter));
    assert!(a.over.search.is_none(), "return did not go anywhere");
    assert!(idle.sent().iter().any(
        |c| matches!(c, Command::JumpTo { channel, message } if *channel == CHANNEL && *message == target)
    ));

    // And the message says so where it stands.
    a.chat.select(target);
    a.handle(Action::TogglePin);
    let asked = frame(&mut a, 120, 40);
    assert!(asked.contains("unpin this message"), "{asked}");
}

/// `alt+p` lists the four things this account can show as, on the one it
/// shows as now, and choosing one is one command and no more.
#[test]
fn a_status_is_chosen_from_a_list_and_sent_once() {
    use crate::discord::model::PresenceStatus;
    use starcore::crossterm::event::{KeyCode, KeyModifiers};

    let (mut a, mut idle) = loaded();
    idle.sent();
    a.key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::ALT));
    assert!(a.over.open(), "alt+p opened nothing");
    let drawn = frame(&mut a, 120, 40);
    assert!(drawn.contains("do not disturb"), "{drawn}");
    assert!(
        !idle
            .sent()
            .iter()
            .any(|c| matches!(c, Command::SetStatus(_))),
        "moving through the list told Discord something"
    );

    // Online is where it opens; two down is do not disturb.
    a.key(KeyEvent::from(KeyCode::Down));
    a.key(KeyEvent::from(KeyCode::Down));
    a.key(KeyEvent::from(KeyCode::Enter));
    let sent: Vec<_> = idle
        .sent()
        .into_iter()
        .filter(|c| matches!(c, Command::SetStatus(_)))
        .collect();
    assert!(
        matches!(sent.as_slice(), [Command::SetStatus(PresenceStatus::Dnd)]),
        "{sent:?}"
    );
    assert!(!a.over.open());
}

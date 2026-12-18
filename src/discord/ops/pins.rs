//! What is pinned in a channel, and pinning one message.
//!
//! **Reading the pins is one request, made when somebody asks to see them.**
//! `CHANNEL_PINS_UPDATE` only says that the list changed; nothing here goes
//! and fetches it because of that. The list is carried on the event and never
//! reaches the message store, for the reason a search page does not: a pin can
//! be years older than the window somebody is reading, and jumping to one is
//! an ordinary `Command::JumpTo`.
//!
//! **Pinning is one message at a time, and nothing moves until Discord says
//! yes.** Unlike a reaction this is not optimistic. A pin is seen by everybody
//! in the channel and needs a permission this client does not compute, so the
//! honest thing to show before the answer is nothing; a refusal is a sentence
//! in the status line and the message is exactly as it was. There is no
//! command that pins or unpins more than the one message it names.

use crate::discord::handle::{Event, MessagesChange, Note, RequestId};
use crate::discord::http::{api, HttpError};
use crate::discord::snowflake::{ChannelId, MessageId};

use super::Ops;

/// `Command::LoadPins`.
pub async fn load(ops: &Ops, id: RequestId, channel: ChannelId) {
    let result = ops.rest(api::pins(&ops.http, channel)).await.map_err(|e| {
        tracing::debug!("the pins of {channel} did not come back: {e}");
        e.to_string()
    });
    ops.emit(Event::Pins {
        id,
        channel,
        result,
    });
}

/// `Command::SetPinned`.
pub async fn set(ops: &Ops, channel: ChannelId, message: MessageId, pinned: bool) {
    let sent = ops
        .rest(api::set_pinned(&ops.http, channel, message, pinned))
        .await;
    match sent {
        Ok(()) => {
            // The gateway will say so too, as a MESSAGE_UPDATE. This is the
            // same fact arriving first, so the mark does not wait for it.
            let changed = ops
                .state_mut()
                .messages_mut(channel)
                .update(message, &serde_json::json!({ "pinned": pinned }));
            if changed {
                ops.emit(Event::Messages(channel, MessagesChange::Updated(message)));
            }
            ops.note(Note::info(if pinned { "pinned" } else { "unpinned" }));
        }
        Err(e) => {
            tracing::warn!("could not change the pin on {message}: {e}");
            let what = if pinned { "pin" } else { "unpin" };
            let why = match &e {
                HttpError::Status { status: 403, .. } => {
                    "this account may not pin here".to_string()
                }
                other => other.to_string(),
            };
            ops.note(Note::warning("pin", format!("could not {what}: {why}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::harness;
    use super::*;
    use crate::discord::handle::NoteLevel;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const CHANNEL: ChannelId = ChannelId(7);
    const MESSAGE: MessageId = MessageId(500);

    fn seed(ops: &Ops) {
        let message: crate::discord::model::Message = serde_json::from_str(
            r#"{"id":"500","channel_id":"7","content":"hi",
                "author":{"id":"1","username":"sam"}}"#,
        )
        .unwrap();
        ops.state_mut()
            .messages_mut(CHANNEL)
            .replace(vec![message], true);
    }

    fn pinned(ops: &Ops) -> bool {
        ops.state()
            .message(CHANNEL, MESSAGE)
            .is_some_and(|m| m.pinned)
    }

    fn notes(events: &crossbeam_channel::Receiver<Event>) -> Vec<(NoteLevel, String)> {
        events
            .try_iter()
            .filter_map(|event| match event {
                Event::Note(note) => Some((note.level, note.text)),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn the_pins_are_asked_for_once_and_carried_on_the_event() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/channels/7/messages/pins"))
            .and(query_param("limit", "50"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "items": [{
                    "pinned_at": "2026-01-01T00:00:00Z",
                    "message": {
                        "id": "100", "channel_id": "7", "content": "the rules",
                        "pinned": true, "author": {"id": "2", "username": "alex"}
                    }
                }],
                "has_more": false
            })))
            .expect(1)
            .mount(&server)
            .await;

        let h = harness(&server.uri());
        load(&h.ops, RequestId(4), CHANNEL).await;

        let found = h
            .events
            .try_iter()
            .find_map(|event| match event {
                Event::Pins {
                    id,
                    channel,
                    result,
                } => Some((id, channel, result)),
                _ => None,
            })
            .expect("nothing answered");
        assert_eq!((found.0, found.1), (RequestId(4), CHANNEL));
        let pins = found.2.expect("the request failed");
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].content, "the rules");
        assert!(
            h.ops.state().message(CHANNEL, MessageId(100)).is_none(),
            "a pin is not put in the window somebody is reading"
        );
    }

    #[tokio::test]
    async fn a_failure_to_read_the_pins_is_an_answer_too() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/channels/7/messages/pins"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(serde_json::json!({"message": "Missing Access", "code": 50001})),
            )
            .mount(&server)
            .await;
        let h = harness(&server.uri());
        load(&h.ops, RequestId(1), CHANNEL).await;
        let failed = h.events.try_iter().any(|event| {
            matches!(event, Event::Pins { result: Err(reason), .. } if reason.contains("Missing Access"))
        });
        assert!(failed, "the overlay would wait for ever otherwise");
    }

    #[tokio::test]
    async fn a_pin_marks_the_message_only_once_discord_has_agreed() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/channels/7/messages/pins/500"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/channels/7/messages/pins/500"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;

        let h = harness(&server.uri());
        seed(&h.ops);
        set(&h.ops, CHANNEL, MESSAGE, true).await;
        assert!(pinned(&h.ops));
        assert_eq!(notes(&h.events), vec![(NoteLevel::Info, "pinned".into())]);

        set(&h.ops, CHANNEL, MESSAGE, false).await;
        assert!(!pinned(&h.ops));
        assert_eq!(notes(&h.events), vec![(NoteLevel::Info, "unpinned".into())]);
    }

    #[tokio::test]
    async fn a_refused_pin_changes_nothing_and_says_why() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/channels/7/messages/pins/500"))
            .respond_with(ResponseTemplate::new(403).set_body_json(
                serde_json::json!({"message": "Missing Permissions", "code": 50013}),
            ))
            .expect(1)
            .mount(&server)
            .await;

        let h = harness(&server.uri());
        seed(&h.ops);
        set(&h.ops, CHANNEL, MESSAGE, true).await;
        assert!(!pinned(&h.ops));
        let notes = notes(&h.events);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].0, NoteLevel::Warning);
        assert_eq!(notes[0].1, "could not pin: this account may not pin here");
    }
}

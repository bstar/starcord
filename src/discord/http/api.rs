//! Typed endpoints.
//!
//! One function per thing the client asks Discord to do, so that the route, the
//! request body and the response type sit together and a caller cannot pair a
//! path with the wrong shape.

use serde::{Deserialize, Serialize};

use crate::discord::handle::{EmojiRef, SearchPage};
use crate::discord::model::gif::{GifPage, GifResult, Suggestion, Trending};
use crate::discord::model::{Message, User};
use crate::discord::snowflake::{ChannelId, MessageId};

use super::route::{GifProvider, GifRequest, History, Route, SearchIn, SearchTerms, PAGE};
use super::{CaptchaAnswer, Http, HttpError};

/// The longest message this client will send.
///
/// Discord's own limit for an account without Nitro. It is checked here, before
/// a request is built, rather than by sending four thousand characters and
/// reading the 400 that comes back: a refused request is still a request, and
/// on a user account a rejected send is a line in somebody's ledger.
pub const MAX_CONTENT: usize = 2000;

/// The account the token belongs to.
///
/// This is how a token is validated: there is no "check this token" endpoint,
/// and a request that comes back 401 is the answer. It is also the first
/// request of every session, which makes it the one that discovers whether the
/// stored credential survived a password change.
pub async fn me(http: &Http) -> Result<User, HttpError> {
    http.request(Route::Me, None::<&()>).await
}

/// A page of a channel's history, newest first, as Discord returns it.
///
/// The order is not reversed here. `MessageStore` inserts by id and does not
/// care what order a page arrives in, and a client that reverses at the edge is
/// a client with two conventions.
pub async fn messages(
    http: &Http,
    channel: ChannelId,
    history: History,
) -> Result<Vec<Message>, HttpError> {
    http.request(
        Route::ChannelMessages {
            channel,
            history,
            limit: PAGE,
        },
        None::<&()>,
    )
    .await
}

/// Who a message is allowed to ping.
///
/// Sent explicitly on every message rather than left to the default, because
/// the default is "whatever the content parses to" and the reply case needs
/// `replied_user` set either way: a reply that pings when the sender chose not
/// to is the single most annoying thing a chat client can do.
#[derive(Debug, Clone, Serialize)]
pub struct AllowedMentions {
    /// The categories the content may ping. All three, because a person typing
    /// `@name` means to ping them; the reply toggle is the separate field.
    pub parse: &'static [&'static str],
    pub replied_user: bool,
}

impl AllowedMentions {
    pub fn new(replied_user: bool) -> Self {
        Self {
            parse: &["users", "roles", "everyone"],
            replied_user,
        }
    }
}

/// Where a reply points, on the way out.
#[derive(Debug, Clone, Serialize)]
pub struct ReplyTo {
    pub message_id: MessageId,
    pub channel_id: ChannelId,
    /// False, always: a reply to a message that has since been deleted should
    /// post as an ordinary message rather than fail.
    pub fail_if_not_exists: bool,
}

/// One file on an outgoing message.
///
/// `id` is a per-message index as a string — `"0"`, `"1"` — and not a snowflake.
/// It is what pairs this entry with the slot the upload went to, and Discord is
/// particular about it being a string.
#[derive(Debug, Clone, Serialize)]
pub struct AttachmentRef {
    pub id: String,
    pub filename: String,
    /// What `POST /channels/{id}/attachments` called the slot the bytes were
    /// put in. Absent on the multipart path, where the bytes are in the request.
    pub uploaded_filename: String,
}

/// `POST /channels/{id}/messages`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateMessage<'a> {
    pub content: &'a str,
    /// What ties the echo to the optimistic row already on screen. Discord
    /// returns it on the message, through the gateway as well as in the
    /// response body.
    pub nonce: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_reference: Option<ReplyTo>,
    pub allowed_mentions: AllowedMentions,
    pub tts: bool,
    /// Files already uploaded. Omitted entirely when there are none: a message
    /// carrying `"attachments": []` is a message Discord reads as "remove the
    /// attachments", which is only meaningful on an edit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentRef>,
}

/// Post a message.
///
/// Refuses anything over the length limit before a request is built.
pub async fn create_message(
    http: &Http,
    channel: ChannelId,
    body: &CreateMessage<'_>,
) -> Result<Message, HttpError> {
    if body.content.chars().count() > MAX_CONTENT {
        return Err(HttpError::Status {
            status: 400,
            code: 50035,
            message: format!("a message may be at most {MAX_CONTENT} characters"),
        });
    }
    http.request(Route::CreateMessage(channel), Some(body))
        .await
}

/// One file, asking for somewhere to put itself.
#[derive(Debug, Clone, Serialize)]
pub struct AttachmentSlotRequest<'a> {
    pub filename: &'a str,
    pub file_size: u64,
    /// The same per-message index that comes back on `AttachmentRef`.
    pub id: String,
}

#[derive(Debug, Clone, Serialize)]
struct CreateAttachments<'a> {
    files: &'a [AttachmentSlotRequest<'a>],
}

/// Somewhere to put one file.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AttachmentSlot {
    /// The index this slot answers, echoed back. A number here, not a string.
    #[serde(default)]
    pub id: u32,
    /// A signed, short-lived URL on somebody else's storage. Never sent a
    /// token; see `Http::put_bytes`.
    #[serde(default)]
    pub upload_url: String,
    /// What to call the file when the message that carries it is posted.
    #[serde(default)]
    pub upload_filename: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AttachmentSlots {
    #[serde(default)]
    pub attachments: Vec<AttachmentSlot>,
}

/// Ask for somewhere to put files, before the message that carries them.
///
/// This is the first of the three requests an attachment takes. It can be
/// refused — a 403 or a 404 here means the endpoint is not available to this
/// account or this channel — and the caller then falls back to putting the
/// bytes in the message itself. See `ops::upload`.
pub async fn create_attachments(
    http: &Http,
    channel: ChannelId,
    files: &[AttachmentSlotRequest<'_>],
) -> Result<AttachmentSlots, HttpError> {
    http.request(
        Route::CreateAttachments(channel),
        Some(&CreateAttachments { files }),
    )
    .await
}

/// One file, as it goes up inside the message.
pub struct MultipartFile {
    pub filename: String,
    pub content_type: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

/// Post a message with the files inside it.
///
/// The older of Discord's two ways, and the fallback: the body is a multipart
/// form whose `payload_json` part is the same JSON the ordinary path sends, and
/// whose `files[n]` parts are the bytes. It is one request rather than three,
/// which sounds better until the file is twenty megabytes and a 429 on the
/// message route means sending all of them again.
pub async fn create_message_with_files(
    http: &Http,
    channel: ChannelId,
    body: &CreateMessage<'_>,
    files: &[MultipartFile],
) -> Result<Message, HttpError> {
    if body.content.chars().count() > MAX_CONTENT {
        return Err(HttpError::Status {
            status: 400,
            code: 50035,
            message: format!("a message may be at most {MAX_CONTENT} characters"),
        });
    }
    let payload = serde_json::to_string(body).map_err(HttpError::Decode)?;

    http.request_multipart(Route::CreateMessage(channel), || {
        let mut form = reqwest::multipart::Form::new().text("payload_json", payload.clone());
        for (index, file) in files.iter().enumerate() {
            let part = reqwest::multipart::Part::bytes(file.bytes.as_ref().clone())
                .file_name(file.filename.clone())
                .mime_str(&file.content_type)
                .unwrap_or_else(|_| {
                    reqwest::multipart::Part::bytes(file.bytes.as_ref().clone())
                        .file_name(file.filename.clone())
                });
            form = form.part(format!("files[{index}]"), part);
        }
        form
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
struct EditMessage<'a> {
    content: &'a str,
}

pub async fn edit_message(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
    content: &str,
) -> Result<Message, HttpError> {
    if content.chars().count() > MAX_CONTENT {
        return Err(HttpError::Status {
            status: 400,
            code: 50035,
            message: format!("a message may be at most {MAX_CONTENT} characters"),
        });
    }
    http.request(
        Route::EditMessage(channel, message),
        Some(&EditMessage { content }),
    )
    .await
}

pub async fn delete_message(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
) -> Result<(), HttpError> {
    http.request(Route::DeleteMessage(channel, message), None::<&()>)
        .await
}

/// Put this account's reaction on a message.
///
/// A `PUT`, so sending it twice is the same as sending it once: a double click
/// on a reaction chip should not be two requests with two different outcomes.
pub async fn add_reaction(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
    emoji: &EmojiRef,
) -> Result<(), HttpError> {
    http.request(
        Route::AddReaction(channel, message, emoji.clone()),
        None::<&()>,
    )
    .await
}

/// Take it off again. Only ever this account's own: there is no route here for
/// removing somebody else's reaction, which is a moderation action.
pub async fn remove_reaction(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
    emoji: &EmojiRef,
) -> Result<(), HttpError> {
    http.request(
        Route::RemoveReaction(channel, message, emoji.clone()),
        None::<&()>,
    )
    .await
}

/// What is pinned in a channel, newest pin first.
///
/// Like a search, this is returned and not stored: a pin can be years older
/// than anything in the window somebody is reading.
pub async fn pins(
    http: &Http,
    channel: ChannelId,
) -> Result<Vec<std::sync::Arc<Message>>, HttpError> {
    let response: serde_json::Value = http.request(Route::Pins(channel), None::<&()>).await?;
    Ok(pins_of(response))
}

/// The messages in a pins response, whichever of its two shapes arrived.
///
/// Discord has served this as a bare array of messages and, since the pin
/// limit was raised, as `{items: [{pinned_at, message}], has_more}`. Both are
/// read, for the reason READY's two shapes are: Discord has shipped both.
/// One entry that does not parse is skipped and does not cost the list.
fn pins_of(response: serde_json::Value) -> Vec<std::sync::Arc<Message>> {
    let entries = match response {
        serde_json::Value::Array(entries) => entries,
        serde_json::Value::Object(mut object) => match object.remove("items") {
            Some(serde_json::Value::Array(entries)) => entries,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let message = match entry {
                serde_json::Value::Object(mut object) if object.contains_key("message") => {
                    object.remove("message")?
                }
                other => other,
            };
            match serde_json::from_value::<Message>(message) {
                Ok(message) => Some(std::sync::Arc::new(message)),
                Err(e) => {
                    tracing::debug!("a pinned message did not parse: {e}");
                    None
                }
            }
        })
        .collect()
}

/// Pin a message, or take its pin off.
///
/// A `PUT` and a `DELETE`, so asking twice is asking once. Whether this
/// account may is Discord's to say: the answer to somebody without the
/// permission is a 403, and it is reported as one.
pub async fn set_pinned(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
    pinned: bool,
) -> Result<(), HttpError> {
    let route = if pinned {
        Route::Pin(channel, message)
    } else {
        Route::Unpin(channel, message)
    };
    http.request(route, None::<&()>).await
}

/// The typing indicator.
///
/// Rate-limited by the caller rather than here: see `ops::typing`, which sends
/// at most one every nine seconds per channel. This is the request, not the
/// policy.
pub async fn typing(http: &Http, channel: ChannelId) -> Result<(), HttpError> {
    http.request(Route::Typing(channel), None::<&()>).await
}

/// The ack body, which is `{"token": null}` and not an empty object.
///
/// The token here is not a session token — it is an opaque value Discord's own
/// client echoes back from a previous ack, and null is what a client that does
/// not track them sends. It is spelled out rather than omitted because an ack
/// with no body at all is a 400.
#[derive(Debug, Clone, Serialize)]
struct AckBody {
    token: Option<String>,
}

/// What an ack returns, which is a new token to echo next time. Parsed and
/// discarded: nothing here reads it, and a response shape that changes should
/// not fail the ack.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AckResponse {
    #[serde(default)]
    pub token: Option<String>,
}

/// Mark a message, and everything before it, read.
pub async fn ack(
    http: &Http,
    channel: ChannelId,
    message: MessageId,
) -> Result<AckResponse, HttpError> {
    http.request(Route::Ack(channel, message), Some(&AckBody { token: None }))
        .await
}

/// Exchange a scanned QR ticket for a token.
///
/// Defined and unused: the remote-auth state machine that produces a ticket
/// arrives at M5, and the route belongs with its siblings rather than appearing
/// beside the websocket that happens to need it.
#[derive(Debug, Serialize)]
pub struct RemoteAuthLogin<'a> {
    pub ticket: &'a str,
}

/// The reply, whose `encrypted_token` is RSA-OAEP sealed to the key this client
/// generated for the QR handshake.
#[derive(Debug, Deserialize)]
pub struct RemoteAuthToken {
    pub encrypted_token: String,
}

pub async fn remote_auth_login(http: &Http, ticket: &str) -> Result<RemoteAuthToken, HttpError> {
    http.request(Route::RemoteAuthLogin, Some(&RemoteAuthLogin { ticket }))
        .await
}

/// The exchange again, with the captcha Discord asked for answered.
pub async fn remote_auth_login_solved(
    http: &Http,
    ticket: &str,
    answer: &CaptchaAnswer,
) -> Result<RemoteAuthToken, HttpError> {
    http.request_solved(Route::RemoteAuthLogin, &RemoteAuthLogin { ticket }, answer)
        .await
}

/// `POST /attachments/refresh-urls`.
#[derive(Debug, Serialize)]
struct RefreshUrls<'a> {
    attachment_urls: &'a [String],
}

/// One re-signed URL. `original` comes back so a batch can be matched up; this
/// client sends one at a time and still reads it, because a response that
/// answers a different question is worth noticing.
#[derive(Debug, Clone, Deserialize)]
pub struct RefreshedUrl {
    #[serde(default)]
    pub original: String,
    pub refreshed: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RefreshedUrls {
    #[serde(default)]
    pub refreshed_urls: Vec<RefreshedUrl>,
}

/// Re-sign attachment URLs that have expired.
///
/// Discord's attachment links carry an expiry and a signature and stop working
/// after a few hours. The bytes have not moved; only the signature has lapsed.
/// This is the one endpoint that says so, and it is why a 403 or a 404 on an
/// attachment is worth exactly one retry rather than being cached as a failure.
pub async fn refresh_attachment_urls(
    http: &Http,
    urls: &[String],
) -> Result<RefreshedUrls, HttpError> {
    http.request(
        Route::RefreshAttachmentUrls,
        Some(&RefreshUrls {
            attachment_urls: urls,
        }),
    )
    .await
}

/// `POST /users/@me/channels`.
#[derive(Debug, Serialize)]
struct CreateDm {
    /// One id. Group DMs take several, and this client does not create them.
    recipients: Vec<crate::discord::snowflake::UserId>,
}

/// Open a DM channel with one person.
///
/// The rule that makes this safe is not here: `ops::open::open_dm` refuses
/// unless the other account is already a friend. This is the request.
pub async fn create_dm(
    http: &Http,
    user: crate::discord::snowflake::UserId,
) -> Result<crate::discord::model::Channel, HttpError> {
    http.request(
        Route::CreateDm,
        Some(&CreateDm {
            recipients: vec![user],
        }),
    )
    .await
}

/// What a search came back with, before the groups are unpicked.
///
/// Discord answers a search with an array of *groups*: each one is the message
/// that matched plus the couple on either side of it, and the match itself is
/// marked `hit`. The messages stay as raw JSON here so that the flag can be
/// read without teaching `Message` about a field that only exists in this one
/// response.
#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    total_results: u32,
    #[serde(default)]
    messages: Vec<Vec<Box<serde_json::value::RawValue>>>,
    /// Present instead of results when the server has not finished indexing
    /// the guild. It is a 202 rather than an error, which is why it has to be
    /// noticed here.
    #[serde(default)]
    retry_after: Option<f64>,
    #[serde(default)]
    documents_indexed: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct Hit {
    #[serde(default)]
    hit: bool,
}

/// Search a guild or a channel.
///
/// Results are returned, not stored: see [`crate::discord::handle::SearchPage`]
/// for why they must not reach the message store.
pub async fn search(
    http: &Http,
    scope: SearchIn,
    query: &SearchTerms,
) -> Result<SearchPage, HttpError> {
    let route = Route::Search {
        scope,
        query: query.clone(),
    };
    let response: SearchResponse = http.request(route, None::<&()>).await?;

    if let Some(retry) = response.retry_after {
        let indexed = response.documents_indexed.unwrap_or(0);
        return Err(HttpError::Status {
            status: 202,
            code: 110000,
            message: format!(
                "the server is still indexing its messages ({indexed} so far);                  try again in about {retry:.0}s"
            ),
        });
    }

    let mut messages = Vec::with_capacity(response.messages.len());
    for group in &response.messages {
        // The match, or -- if nothing in the group is flagged, which happens on
        // a channel search -- the first of them.
        let chosen = group
            .iter()
            .find(|raw| {
                serde_json::from_str::<Hit>(raw.get())
                    .map(|h| h.hit)
                    .unwrap_or(false)
            })
            .or_else(|| group.first());
        let Some(raw) = chosen else { continue };
        match serde_json::from_str::<Message>(raw.get()) {
            Ok(message) => messages.push(std::sync::Arc::new(message)),
            // One unparseable result must not cost the page.
            Err(e) => tracing::debug!("a search result did not parse: {e}"),
        }
    }

    Ok(SearchPage {
        total: response.total_results,
        messages,
        offset: query.offset,
    })
}

/// What everybody is posting today.
pub async fn gifs_trending(http: &Http, provider: &GifProvider) -> Result<GifPage, HttpError> {
    let route = Route::Gifs(GifRequest::Trending);
    let path = route.path_with(provider).into_owned();
    let trending: Trending = http.request_at(route, &path, None::<&()>).await?;
    Ok(GifPage {
        categories: trending.categories().to_vec(),
        results: trending.into_results(),
        suggestions: Vec::new(),
    })
}

/// GIFs matching some text.
pub async fn gifs_search(
    http: &Http,
    provider: &GifProvider,
    query: &str,
) -> Result<GifPage, HttpError> {
    let route = Route::Gifs(GifRequest::Search(query.to_string()));
    let path = route.path_with(provider).into_owned();
    let results: Vec<GifResult> = http.request_at(route, &path, None::<&()>).await?;
    Ok(GifPage {
        results,
        ..Default::default()
    })
}

/// Search *terms* matching some text, for completing what is being typed.
pub async fn gifs_suggest(
    http: &Http,
    provider: &GifProvider,
    prefix: &str,
) -> Result<GifPage, HttpError> {
    let route = Route::Gifs(GifRequest::Suggest(prefix.to_string()));
    let path = route.path_with(provider).into_owned();
    let suggestions: Vec<Suggestion> = http.request_at(route, &path, None::<&()>).await?;
    Ok(GifPage {
        suggestions: suggestions.into_iter().map(Suggestion::into_text).collect(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(id: u64) -> serde_json::Value {
        serde_json::json!({
            "id": id.to_string(),
            "channel_id": "7",
            "content": "kept",
            "pinned": true,
            "author": {"id": "2", "username": "alex"}
        })
    }

    #[test]
    fn pins_are_read_from_either_shape_and_a_bad_one_is_skipped() {
        let ids = |v| pins_of(v).iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(
            ids(serde_json::json!([pin(3), pin(1)])),
            vec![MessageId(3), MessageId(1)]
        );
        assert_eq!(
            ids(serde_json::json!({
                "items": [
                    {"pinned_at": "2026-01-01T00:00:00Z", "message": pin(3)},
                    {"pinned_at": "2026-01-01T00:00:00Z", "message": {"id": []}},
                    {"pinned_at": "2025-01-01T00:00:00Z", "message": pin(1)}
                ],
                "has_more": false
            })),
            vec![MessageId(3), MessageId(1)]
        );
        assert!(pins_of(serde_json::json!({"items": 4})).is_empty());
        assert!(pins_of(serde_json::json!("no")).is_empty());
    }

    #[test]
    fn a_pin_and_its_removal_are_one_path_and_two_allowances() {
        let (pin, unpin) = (
            Route::Pin(ChannelId(7), MessageId(9)),
            Route::Unpin(ChannelId(7), MessageId(9)),
        );
        assert_eq!(pin.path(), "/channels/7/messages/pins/9");
        assert_eq!(pin.path(), unpin.path());
        assert_eq!(pin.method(), reqwest::Method::PUT);
        assert_eq!(unpin.method(), reqwest::Method::DELETE);
        assert_ne!(pin.bucket(), unpin.bucket());
        assert_eq!(
            pin.bucket(),
            Route::Pin(ChannelId(7), MessageId(10)).bucket(),
            "the message is not part of the allowance"
        );
        assert_eq!(
            Route::Pins(ChannelId(7)).path(),
            "/channels/7/messages/pins?limit=50"
        );
    }

    fn any_json() -> impl proptest::strategy::Strategy<Value = serde_json::Value> {
        use proptest::prelude::*;
        let leaf = prop_oneof![
            Just(serde_json::Value::Null),
            any::<bool>().prop_map(serde_json::Value::from),
            any::<i64>().prop_map(serde_json::Value::from),
            "[a-z0-9_ ]{0,12}".prop_map(serde_json::Value::from),
        ];
        leaf.prop_recursive(4, 48, 6, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..6).prop_map(serde_json::Value::from),
                proptest::collection::vec(
                    (
                        prop_oneof![
                            Just("items".to_string()),
                            Just("message".to_string()),
                            Just("id".to_string()),
                            Just("author".to_string()),
                            "[a-z_]{1,8}"
                        ],
                        inner
                    ),
                    0..6
                )
                .prop_map(|pairs| serde_json::Value::Object(pairs.into_iter().collect())),
            ]
        })
    }

    proptest::proptest! {
        /// Whatever comes back, reading it for pins neither panics nor
        /// invents a message out of something that was not one.
        #[test]
        fn any_json_is_read_for_pins_without_panicking(value in any_json()) {
            let entries = match &value {
                serde_json::Value::Array(a) => a.len(),
                serde_json::Value::Object(o) => o
                    .get("items")
                    .and_then(|i| i.as_array())
                    .map_or(0, Vec::len),
                _ => 0,
            };
            proptest::prop_assert!(pins_of(value).len() <= entries);
        }
    }

    #[test]
    fn a_refresh_asks_by_url_and_answers_by_url() {
        let body = serde_json::to_value(RefreshUrls {
            attachment_urls: &["https://cdn.discordapp.com/attachments/1/2/a.png".to_string()],
        })
        .unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "attachment_urls": ["https://cdn.discordapp.com/attachments/1/2/a.png"]
            })
        );

        // `original` is optional, because a response that omits it is still an
        // answer to a batch of one.
        let answer: RefreshedUrls = serde_json::from_str(
            r#"{"refreshed_urls":[{"refreshed":"https://cdn.discordapp.com/a?ex=1"}]}"#,
        )
        .unwrap();
        assert_eq!(answer.refreshed_urls.len(), 1);
        assert_eq!(answer.refreshed_urls[0].original, "");
        assert!(answer.refreshed_urls[0].refreshed.contains("ex=1"));
    }

    #[test]
    fn the_login_body_is_just_a_ticket() {
        let body = serde_json::to_value(RemoteAuthLogin { ticket: "abc" }).unwrap();
        assert_eq!(body, serde_json::json!({"ticket": "abc"}));
    }

    #[test]
    fn an_ack_sends_a_null_token_rather_than_an_empty_object() {
        let body = serde_json::to_value(AckBody { token: None }).unwrap();
        assert_eq!(body, serde_json::json!({"token": null}));
    }

    #[test]
    fn a_plain_message_carries_its_nonce_and_no_reply() {
        let body = CreateMessage {
            content: "hello",
            nonce: "81237712343".into(),
            message_reference: None,
            allowed_mentions: AllowedMentions::new(false),
            tts: false,
            attachments: Vec::new(),
        };
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(value["content"], "hello");
        assert_eq!(
            value["nonce"], "81237712343",
            "without the nonce the echo cannot find the row it belongs to"
        );
        assert!(
            value.get("message_reference").is_none(),
            "an ordinary message must not carry an empty reference"
        );
        assert_eq!(
            value["allowed_mentions"]["parse"],
            serde_json::json!(["users", "roles", "everyone"])
        );
        assert_eq!(value["allowed_mentions"]["replied_user"], false);
    }

    #[test]
    fn a_reply_says_whether_it_pings() {
        for ping in [true, false] {
            let body = CreateMessage {
                content: "answer",
                nonce: "1".into(),
                message_reference: Some(ReplyTo {
                    message_id: MessageId(9),
                    channel_id: ChannelId(8),
                    fail_if_not_exists: false,
                }),
                allowed_mentions: AllowedMentions::new(ping),
                tts: false,
                attachments: Vec::new(),
            };
            let value = serde_json::to_value(&body).unwrap();
            assert_eq!(value["message_reference"]["message_id"], "9");
            assert_eq!(value["message_reference"]["channel_id"], "8");
            assert_eq!(
                value["message_reference"]["fail_if_not_exists"], false,
                "a reply to a deleted message should post, not fail"
            );
            assert_eq!(value["allowed_mentions"]["replied_user"], ping);
        }
    }
}

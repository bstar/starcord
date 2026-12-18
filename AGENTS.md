# Working notes

Context that is not derivable from the code or the history, kept here rather
than in any one machine's notes because this is developed on both Linux and
macOS, with more than one assistant, and the repository is the only thing all
of them see.

This file is the only assistant-facing notes file in the repository. Do not add
a tool-specific notes file or directory beside it; every assistant reads
`AGENTS.md`.

## Commits

Commit each change on `main` once it builds and its tests pass, and push it.
One commit is one logical change: a feature, a fix, a refactor, a docs update,
a dependency bump. Work that spans several of these is several commits, staged
by path and made as each part is done, not at the end of a session. Do not leave
tested work uncommitted or unpushed between sessions, and never make empty or
filler commits. Work that does not build or pass its tests stays uncommitted.

## Building

Use the Nix flake for all builds and checks. Do not assume `cargo` is on the
ambient `PATH`.

```sh
nix develop -c cargo build --release
nix develop -c cargo test --all
```

There are no system libraries. That is unusual enough to be worth stating: TLS
is rustls with the `ring` provider, the keyring reaches secret-service through
zbus rather than libdbus, notifications default to zbus for the same reason,
and nothing in the tree runs bindgen. A change that adds a `-sys` crate has to
add the library to `flake.nix` and the apt line to `.github/workflows/ci.yml`
in the same commit.

## STAR/CORE

The shared foundation — paths, logging, private file writes, themes, the dock
layout engine, text entry, wrapping, terminal images — lives in `starcore`, the
crate STAR/AMP uses too. It is a git dependency pinned to a revision -- a tag
where there is one to point at -- and the flake takes it from the revision
`Cargo.lock` names through `cargoLock.allowBuiltinFetchGit`.

It is also the one copy of `ratatui`, `crossterm`, `ratatui-image` and `image`
in the tree. Everything under `src/ui/` reaches them through `starcore::`, and
none of the four is a direct dependency: a widget built against a second copy
of ratatui does not satisfy a signature expecting the first, and the compiler
reports that as two versions carrying the same number.

`src/paths.rs` is a name for `starcore::paths::Paths` and nothing else, since
0.2 gave the shared type the `session_file()` and `media_cache_dir()` it was
missing. Keep the name: the core takes `crate::paths::Paths` by value
throughout, and `PATHS` is the one place this application's three identifying
strings are written down. `src/logging.rs` stays local.

`image` is a direct dependency as well as STAR/CORE's re-export: the media core
decodes with it and needs the four formats Discord serves. Cargo unifies the
two requirements onto one version, and `cargo tree -d` must keep saying so,
because an `RgbaImage` from one copy is not an `RgbaImage` to the other.

A local checkout is used through an uncommitted `.cargo/config.toml`:

```toml
[patch."https://github.com/bstar/starcore"]
starcore = { path = "../starcore" }
```

`.gitignore` already covers it, and it has to be taken away again before
anything is committed: with the patch in place `cargo` rewrites the `starcore`
entry in `Cargo.lock` to the path, and a lock file with no git source in it is
one the flake cannot build. Every public `starcore` item has four consumers; check
STAR/AMP, STAR/FOLD and STAR/WIRE before changing a signature.

## Shared panes

`ui/layout.rs` supplies application sizing/opening policy to CORE's `panes`
engine. Solved rectangles drive rendering, hit testing and focus. User collapse
and viewport fallback have separate reasons. Keep the core model independent
of presentation and preserve the application's accordion/reader behavior.

## Nothing under src/discord/ draws

No `ratatui`, no `crossterm`, no `crate::ui` anywhere under `src/discord/`.
A test in `discord/mod.rs` greps the module's own sources and fails if any of
them appear.

This is not tidiness. It is why `starcord probe` can exercise the whole
protocol with no terminal attached, why the gateway and the state machine are
testable from fixtures, and why a rendering change cannot break a protocol. The
core owns the truth behind an `RwLock` and emits `Event`s that are only
*notifications*: the UI may coalesce or drop them and still render the truth on
the next frame, which is what makes a bounded event channel safe.

The dependency runs the other way as well. `src/ui/` never reaches into
`discord::state` internals; it talks to `Handle` and to the read-side query API
on `State`, and `Handle::from_parts` exists so the UI can be driven by a fake
core in tests.

## The token

A token is written in exactly two places: the OS keyring, or `credentials.toml`
at mode 0600 when there is no keyring. Never the config file, never the session
file, never the log, never an error message, never `stdout`, and never a
command-line argument — `probe` reads it from standard input for that reason,
because argv is world-readable in `/proc`.

`Token`'s `Debug` prints `Token(<redacted>)`, so a `{:?}` on any struct that
transitively holds one is safe. Keep it that way; a derived `Debug` on a new
type that holds a token is a leak.

An upload goes to a host Discord does not control -- the slot endpoint hands
back a signed URL on Google's storage -- so `Http::put_bytes` goes out on the
same tokenless client as `download()`, for the same reason.

`download()` in `http/mod.rs` sends only a `User-Agent`. Attachment and avatar
URLs point at `cdn.discordapp.com` and at media proxies, and an
`Authorization` header on a request to a host Discord does not control is how a
session gets handed to somebody else. It also refuses anything that is not
https. The one exception is `Http::insecure`, true only when the base was
deliberately pointed at a non-https URL, which nothing but a test against a
local mock server does — there is no way to set it from configuration.

The QR login has a second secret with the same rules. `auth::remote::Keys`
holds the RSA private key every payload in that handshake is sealed to, and its
`Debug` prints `Keys(<redacted>)`. The nonce, the ticket and the decrypted
token are never logged at any level, including `trace`.

## The account-safety boundary

STAR/CORD signs in as a user account, because there is no other way for a
terminal client to read your DMs. The position it takes is that the client does
only what a person at the keyboard does, and that is enforced by what `Command`
can express rather than by intention:

- Absent by design: friend requests, relationship changes, guild join and
  leave, invite use or creation, DMs to non-friends, bulk operations of any
  kind, profile scraping.
- One `ClientProps` instance produces the IDENTIFY properties, the
  `X-Super-Properties` header, the `User-Agent` and the remote-auth socket's
  headers, so they cannot drift apart and describe two different clients.
- IDENTIFY presence is `online` with no activities, until somebody chooses
  otherwise from `alt+p`: then it is what they chose, as one op 3 on the live
  socket and on every IDENTIFY after it for as long as the program runs. The
  choice is a list and not a key that steps, so one choice is one payload. No
  Rich Presence — that is STAR/AMP's job, over the local desktop IPC socket,
  with no token involved.
- Typing is sent at most every nine seconds per channel, acks are coalesced to
  the highest id per channel per second and never sent for a channel the user
  is not looking at, member ranges are requested only for the open guild, and
  history is one request per channel.
- The GIF picker and the message search are a text box somebody types into, so
  the core -- not whatever is calling it -- keeps their requests three hundred
  milliseconds apart and drops one that is overtaken while it waits. A caller
  may search on every keystroke; what leaves the machine is one request per
  pause. `gifs::Spacer` is the gate, and both use it.
- `OpenDm` is refused unless the other account is already a friend, and a DM
  that already exists is opened rather than asked for again. A stranger reaches
  this client through a conversation they already have, or not at all.
- Reactions are this account's own, both ways. There is no route for removing
  somebody else's; that is a moderation action.

A pull request that adds an automated action needs an argument that starts with
why a human would have pressed a key for it.

## What has to be confirmed against a live session

The core was written from userdoccers (`docs.discord.food`) and from reading —
not copying — concord, endcord and discordo. Several things there are
descriptions of behaviour rather than a specification, and the notes below say
which ones are still guesses. Replace this section with what was observed, do
not leave it as folklore.

- **The READY shape** under the capabilities this client identifies with.
  `read_state` is accepted both as a bare array and as
  `{version, partial, entries}`; a guild is accepted both flat and as
  `{id, properties, channels, ...}`. Both stay supported whatever the first
  recording shows, because Discord has shipped both.
- **`op 37` versus `op 14`** for member-list subscriptions. 37 is what the web
  client sends today; 14 is kept behind `legacy_lazy_request`, and
  `starcord probe --channel <id> --legacy-lazy-request` sends it. Either way the
  opcode that went out is printed, because a subscription Discord ignores looks
  exactly like one it accepted: no error comes back, the member list simply
  never arrives.
- **The exact IDENTIFY payload**, in particular whether `capabilities` as sent
  here changes the READY shape.
- **The pinned build number.** `PINNED_BUILD_NUMBER` in `props.rs` is a
  last-resort fallback behind live discovery and a 24-hour cache; the comment
  there records when it was taken and from where.

The QR login settled one of these and left another. **The `nonce_proof` reply
is the base64url, unpadded, of the SHA-256 of the decrypted nonce**, not the
nonce itself — a live handshake against `remote-auth-gateway.discord.gg` on
2026-09-13 got past that step and came back with a fingerprint, which a wrong
proof cannot do (the failure is a close 4002). `PROOF_IS_HASHED` in
`auth/remote.rs` is kept as a constant so the other answer stays one line away.
**Everything after the scan is settled too**, by a phone on 2026-09-14: the
`pending_ticket` payload is `id:discriminator:avatar:username`, the
`pending_login` exchange is `POST /users/@me/remote-auth/login {ticket}`, and
the token unseals with the same key. What that day also found is that
**Discord may answer the exchange with a captcha** (`400`, `captcha_key`), on
a machine or network it does not trust, whatever the request looks like — the
web client on the same machine got the same challenge. `auth/captcha.rs`
serves Discord's hCaptcha widget on a loopback page, opens the browser, and
retries with `X-Captcha-Key`/`X-Captcha-Rqtoken`/`X-Captcha-Session-Id`, which
is what Discord's own client does after its modal closes. hCaptcha serves
Discord's site key to `127.0.0.1` (checked against `checksiteconfig`); the
`rqdata` goes in through `setData`, without which the answer is refused.

There is one more, added with the message milestone: **whether a `nonce` sent
on a `POST /messages` comes back on the gateway echo** as well as in the
response body. The optimistic-send path assumes it does, and falls back to the
response body after ten seconds if no echo carrying it arrives.
`starcord probe --channel <id> --send "…"` prints both, so a live session says
which happened.

And one with pins: **the routes are `GET /channels/{id}/messages/pins` and
`PUT`/`DELETE /channels/{id}/messages/pins/{message}`**, the ones that replaced
`/channels/{id}/pins`, written from the documented change and not yet seen to
work for a user account. `api::pins_of` reads both the bare array the old
route answered with and `{items: [{pinned_at, message}]}`, so the answer's
shape is not in doubt; the path is. A 404 on opening the list is the sign.

`STARCORD_RECORD_GATEWAY=<dir> starcord probe --token-from-stdin` writes every
dispatch as `<seq>_<event>.json`. `testdata/gateway/README.md` has the scrub
procedure. The fixture in that directory today is **synthetic**, hand-written
from the documented field lists, and says so.

## Pictures are named, not addressed

`MediaKey` names a picture by what it is — a user and a hash, a message and an
attachment id — and never by where it currently lives. Discord's attachment
URLs are signed with `ex`, `is` and `hm`, and the signature is regenerated
every few hours for bytes that never change. A key built out of one would miss
the cache on every refresh, and a UI holding one would redraw the same picture
as a new one. `media::cache::canonical` strips the three parameters back off
before the bytes are named on disk; a 403 or a 404 on an attachment is a stale
link rather than a missing file and is worth exactly one `refresh-urls` round
trip, and no more.

Decoding assumes the bytes are hostile. The header is read and checked before
anything is decoded, so a small file declaring itself forty thousand pixels on
a side is refused rather than believed; an animation is capped at three hundred
frames or fifty million pixels and falls back to its first frame past either.
Everything decoded goes through `spawn_blocking`: it is the one genuinely
CPU-bound thing in the core, and the runtime has two worker threads.

## Tests

In-module `#[cfg(test)]`, as in STAR/AMP. Anything that parses foreign input
gets a proptest as well as table tests — the inflater, the model
deserialisers, the markdown parser. `cargo test` must pass on a machine that
has never logged in; anything needing an account is gated on
`STARCORD_TEST_TOKEN`.

## Release targets

Release Linux through Nix and AppImage, and macOS through the native Apple
Silicon archive (Nix remains available there too). Do not restore Debian, Arch
or standalone Linux tarball build jobs. `scripts/build-dist.sh` accepts only
`nix`, `appimage` and `macos`; branch release dispatches build artifacts without
publishing, while version tags create a draft release.

## CORE 0.13 candidate compatibility

Development main pins an immutable CORE 0.13 candidate revision with a git-sourced
lockfile, so ordinary builds need no sibling checkout. This is an unreleased
testing candidate; use immutable version tags when making a framework release.
Keep dependency updates in their own commit, with the manifest and lock together.

`scripts/check-core.sh` checks every target and feature against the sibling CORE
checkout in a disposable tracked copy. `STAR_CORE_CHECKOUT` selects another
candidate. No candidate path or path-patched lock is committed. Live canvases
and embedded input are opt-in; ordinary application keys, media, SSH and
presentation retain their current contracts.

The current pin aligns the shared engines and public UI candidate. It does not
complete this application's migration to `ui::application::Host`; retain that
migration and its behavioral/visual acceptance as separate work.

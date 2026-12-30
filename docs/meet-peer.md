# graphlink-meet: a Google Meet participant as a graph

**Not verified against the real Google Meet.** Meet's page changes without notice and cannot be reached from the tests. Every Meet-specific selector and phrase is in one file, `graphlink-meet/src/dom.js`, as guesses of what Meet's DOM looks like. Everything else (the peer, its entities, joining, waiting, captions, chat, leaving, exiting) is tested against a local fake meeting page that mimics those guesses (`graphlink-meet/tests/common/fake.rs`). Expect to fix `dom.js` against the live site on the first real run.

A peer that lets a mind join a Google Meet meeting as a participant, in the Chrome of the machine, and take part in text: it reads the live captions (what is said) and writes in the meeting chat. Speaking aloud is not built.

It drives Chrome the way [graphlink-browser](browser-peer.md) does (the same library code: the browser lookup `--chrome`/`CHROME`/PATH, the one browser process, the tab on its own thread, `page::eval`), one tab per meeting. The page is read by its DOM; the peer has no timer of its own beyond `--nap-ms` (each turn reads every meeting once and does at most one step of joining).

## Entities (`<ns>::`, `meet` by default)

| entity | who writes | props |
|---|---|---|
| `Meeting:<key>` | the seat: `url` (`https://meet.google.com/xxx-xxxx-xxx`), or `create` = `true` instead of a url (a new meeting); optional `name` (the display name to join as, for a guest) | the peer publishes `status`, `error`, `participants`, `captions`, `messages`, and for a created meeting `url` and `code` |
| `Meeting:<key>:say:<n>` | the seat creates it with `text` | `ok`, `result` |
| `Meeting:<key>:leave:<n>` | the seat creates it | `ok`, `result` |
| `Meeting:<key>:unmute:<n>`, `Meeting:<key>:mute:<n>` | the seat creates it (only useful when the owner gave `--mic-source`) | `ok`, `result` |
| `About:main` | the peer | `doc`, `text` |

A Meeting is made once: by one create with its props, or by writing its props one by one (the seat's door, `entity_create`): then it is made on the first turn in which no write to it arrived. Once made, a write to `url` or `name` is refused (join another meeting with another key). Deleting the Meeting closes its tab, which leaves the meeting. A `url` that is not a Meet address (or is missing, without `create`) is refused at a create, and is `status` `error` with the reason when the props were written one by one. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).

- `status`: `joining` (the page is loading or the peer is doing the steps to join), `waiting` (the host has not admitted it: it waits until it is admitted, declined or the meeting ends; no timeout of ours), `joined`, `ended` (the meeting is over or the peer left it), `error` (see `error`: a sign-in wall, the host declined, the page could not be reached, no browser). `ended` and `error` are final.
- `participants`: the names of the people in the meeting, as the page shows them.
- `captions`: `[{speaker, text, at}]`, oldest first, newest last. The peer turns Meet's live captions on after joining and reads them from the page. A caption block Meet keeps growing is one line (its text is replaced by the longer one); a new line is added when the same speaker says something that is not an extension of their last line. `at` is when the peer first saw the line (seconds since the epoch). Two identical consecutive lines by one speaker are one line.
- `messages`: `[{from, text, at}]`, the meeting chat, oldest first; the peer opens the chat panel after joining. `at` is when the peer first saw the message.
- `muted`: `true` or `false`, read from the page's own microphone button (so it is the truth, not what was asked); absent until the page shows the button.
- `unmute` and `mute` click the page's microphone button in the call and answer `ok` and `result` (`ok`, or why not, in words: the meeting is not joined; no microphone is configured for this peer (the owner gave no `--mic-source`)); nothing is clicked when the microphone already is as asked. `muted` follows on the next turn. The camera is never turned on.
- `say` posts `text` in the chat and answers `ok` and `result` (`ok`, or why not, in words: not in the meeting yet, the chat is not on the page). `leave` clicks Leave; `status` then becomes `ended`.

By default every list keeps everything. `--keep <n>` (the owner's option) keeps only the last n lines of `captions` and of `messages`.

## Creating a meeting

A `Meeting` written with `create` = `true` and no `url` starts a new instant meeting: the peer opens `https://meet.google.com/new` in its Chrome (Meet makes a fresh meeting there and redirects to its code), then joins it as usual (microphone and camera off). When the page has the meeting's address, the peer publishes it on the entity as `url` (`https://meet.google.com/xxx-xxxx-xxx`) and `code` (`xxx-xxxx-xxx`), so the mind can pass the link on; from then on it is a joined Meeting like any other (`status`, `participants`, `captions`, `messages`, the acts say and leave). `url` and `code` appear on the entity once the page shows the address.

- Only a signed-in profile can make a meeting: without `--profile` the Meeting exists with `status` `error` and `error` says a meeting can be made only by a signed-in profile (nothing is opened).
- `create` and `url` together are refused in words (at a create; `status` `error` when the props were written one by one). `create` that is not `true` and has no `url` is the missing-url refusal.
- Written one prop by one (`create`, then `name`), it is made once after the last write, like any Meeting.
- **Not verified against the real Meet**: that `/new` makes the meeting and redirects to its code in that page, and that the address is read from the page's location, are guesses; the tests run a fake page with a `/new` route that redirects to a coded page. Scheduling (Calendar) is not built.

## Camera, microphone, sign-in

The peer joins with the microphone and the camera off. The camera is never turned on. The microphone is turned on only by an `unmute` act, and only when the owner configured a microphone (below); the peer turns it off on the pre-join and waiting screens, never in the call (a call's microphone is the act's).

## Sound devices (`--mic-source`, `--speaker-sink`)

By default Chrome gets no sound devices. The owner can point it at the virtual devices of [graphlink-audio](audio-router.md): `--mic-source <name>` is the source Chrome records from (a `Virtual` microphone's `source`) and `--speaker-sink <name>` the sink it plays to (a `Virtual` speaker's `sink`). Chrome is started with `PULSE_SOURCE` and `PULSE_SINK` set to them **in its own environment only** (the peer's is not changed), and with `--use-fake-ui-for-media-stream` so that the media-permission prompt does not block the join (given when either option is). Joining stays muted; the model unmutes with `unmute`. Without `--mic-source`, `unmute` and `mute` are refused ("no microphone is configured for this peer"). Speaking into the meeting (feeding the virtual microphone) and listening to it (recording the speaker's monitor) are the speech and voice peers' business, not this peer's.

**Not verified**: Meet's real microphone button and its state (the selectors in `dom.js` are guesses), and Chrome with a real PipeWire/PulseAudio. The tests check the launch environment and arguments through a wrapper script standing in for the Chrome binary (it records them, then runs the real Chrome), and the clicks against the fake page.

The peer never types a password and never touches a sign-in page. Memo's own Google account is the operator's: `--profile <dir>` is a Chrome user-data directory; the operator signs in once with it (run Chrome with `--user-data-dir=<dir>` and sign in), and the peer then joins as that account. `--headed` shows the window (for that first sign-in, or when Meet does not accept a headless browser). Without a profile the peer joins as a guest under `name`. When Meet shows a sign-in wall, `status` is `error` and `error` says so.

## Exit

On exit the peer answers every act still in flight with `ok: false` and the reason, closes the tabs and the browser (which leaves the meetings), publishes what it has, and goes (the seat's end of the rings going, or the parent process).

```
graphlink-meet serve --peer meet --profile ~/.config/memo-meet --headed
```
Options are those of the other peers (`--ns`, `--nap-ms`, `--token-file`, `--die-with-parent`, `--chrome`, and the four numbers of protocol v2: docs/events-v2.md), plus `--profile`, `--headed`, `--keep`, `--mic-source` and `--speaker-sink`.

When the peer ends (the seat's end of the rings gone, `--die-with-parent` and the parent gone, SIGTERM or SIGINT, an error in the loop, or a panic) it closes every tab and ends its Chrome (closed through its protocol, then SIGTERM, then SIGKILL, reaped), so no browser outlives it; a peer killed with SIGKILL cannot, and its Chrome stays until the owner ends it.

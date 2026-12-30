# graphlink-browser: a real browser as a graph

A peer that drives a real headless Chrome (or Chromium) on the host through the DevTools protocol, so a mind can read pages that need a script to run and act on them the way a person does. It is the harness's browser tool as entities. One browser process per peer, one tab per `Page`; the browser closes when the peer exits.

The browser is the host's: `--chrome <path>`, else the `CHROME` environment variable, else the usual names on PATH (`google-chrome`, `chromium`, `chromium-browser`, `chrome`; on macOS also `/Applications/Google Chrome.app`). The peer downloads nothing. When no browser is found, every Page says so in `error` (and `status` is `error`).

The crate is `headless_chrome` (maintained, synchronous, one thread per tab): it fits a peer that is turned by `tick` and owns no async runtime. The page is followed by a script the peer puts in every document (`MutationObserver`, reporting through a DevTools binding): the page's own DOM change is the event, there is no timer of ours.

## Entities (`<ns>::`, `browser` by default)

| entity | who writes | props |
|---|---|---|
| `Page:<key>` | the seat: `url` (at creation or later: opens or navigates the tab) | the peer publishes `status` (`idle` before a url, `loading`, `ok`, `error`), `title`, `final_url`, `text`, `elements`, `error` |
| `Page:<key>:click:<n>` | the seat creates it with `element`, optional `wait_ms` | `ok`, `result` |
| `Page:<key>:type:<n>` | `element`, `text`, optional `submit` (bool), optional `wait_ms` | `ok`, `result` |
| `Page:<key>:press:<n>` | `key` (`Enter`, `Tab`, `Escape`, `ArrowDown`, a letter...), optional `wait_ms` | `ok`, `result` |
| `Page:<key>:scroll:<n>` | `to`: `top`, `bottom` or an element id; optional `wait_ms` | `ok`, `result` |
| `About:main` | the peer | `doc`, `text` |

An act is made by one create with its props, or by writing its props one by one (the seat's door, `entity_create`, does that): then it is done once, on the first turn in which no write to it arrived; once it is done, a prop write is refused. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).

`text` is the page as readable text, one line per block, what a person sees (hidden things are not in it). `elements` is a list of what a person can act on: `{id, role, text, href?, value?}`; `role` is `link`, `button`, `textbox`, `checkbox`, `radio`, `select`, ...; `id` is a number that stays the same for the same element while the page's current load lasts (a new navigation or reload starts new ids). `text` and `elements` are published again whenever the page changes, whether the seat navigated, a script changed the DOM, or the page reloaded itself.

A `type` into a select chooses the option whose text or value is `text`. Deleting `Page:<key>` closes the tab. An act is made once (its number is the seat's own; a repeated number does nothing); deleting it forgets it. `ok` is `true` or `false`; `result` is `ok` or the reason it was refused (the element is absent, is not clickable, is not a text field; no such key; the page is not loaded). After a refusal nothing was done.

## What is not here

No screenshots (`shot`) and no `eval`: not built. No limits and no timeouts of ours: a number a model may want is a property of the act (`wait_ms`: how long to wait after the act before it answers, so a page's reaction is in `text` by then), never a default. A navigation lasts as long as the page does.

## Exit

On exit the peer answers every act still in flight with `ok: false` and the reason, closes every tab and the browser, then goes (the seat's end of the rings going, or the parent process).

```
graphlink-browser serve --peer browser --chrome "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
```
Options are those of the other peers (`--ns`, `--nap-ms`, `--token-file`, `--die-with-parent`, and the four numbers of protocol v2: docs/events-v2.md).

When the peer ends (the seat's end of the rings gone, `--die-with-parent` and the parent gone, SIGTERM or SIGINT, an error in the loop, or a panic) it closes every tab and ends its Chrome (closed through its protocol, then SIGTERM, then SIGKILL, reaped), so no browser outlives it; a peer killed with SIGKILL cannot, and its Chrome stays until the owner ends it.

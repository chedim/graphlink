# graphlink-meet

A Google Meet participant as a graph on a GraphLink seat, over shared memory. A mind joins a meeting in the host's Chrome (the same browser code as [graphlink-browser](../graphlink-browser/README.md)), reads it as live captions and writes in its chat. It joins with the microphone and the camera off and never turns them on; speaking aloud is not built.

**The Meet-specific selectors (`src/dom.js`) are guesses and were not verified against the real Google Meet**; the tests run against a local fake meeting page. The full description is [docs/meet-peer.md](../docs/meet-peer.md).

```
graphlink-meet serve --peer meet --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> --nap-ms <n> [--ns meet] [--chrome <path>] [--profile <dir>] [--headed] [--keep <n>] [--mic-source <source>] [--speaker-sink <sink>] [--token-file <path>] [--die-with-parent]
```

Entities: `meet::Meeting:<key>` (write `url`, or `create` = `true` for a new meeting (a signed-in `--profile` only; the peer then publishes `url` and `code`), optional `name`; read `status`, `error`, `participants`, `captions`, `messages`), `meet::Meeting:<key>:say:<n>` (`text`), `meet::Meeting:<key>:leave:<n>`, `meet::Meeting:<key>:unmute|mute:<n>` (the microphone, only with `--mic-source`; read `muted`).

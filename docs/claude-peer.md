# graphlink-claude: Claude Code as a seat's model

This page says what the code does now. Not verified: **nothing has run against a real `claude` CLI or the Anthropic API.** Every test uses `graphlink-claude/tests/fake_claude.py`, a script that prints the stream-json shapes the seat's own claude rung (`packs/chat_turn.c1f` in the babyseat repo) reads and speaks MCP to the tool server the way Claude Code is expected to.

## What it is

A GraphLink peer, in the contract of the local model peer membrama (`src/peer.rs`, `src/turn.rs`), for a seat's chat rung (`packs/chat_membrama.c1f`, and the generic peer rung of babyseat#1205). The seat makes the control rings `/gl-<name>-ctl` and its cell table `/gl-<name>-sc` and starts `graphlink-claude serve` from its `peers` fact; the peer attaches them, makes `/gl-<name>-pc` (it is its only writer) and subscribes to `membrane::LlmRequest:`, `LlmMsg:` and `LlmTool:`. There is no loop of its own: only the seat's request, the tool, the turn, the response.

`src/peer.rs` is membrama's peer copied down to what this one uses; it should move into a shared crate and be used by both.

## The cycle

The seat writes `membrane::LlmTool:door:<i>.spec` (OpenAI function specs), `membrane::LlmMsg:<mid>:<i>` {role, content, tool_calls?} and last `membrane::LlmRequest:<mid>-<n>` {server, messages, tools, settings}. `settings` is not read (the seat may write it empty); `max_new` and `enable_thinking` play no part. The peer answers with `<ns>::Reply:<rid>` and `<ns>::Chunk:<rid>:<k>` (`rid` is `<mid>-<n>`):

- `Reply.state` is `running`, then `done`, `error` or `aborted` (written last, after the rest). `chunks` says how many chunk nodes exist; `Chunk.text` holds the reply's text, each at most `val_cap - 3` bytes (the CBOR header), cut on a character; the seat reads up to four, so a longer text is an `error` that says so.
- `finish` is `stop`, or `tool_calls` with `tool_calls` `[{name, arguments}]` (bare tool names, the seat's own).
- `usage` is `{read, loaded, generated}`, summed over the run's assistant messages: `read` is `input_tokens + cache_creation_input_tokens` (what the model read fresh), `loaded` is `cache_read_input_tokens` (served from the prompt cache), `generated` is `output_tokens`. A key whose count the CLI did not give is left out, and with no usage at all there is no `usage` cell. The CLI's final `result` usage is not used.
- The namespace is the `--ns` the owner gives: the seat must read `<ns>::Reply:` for it (`packs/chat_membrama.c1f` reads the literal `membrama::Reply:`; the generic peer rung reads the entry's `ns`).

## The model: one request, one child

**Every request is a fresh `claude` run that remembers nothing.** The seat sends what the model needs each time, so the peer keeps no conversation: the request id is only a name.

```
claude -p --input-format stream-json --output-format stream-json --verbose --tools '' --strict-mcp-config --mcp-config <json> \
       --allowedTools 'mcp__seat__*' --setting-sources '' --no-session-persistence --model <alias> --system-prompt <the system messages>
```

These are the flags of the seat's claude rung, less `--max-turns`, plus `--model`. `--include-partial-messages` is there for the `message_stop` that ends a message with tool calls. Claude's built-in tools are off. `CLAUDE_CODE_DISABLE_AUTO_MEMORY=1` is set, as the rung does.

The request's other messages go on stdin as ONE user message (one stream-json line, then the pipe is closed), in the order the request lists them, a blank line between them: a user message as it is; an assistant message as its text, then `You called <name> with <arguments as JSON>` for each of its `tool_calls`; a tool message as `The result of that call:` and the result below it. A request with no user message is an `error` reply.

**A tool result is capped** (`graphlink-claude/src/cap.rs`, #1143, operator 2026-11-24): a result of at most twice 8192 characters comes whole; a longer one is its first 8192 and last 8192 characters with a line between them that says how many characters were left out and how long the whole is. Characters are counted, not bytes. Only the copy for the CLI is cut.

The seat's tools reach the child as a stdio MCP server named `seat`: `graphlink-claude mcp --socket <path>`, which Claude spawns, linked to the peer by a unix socket in a folder (mode 0700) under the temporary directory. No network, no door call. **The first message with tool calls ends the run:** when the child's `message_stop` arrives (`--include-partial-messages`), `finish` is `tool_calls`, the Reply carries every call of that message in order, and the child gets a SIGTERM. The shim never answers a call; the seat runs the tools, and its next request carries the results. A text answer ends the run with `finish` `stop`.

## Ending

`abort` set on a request, the retire of the request a run is on, and the seat's end of the rings going (or `GRAPHLINK_PARENT`, else the starting process, with `--die-with-parent`) all end the child with SIGTERM, never SIGKILL, and it is reaped; after `--term-wait-ms` a child still there is left and said on stderr. When the seat retires a request, its Reply and Chunk nodes are retired.

A child that exits non-zero, or ends without a result line or a tool call, is an `error` reply that carries the end of its stderr (2000 bytes); a `result` line with `is_error` is an `error` reply. The API key, if it appears in an error text, is replaced by `[key]`.

## Ending

`abort` set on the current request, the retire of the request a run is on, and the seat's end of the rings going (or `GRAPHLINK_PARENT`, else the starting process, with `--die-with-parent`) all end the child with SIGTERM, never SIGKILL, and it is reaped; after `--term-wait-ms` a child still there is left and said on stderr. When the seat retires a request, its Reply and Chunk nodes are retired.

A child that exits non-zero, or ends without a result line, is an `error` reply that carries the end of its stderr (2000 bytes); a `result` line with `is_error` is an `error` reply. The API key, if it appears in an error text, is replaced by `[key]`.

## Authentication

`ANTHROPIC_API_KEY` comes from this process's environment and reaches the child through its environment only. `serve` refuses to start without it. In key mode `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_USE_BEDROCK`/`VERTEX`/`FOUNDRY` and `CLAUDE_CODE_OAUTH_TOKEN` are removed from the child's environment (the list `packs/chat_turn.c1f` uses). `--auth login` is the CLI's own login: the key and the credentials that outrank the login are removed, `CLAUDE_CODE_OAUTH_TOKEN` stays. It is opt-in and never chosen silently.

## One instance per model

A run is one `--model <alias>`, so a seat that wants two models runs two instances with their own `--peer` and `--ns` (for example `--model haiku --ns claude-haiku` beside `--model sonnet --ns claude`). The context the seat's size check uses is declared on the seat's side (`Peer:<ns>.context`, set by the seat's launcher fact), never announced by this peer. A limit of the account, being offline or a failed login comes back as an `error` reply carrying the end of the CLI's stderr (see Ending).

## Numbers

Only `--peer` is required.

Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | `claude` | the namespace (one instance per model needs its own) |
| `--slots` `--key-cap` `--val-cap` | 2048, 128, 65536 | the regions (they must equal the seat's `peers` fact) |
| `--epoch` `--spins` `--depth` | 1, 1000000, 32 | as for the other peers |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |
| `--claude-bin` | `claude` | the CLI, found on the `PATH` |
| `--model` | `sonnet` | the alias handed to the CLI (a proposal) |
| `--term-wait-ms` | 5000 | how long to wait for a child after SIGTERM |
| `--auth` | `api_key` | the login is opt-in |

The regions equal the seat's `peers` fact. There is no `--max-turns`. Constants in the code, not options: four chunks (what the seat reads) and 2000 bytes of stderr in an error.

## Not verified

- That the real CLI prints the `assistant` line with its `tool_use` block before it calls: if it calls first, that run's `usage` is missing.
- That a live `result` line, the usage fields and the `is_error` shape are what the fake prints.
- That a SIGTERM to the child ends its MCP server too (the shim also ends when its stdin or the socket closes).
- A socket path over 100 bytes (a long `TMPDIR`) is refused with a message.


## The models it serves

Once the link is open the peer publishes ONE node of its own, `<ns>::Models:main`:

- `names` = `["claude", "sonnet", "opus", "haiku"]`: the models it answers;
- `backend` = `"claude-peer"`: what a seat files them under.

A seat that reads this node routes those names to the peer while its link is up, with no `cloud_models` entry per model (membrane: `packs/chat_membrama.c1f`, `mb_entry`).

A request names its model as `membrane::LlmRequest:<rid>.model`:

| `model` | the child runs with |
|---|---|
| none, or `claude` | `--model <the owner's --model>` (as before this field existed) |
| `sonnet`, `opus`, `haiku` | `--model <that alias>` |
| anything else | nothing starts; the reply is `error`: `this peer does not serve the model <m>: it serves claude, sonnet, opus, haiku` |

Tests: `graphlink-claude/tests/models.rs` (the fake CLI, not the real one).

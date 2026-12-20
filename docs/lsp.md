# graphlink-lsp: language servers as a graphlink peer

Status: first slice, built locally (not pushed, not released). `graphlink-lsp` is a peer like `graphlink-os` (docs/osgraph.md): the program the seat starts from its `peers` fact. It owns one namespace (`lsp` by default), runs language servers as child processes, speaks LSP to them over stdio, and publishes what they know about the files the seat asks about as entities. What reads them on the seat (getters of `File`) and SemText spans over the file text are not built yet (see the end).

## The entities

- **`lsp::Server:<name>`**: a language server connection, made by the seat (below): Memo creates it. Props: `exts` (the file extensions it serves), `command` (the argv as text), `state` (`idle` configured and not started yet, `absent` the program is not on the machine, `starting`, `ready`, `exited`), `error` (why, when it is not well), `observed_at`.
- **`lsp::Doc:<path>`**: one per watched file, `<path>` absolute. Props:
  - `path`, `server` (the server's name), `version` (the number of the text the server was last given: 1 when first opened, +1 per change),
  - `diagnostics`: a list of `{line, col, end_line, end_col, severity, message, code, source}`; `line` and `col` count from 1; `severity` is `error`, `warning`, `info` or `hint`;
  - `symbols`: the outline, flattened, in file order: `{name, kind, line, col, end_line, end_col, parent}`; `kind` is the LSP symbol kind as a word (`function`, `class`, `method`, `variable`, ...), `parent` the name of the enclosing symbol or empty;
  - `ready` (true once the server has answered for this version: diagnostics and symbols are then what it knows, not what it has not yet said), `truncated` (true when a list was cut at its end to fit the value size of the regions, `--val-cap`), `error`, `observed_at`.
  A file no connection serves is `ready: true` with `error: "no language server for .<ext>"`: the answer is "none", never silence.
- **`lsp::About:main`**: what the peer is (`doc`, one line) and how to use it (`text`: create a Server, create a Doc, the props of a Doc, `ready`), in words a mind reads.

Every node also has the `#meta` node the seat reads its names from (as `graphlink-os` does).

## What the seat writes: create, edit, delete

The seat manages the entities of the peer the way it manages any entity (a constructor is a write of `props` to the entity; an edit is a write of a prop; a delete is `retire = true`). A write the peer cannot take is refused in the receipt of the write, with the reason.

- **Create `lsp::Server:<name>` with `{props: {exts: ["py"], argv: ["pyright-langserver", "--stdio"]}}`**: connect a language server for those extensions. Nothing is started yet: the program is started when the first file of one of its extensions is watched (a file already watched that has none gets it now). `argv` is a list: there is no shell. Refused: an empty `exts` or `argv`, an extension another connection already serves. The two props may also be written one at a time (`exts`, then `argv`, in either order): the server is made when it has both.
- **Edit `lsp::Server:<name>.exts` or `.argv`**: change the connection; the running program is stopped and started again for the next file that needs it. Same refusals.
- **Delete `lsp::Server:<name>`** (`retire = true`): stop the program and forget the connection; the files it served stay watched and say `no language server for .<ext>`.
- **Create `lsp::Doc:<path>`** (no props needed): watch the file (read from disk) in the server of its extension and keep it in step: each turn the peer looks at the file's modification time; a changed file is sent again as a full text (`didChange`, version +1) and its diagnostics and symbols are asked for again. Refused: no such file, not a file, over the `--max-docs` limit.
- **Delete `lsp::Doc:<path>`** (`retire = true`): close it and stop watching.
- Nothing else is writable: a Doc's props are readings (a write of one is refused: read-only), and a `Server`'s `state`, `command` and `error` are readings too. The peer never writes to a file on disk and never asks a server to (no rename, no code action, no format).

A connection lives as long as the peer does: after a restart of the peer the seat makes it again (the entities are the seat's to create).

## The command line

`graphlink-lsp serve --peer <name> [--ns <namespace>] --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> --nap-ms <n> --max-docs <n> [--root <dir>] [--token-file <path>] [--die-with-parent]` (the region numbers and `--token-file` are those of `graphlink-os`). There is no option that names a language server: the seat connects them (above).

- `--max-docs`: the most files watched at once (a bounded collection); a watch over it is refused in its receipt. No default: it is the owner's number.
- `--root`: the folder the servers are told is the workspace root (`rootUri`); the directory of the file when not given.

## Honesty about what a server says

A server answers when it is ready, not when asked: `ready` is false until it has published diagnostics for the version sent and answered the symbol request for it. A server that dies is `state: exited` and its docs go back to `ready: false` with the reason; the peer starts it again the next time a file is watched or changes (it never loops on a dead server inside one turn).

## Not built yet

SemText spans over the file text (symbols, diagnostics and hovers as spans a recall finds by meaning, with their ranges), more than the one outline request (hover, definition, references), and the seat's pack that reads these entities as getters of `File` are the next slices; this page says what the code does now.

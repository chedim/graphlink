# git and diff as entities

Status: `Diff` is built (the fs peer). `Git` below is a design, not built. A peer never reads the seat, so each piece lives with the peer that owns the things it reads.

## `Diff` (the fs peer: it owns `File`)

`fs::Diff:<key>`: write `left` and `right` (ids of two `fs::File:<path>` entities of the same peer), read `diff`.

| Property | Direction | Meaning |
|---|---|---|
| `left`, `right` | written | the two files |
| `diff` | read | a list of hunks: `{left_line, right_line, removed: [text], added: [text]}`; an empty list is "the same" |
| `error` | read | why there is no `diff` (a file is absent, a file is binary) |

The diff is made again when either file changes (the file entities are already reactive). `left_line` and `right_line` are 1-based; for a pure insert `removed` is empty and `left_line` is the line the text comes before, and the reverse for a pure delete. With no `error`, `error` reads `""`; with an `error`, `diff` reads null.

## `Git` (the os peer: it runs on the host and owns the repositories on its disk)

A repository is a tree of entities, one entity per git object, with the temporal part as entities of their own. The namespace is the peer's (`os::`); `<r>` names a repository.

| Class | Key | Props |
|---|---|---|
| `Repo` | `<r>` | `path`, `url` (a write of `url` clones to `path`), `head` (the id of the `Ref` HEAD names), `bare` |
| `Ref` | `<r>:<name>` | `kind` (branch, tag, remote), `target` (a `Commit` id); a write of `target` moves the ref, a delete deletes it |
| `Commit` | `<r>:<sha>` | `message`, `author`, `time`, `parents` (`Commit` ids), `tree` (a `Tree` id); immutable |
| `Tree` | `<r>:<sha>` | `entries`: `{name, mode, id}` with `id` a `Tree` or `Blob` id |
| `Blob` | `<r>:<sha>` | `text`, `size`, `binary` |
| `Work` | `<r>` | the working tree: `changes` (`{path, state}`), `stage` (paths to stage), `commit` (a message; writing it commits what is staged and the new `Commit` id lands in `made`) |

Time is an entity, not a verb:

| Class | Key | Props |
|---|---|---|
| `At` | `<r>:<when>` | `when` is a commit sha, a ref name or a time; `commit` (the `Commit` HEAD's history had at that moment), `tree` |
| `History` | `<r>:<path>` | `commits`: the `Commit` ids that touched the path, newest first; `from`, `to` (optional: bounds in time) |
| `Change` | `<r>:<from>:<to>` | between two commits: `files` (`{path, state}`) and `diff` (hunks, as `Diff`) |

Refusals are the engine's: a write that git refuses (a dirty tree, a non-fast-forward) is the receipt on the entity.
Nothing is deleted unless the entity is deleted: no `reset --hard`, no force.

## Remotes (push and fetch are in)

| Class | Key | Props |
|---|---|---|
| `Remote` | `<r>:<name>` | `url`; a write of a `Ref` id to `push` pushes that ref; a write of `true` to `fetch` fetches (the remote's refs appear as `Ref` entities of kind remote); `pushed` and `fetched` carry the result or the refusal |

A push is the host's own git transport and credentials (ssh agent, credential helper): the peer takes no token and holds none. A force push is refused unless the write names `force: true`.

## Decided (operator, 2026-12-29)

1. `Diff` is in the fs peer.
2. Push is in, with all the git features above.
3. The entity mapping above is approved. A repository is opened by creating `Repo:<r>` with a `path`; a clone by writing `url`.

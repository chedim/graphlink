# git and diff as entities

Status: `Diff` is built (the fs peer). `Git` and `Remotes` are built (the fs peer, with `Diff`). A peer never reads the seat, so each piece lives with the peer that owns the things it reads.

## `Diff` (the fs peer: it owns `File`)

`fs::Diff:<key>`: write `left` and `right` (ids of two `fs::File:<path>` entities of the same peer), read `diff`.

| Property | Direction | Meaning |
|---|---|---|
| `left`, `right` | written | the two files |
| `diff` | read | a list of hunks: `{left_line, right_line, removed: [text], added: [text]}`; an empty list is "the same" |
| `error` | read | why there is no `diff` (a file is absent, a file is binary) |

The diff is made again when either file changes (the file entities follow the disk by watching). `left_line` and `right_line` are 1-based; for a pure insert `removed` is empty and `left_line` is the line the text comes before, and the reverse for a pure delete. With no `error`, `error` reads `""`; with an `error`, `diff` reads null.

## `Git` (the fs peer: it owns the folder, so the repositories in it)

A repository is a tree of entities, one entity per git object, with the temporal part as entities of their own. The namespace is the peer's (`fs::`); `<r>` names a repository (a name of the seat's choosing, no `:`). A repository's `path` is relative to the peer's root, as a `File` path is (no `..`, not absolute); `.` is the root itself.
The peer runs the host's own `git` (plumbing and porcelain, a list of words, no shell): the host's git config, credentials and transport are used, and the peer takes and holds no token. The peer reads and writes the repositories under its root; a `url` and a remote are the host's git's business.

| Class | Key | Props |
|---|---|---|
| `Repo` | `<r>` | `path`, `url`, `head` (the id of the `Ref` HEAD names; the `Commit` id when HEAD is detached), `bare`, `state` (`ready`, `absent`, `cloning`), `error` |
| `Ref` | `<r>:<name>` | `kind` (branch, tag, remote), `target` (a `Commit` id), `error` |
| `Commit` | `<r>:<sha>` | `message`, `author` (`Name <email>`), `time` (seconds since the epoch), `parents` (`Commit` ids), `tree` (a `Tree` id); immutable |
| `Tree` | `<r>:<sha>` | `entries`: `{name, mode, id}` with `id` a `Tree` or `Blob` id; immutable |
| `Blob` | `<r>:<sha>` | `text`, `size`, `binary` (a binary blob has no `text`); immutable |
| `Work` | `<r>` | the working tree: `changes` (`{path, state}`), `staged` (paths), `stage` (paths to stage), `commit` (a message), `made`, `error` |

A ref's `<name>` is git's name without `refs/`: `heads/main` (kind branch), `tags/v1` (tag), `remotes/origin/main` (remote). Annotated tags show the commit they name.

Writes (each is the write of one prop, or one create with props at once):

- Create `Repo:<r>` with `path`: the repository there is opened. With `url` too, or with `url` written after: when `path` is not a repository, `url` is cloned into it (`state` is `cloning` until it is done; the clone does not block the peer). A `path` that is no repository and has no `url` is `state: absent` with the reason in `error`. Deleting the entity forgets the repository; nothing on the disk is removed.
- `Ref`: a write of `target` (a `Commit` id) makes the ref (a branch or a tag) or moves it. A branch moves to any commit (the branch HEAD is on moves with its working tree, as `git reset --keep`: git refuses a move that would overwrite a local change), a tag is not moved and a remote ref is not written (a fetch makes it). Deleting the entity deletes the ref (not the branch HEAD is on).
- `Work`: a write of `stage` (a list of paths) stages them (a deletion too); a write of `commit` (a message) commits what is staged, and `made` is the new `Commit` id. `staged` and `changes` read the tree as it is.
- Refusals are git's: a write that git refuses (nothing staged, a non-fast-forward, a path that is no path) changes nothing and the reason is `error` on the entity; the write itself is accepted. A write of a shape that is no write at all (a number for a `message`, a class that is read-only) is refused as a write.
- Nothing is deleted unless the entity is deleted: there is no `reset --hard` and no write that discards work.

Objects are read when asked, not all at once (a repository can be large). The peer shows the tips (every branch's `Commit` and HEAD's), `Work.made` and what a `At` found; every other `Commit`, `Tree`, `Blob` is made by creating it (`Commit:<r>:<sha>` with no props): it appears with its props, and deleting it takes it away. A `Tree`'s entries and a `Commit`'s parents and tree are ids to create the same way.

Time is an entity, not a verb. These too are made by creating them; the key says what is asked:

| Class | Key | Props |
|---|---|---|
| `At` | `<r>:<when>` | `when` is a commit sha, a ref name (`HEAD~2`, `heads/main`) or a time (anything git reads: `2026-12-01T10:00:00Z`); `commit` (the `Commit` HEAD's history had at that moment), `tree`, `error` |
| `History` | `<r>:<path>` | `commits`: the `Commit` ids that touched the path, newest first; `from`, `to` (optional, written: bounds in time); `error` |
| `Change` | `<r>:<from>:<to>` | between two commits (shas or ref names): `files` (`{path, state}`, state `added`, `modified`, `deleted`) and `diff`: a list of `{path, binary, hunks}` (the hunks are made by the same code as `Diff`, from the two versions of the file; a file that is not text has `binary: true` and no hunks), each hunk as in `Diff`: `{left_line, right_line, removed: [text], added: [text]}`; `error` |

`At`, `History` and `Change` follow the repository: a ref that moves moves their answer.

**The entities follow the disk by watching, not by polling.** The peer watches (with the host's native file watcher: FSEvents, inotify, kqueue, through the `notify` crate) each open repository's working tree and its git dir (`HEAD`, the refs, `packed-refs`, the index, `FETCH_HEAD`), and the folders of the attached `File` entities. A change on the disk (a commit, a branch switch, a fetch, an edit made by anything, not only by the seat) marks the repository dirty, and one reading of it is made: `Repo`, `Ref`, `Remote`, `Work` and the asked `Commit`, `Tree`, `Blob`, `At`, `History` and `Change` are read again. A quiet repository is not read: no event, no `git`. After a job of the peer's own (stage, commit, push, a ref write, ...) the repository is read once more. If the platform's watcher cannot start or cannot watch a path, that is said on the entity (`error` of the `Repo`, of the `File`), and the peer does not fall back to polling.

## Remotes (push and fetch are in)

| Class | Key | Props |
|---|---|---|
| `Remote` | `<r>:<name>` | `url` (a write sets it, making the remote when it is new); `push`: a write of a `Ref` id pushes that ref, `{ref: <Ref id>, force: true}` forces it; `fetch`: a write of `true` fetches (the remote's refs appear as `Ref` entities of kind remote); `pushed` and `fetched` carry the result or the refusal: `{ok, message}` (`message` is what git said) |

A push is the host's own git transport and credentials (ssh agent, credential helper; a prompt for a password is not possible, the peer has no terminal): the peer takes no token and holds none. A force push is refused unless the write names `force: true`. Clone, push and fetch run in the background: the peer's turn does not wait for them, and the result lands on the entity when git is done. Writes to one repository run in the order they were made.

## Decided (operator, 2026-12-29)

1. `Diff` is in the fs peer.
2. Push is in, with all the git features above.
3. The entity mapping above is approved. A repository is opened by creating `Repo:<r>` with a `path`; a clone by writing `url`.

## Not built

The repositories the peer was told of are kept in the peer's memory: a restarted peer has none until they are created again.

## `File` acts (the fs peer)

Beside `append`, a file has two acts, each made by creating `File:<path>:<act>:<n>` (`<n>` is the writer's own number; a repeated `<n>` does nothing) and each saying its outcome on itself:

- `edit` with `old`, `new` and `all` (true or false): replaces `old` by `new` in the file. It is refused, with nothing written and the reason in `result`, when `old` is empty, `old` equals `new`, `old` is not in the file, or it is more than once and `all` is not true. It says `ok` and `replacements`, the number made.
- `read` with `from` and `to` (1-based lines, `to` included, either left out): the act says `text`, just that window of the file, and `lines`, the number of lines of the file. The whole file is still `content` of the entity.

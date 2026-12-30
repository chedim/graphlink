# graphlink-fs

The files under one directory as a graph on a GraphLink seat, joined over shared memory. The peer EXPOSES the graph; the seat EDITS it; the peer makes the disk match (docs/entity-api.md in membrane). There are no file verbs.

`graphlink-fs serve --root <dir> --peer <name> ...` owns a namespace (`fs` by default). A file is the entity `fs::File:<path>` (`<path>` is relative to `--root`; `..` and absolute paths are refused):

- **Attach** a file by creating `fs::File:<path>` (with `{content}` if it is new). The peer then keeps it in the graph: `content` (text), `size`, `mtime`, `exists`, `error`. A change on the disk changes the graph.
- **Change** a file by writing `content` of the entity: the peer writes the disk. A parent directory that is missing is made.
- **Remove** a file by deleting the entity: the peer deletes the file.
- **Append** to a file by creating the act `fs::File:<path>:append:<n>` with `{text}` (or by writing its `text`, which makes it): the peer adds the text to the end of the file (made when missing) and records `delivered` and `result` on that entity, as a stdin of a process does. `<n>` is the writer's own number; a repeated `<n>` does nothing.
- **Move** a file by creating the entity at the new path with the content and deleting the old one. There is no move verb.
- **Help** is the entity `fs::About:main` (class About): `doc`, one line, and `text`, how a mind uses the peer (what a file is, how to create, change, remove and append, what to read on it). The peer publishes it when it connects.
- **Diff** two files by creating `fs::Diff:<key>` and writing `left` and `right`, the ids of two `fs::File:<path>` entities of this peer (the peer attaches them). It publishes `diff`, a list of hunks `{left_line, right_line, removed: [text], added: [text]}` (lines are 1-based; `[]` is "the same"), and `error`, why there is no diff (`""` when there is one): a file absent, or not text. It is made again when either file changes. Delete the entity to forget it; no file is touched.
- A file that is not text shows `error` and no `content`. 
Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | the peer's own name | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |
| `--root` | `.` | the folder the peer runs in (name another to serve it) |


**No limit on a file's size.** The peer has no size cap of any kind: it reads and writes whatever the disk holds, and it republishes a file only when its size or mtime changed. What bounds a file in motion is the link, which is the owner's:
- **Reading (the file as `content`)**: over protocol v2 (`--queue-bytes --window --stall-s --reassembly-bytes`) the link cuts a value into chunks and the seat's replica puts it together, so a file of any size is published; the only bound is the seat's `reassembly_bytes` (the bytes of one value held half-received), which the owner sets in the `v2` entry of the seat's `peers` fact: a file larger than it is refused by the replica ("value larger than the limit"), so set it at least as large as the largest file, or as large as the memory the seat may spend. The seat's side: the `v2` entry of the `peers` fact must carry a `reassembly_bytes` at least the size of the largest file read (there is no `unlimited`: it is a number of bytes, so a seat that means no limit gives one far above any file, and a seat's own memory is then the bound); no stream or chunk entity is needed for reading, the link does the chunking.
- **Writing**: a write of `content` or the creation with `{content}` is ONE frame on the ring, so a file that fits the ring's frame limit goes that way (the ring is the seat's choice at its creation). A file of any size is written as a creation without content followed by append acts (`fs::File:<path>:append:<n>`, `{text}`), one piece each, in the order of `<n>`'s creation: the peer appends each piece as it comes and no total is checked.

Tests: `tests/diff.rs`, `tests/files.rs` (a fake seat, the same rig as graphlink-os), `tests/large.rs` (a 20 MiB file over v2, written in pieces and read back).


# graphlink-fs

The files under one directory as a graph on a GraphLink seat, joined over shared memory. The peer EXPOSES the graph; the seat EDITS it; the peer makes the disk match (docs/entity-api.md in membrane). There are no file verbs.

`graphlink-fs serve --root <dir> --peer <name> ...` owns a namespace (`fs` by default). A file is the entity `fs::File:<path>` (`<path>` is relative to `--root`; `..` and absolute paths are refused):

- **Attach** a file by creating `fs::File:<path>` (with `{content}` if it is new). The peer then keeps it in the graph: `content` (text), `size`, `mtime`, `exists`, `error`. A change on the disk changes the graph.
- **Change** a file by writing `content` of the entity: the peer writes the disk. A parent directory that is missing is made.
- **Remove** a file by deleting the entity: the peer deletes the file.
- **Move** a file by creating the entity at the new path with the content and deleting the old one. There is no move verb.
- A file that is not text shows `error` and no `content`. The region numbers and `--root` are the owner's: none has a default.

Tests: `tests/files.rs` (a fake seat, the same rig as graphlink-os).

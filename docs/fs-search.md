# Glob and Search as entities (the fs peer)

`fs::Glob:<key>` lists files by a pattern; `fs::Search:<key>` (grep) finds lines in files. Both are made by creating the entity with its props (or writing them), and both follow the disk by watching it (the native file watcher; see docs/git-and-diff.md): when a file appears, disappears or changes, the answer is made again with no write from the seat. Delete the entity to forget it. The peer has no limit of its own on matches, paths or file size.

## `Glob`

| Property | Direction | Meaning |
|---|---|---|
| `pattern` | written | a glob relative to the root: `**/*.rs`, `src/*.c1f` (`*` does not cross `/`, `**` does) |
| `paths` | read | the files that match, as `fs::File:<path>` ids, sorted |
| `error` | read | `""`, or why there is no answer (the pattern is not a glob, the watcher cannot watch) |

A `Glob` lists every file under the root except what is under `.git`; it does not read `.gitignore`.

## `Search`

| Property | Direction | Meaning |
|---|---|---|
| `pattern` | written | a regular expression (Rust `regex` syntax), matched per line |
| `in` | written, optional | a glob or a folder (relative to the root); default the whole root |
| `ignore_case` | written, optional | `true`: case does not matter |
| `context` | written, optional | the number of lines kept around a match (default 0) |
| `ignored` | written, optional | `true`: also search what `.gitignore` (and the other ignore files) ignore; default `false` |
| `matches` | read | a list of `{path, line, text, before, after}`: `path` is relative to the root, `line` is 1-based, `before` and `after` are lists of lines |
| `count` | read | the number of matches |
| `skipped` | read | the number of files not searched because they are binary (they hold a NUL byte or are not UTF-8) |
| `error` | read | `""`, or why there is no answer (the pattern or `in` is invalid) |

Like ripgrep, a search skips what `.gitignore` ignores (also where there is no repository), hidden files and folders, and `.git`; `ignored: true` searches what the ignore files name (hidden files stay skipped). The matches are in path order, then line order.

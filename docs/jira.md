# graphlink-jira: Jira issues as entities

A GraphLink peer that shows the issues of one Jira site as entities and takes edits to them. **Everything is an entity the seat creates, edits and deletes**, the connection too: the site, the key, the issues watched and the searches. The peer starts with nothing configured. Jira **Cloud** (Jira Data Center is not supported) is called through its REST API (version 2; searches by `/rest/api/2/search/jql` with `fields=key`, the older search having been removed), authorised by the login and API token (basic), with an HTTP library (`ureq`, TLS by rustls). The key is kept by `graphlink-vault`, sent only as the authorization header of a request, and is never in a command line, an entity reading, a log line or an error message. This page says what the code does now.

## Entities (namespace `jira`, from `--ns`)

- **`jira::Secret:<name>`**: a secret, kept by `graphlink-vault` (docs/vault.md): `value` is **write-only**, what shows is `set` and `set_at`, and the value is held in the machine's secret store under the Secret's name. The library's entry takes the `Vault` it uses; the binary opens the machine's (`Vault::open()`), tests give a `Memory` store and never touch the machine's.
- **`jira::Site:<name>`**: the connection. Props the seat writes: `site` (the base URL, `https://…`), `email` (the Atlassian login the API token belongs to), `key_from` (**the id of a Secret entity**, `jira::Secret:<name>`; it must exist when the Site is made or edited). Readings: `user` (the display name Jira says the key belongs to), `state` (`checking`, `ok`, `error`), `error`, `observed_at`. **One Site per peer**: a second is refused (run another peer for another site).
- **`jira::Issue:<KEY>`** (`jira::Issue:ABC-123`): an issue. Readings: `key`, `summary`, `description` (plain text), `status` (the status name), `type`, `priority`, `assignee` (display name or null), `reporter`, `labels`, `comments` (a list of `{id, author, created, body}`, oldest first), `created`, `updated`, `url`, `ready` (true once Jira has answered for it), `error` (why it has no answers: `no such issue`, `no site`, what Jira said), `observed_at`.
- **`jira::Search:<name>`**: a query. Prop `jql` (writable); readings `keys` (the issues it found, in Jira's order, at most `--max-results`), `more` (true when Jira has more issues than were taken), `ready`, `error`, `observed_at`.
- **`jira::About:main`**: `doc` (one line) and `text` (how to use the peer).

## What the seat writes: create, edit, delete

- **Create** `jira::Secret:<name>` (props `{value}`, or none and write `value` after). **Edit** its `value` to change it. **Delete** (`retire = true`): the value is forgotten; a Site that names it goes to `state: error`.
- **Create** `jira::Site:<name>` with props `{site, email, key_from}`. Refused: a site that is not `http(s)://…`, no `email`, a `key_from` that names no Secret, a second Site. The peer then asks Jira who the key belongs to (`GET /rest/api/2/myself`) and shows `user` and `state`. **Edit** any of its props; **delete** the Site: its issues and searches stop being asked for (`error: "no site"`).
- **Create** `jira::Issue:<KEY>` with no props: the peer watches it: fetches it now and again every `--poll-ms`. Refused: a key that is not `PROJECT-123`, more issues than `--max-watch`. An issue Jira does not have is a node with `ready: true` and `error: "no such issue"`.
- **Create** `jira::Search:<name>` with `{jql}`; **edit** `jql` to change it.
- **Edit an issue**: write `summary`, `description` (text) or `labels` (a list of texts): the peer sends the change; the entity shows what Jira holds after the next fetch (it is fetched again at once). Write `status` with the NAME of a status the issue can go to (`"In Progress"`): the peer runs the transition that leads there; if there is none the write is refused and the receipt lists the statuses it can go to. Write `comment` (text): a comment is added; it shows in `comments`.
- **Delete** (`retire = true`) of an Issue or a Search: **only the watch ends. Nothing is deleted in Jira.**
- Nothing else is writable. A write that is not taken is refused in the write's receipt, with the reason. The receipt of a Secret's `value` never repeats it.

## Command line

`graphlink-jira serve --peer <name> [--ns jira] --poll-ms <n> --max-watch <n> --max-results <n> --slots --key-cap --val-cap --epoch --spins --depth --nap-ms [--token-file] [--die-with-parent]` (and the v2 options, as `graphlink-os`). Every number is the owner's: there is no default. There is no option for a site or a key: they are entities.

## Honesty

- Nothing here has run against a real Jira yet: the tests use a fake Jira (a local HTTP server that answers the shapes of REST v2).
- **A Secret's value passes through the seat on its way to the peer** (it is a write over the link). Whether the seat keeps a write in its journal is the seat's; this page does not claim the value stays out of it.
- The peer polls; it has no Jira webhooks. An issue changed elsewhere shows after the next poll.

## Not built

Creating an issue, assigning (an account id on Jira Cloud), attachments, worklogs, sprints and boards, webhooks, more than one Site.

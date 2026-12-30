# graphlink-jira: Jira issues as entities

A GraphLink peer that shows the issues of one Jira site as entities and takes edits to them. **Everything is an entity the seat creates, edits and deletes**, the connection too: the site, the key, the issues watched and the searches. The peer starts with nothing configured. Jira **Cloud** (Jira Data Center is not supported) is called through its REST API (version 2; searches by `/rest/api/2/search/jql` with `fields=key`, the older search having been removed), authorised by the login and API token (basic), with an HTTP library (`ureq`, TLS by rustls). The key is kept by `graphlink-vault`, sent only as the authorization header of a request, and is never in a command line, an entity reading, a log line or an error message. This page says what the code does now.

## Entities (namespace `jira`, from `--ns`)

- **`jira::Secret:<name>`**: a secret, kept by `graphlink-vault` (docs/vault.md): `value` is **write-only**, what shows is `set` and `set_at`, and the value is held in the machine's secret store under the Secret's name. The library's entry takes the `Vault` it uses; the binary opens the machine's (`Vault::open()`), tests give a `Memory` store and never touch the machine's.
- **`jira::Site:<name>`**: the connection. Props the seat writes: `site` (the base URL, `https://…`), `email` (the Atlassian login the API token belongs to), `key_from` (**the id of a Secret entity**, `jira::Secret:<name>`; it must exist when the Site is made or edited). Readings: `user` (the display name Jira says the key belongs to), `state` (`checking`, `ok`, `error`), `error`, `observed_at`. **One Site per peer**: a second is refused (run another peer for another site).
- **`jira::Issue:<KEY>`** (`jira::Issue:ABC-123`): an issue. Readings: `key`, `summary`, `description` (plain text), `status` (the status name), `type`, `priority`, `assignee` (display name or null), `reporter`, `labels`, `comments` (a list of `{id, author, created, body}`, oldest first), `created`, `updated`, `url`, `ready` (true once Jira has answered for it), `error` (why it has no answers: `no such issue`, `no site`, what Jira said), `observed_at`.
- **`jira::Comment:<KEY>:<n>`** (`jira::Comment:ABC-123:1`): a comment on the issue `<KEY>`, an entity of its own attached to the issue by its key (Jira's `/issue/{key}/comment` resource). Prop the seat writes at creation: `body` (text). Readings: `issue` (the key), `body`, `id` (the id Jira gave the comment), `result` (`ok`, or why Jira did not take it), `delivered` (true once Jira took it; last to change).
- **`jira::Transition:<KEY>:<n>`** (`jira::Transition:ABC-123:1`): a request to move the issue `<KEY>` to another status (Jira's `/issue/{key}/transitions` resource). Prop at creation: `to` (the NAME of the status). Readings: `issue`, `to`, `result` (`ok`, or why not: when no transition leads there, the statuses it can go to), `delivered`.
- **`jira::Search:<name>`**: a query. Prop `jql` (writable); readings `keys` (the issues it found, in Jira's order, at most `--max-results`), `more` (true when Jira has more issues than were taken), `ready`, `error`, `observed_at`.
- **`jira::About:main`**: `doc` (one line) and `text` (how to use the peer).

**Made by one create or by prop writes.** A Secret, a Site, a Search, a Comment and a Transition are made by one create with their props, or by writing their props one by one (the seat's door, `entity_create`, does that: one write per prop). Written one by one, the props are kept and the entity is made once, on the first turn (`--nap-ms`) in which no write to it arrived. What a create would have refused cannot be refused any more then, so the entity is made with the reason on it: a Site with `state` `error` and the reason in `error`, a Comment or a Transition with `delivered` false and the reason in `result`, a Search with the reason in `error`; a Secret that cannot be made is made with no value. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).

## What the seat writes: create, edit, delete

- **Create** `jira::Secret:<name>` (props `{value}`, or none and write `value` after). **Edit** its `value` to change it: every Site that names it is checked again at once with the new value. **Delete**: the value is forgotten; a Site that names it goes to `state: error`.
- **Create** `jira::Site:<name>` with props `{site, email, key_from}`. Refused: a `site` the key may not be sent to (see below), no `email`, a `key_from` that names no Secret, a second Site. The peer then asks Jira who the key belongs to (`GET /rest/api/2/myself`) and shows `user` and `state`. **Edit** any of its props; **delete** the Site: its issues and searches stop being asked for (`error: "no site"`).
- **Writing a Site's `site` clears its `key_from`**: nothing is sent to the new address until `key_from` is written again. Meanwhile the Site is `state: error`, and `error` says that `key_from` must be written.
- **A Secret with no value**: a Site that names it is `state: error` (the secret has no value) and Jira is not asked.
- **Create** `jira::Issue:<KEY>` with no props: the peer watches it: fetches it now and again every `--poll-ms`. Refused: a key that is not `PROJECT-123`, more issues than `--max-watch`. An issue Jira does not have is a node with `ready: true` and `error: "no such issue"`.
- **Create** `jira::Search:<name>` with `{jql}`; **edit** `jql` to change it.
- **Edit an issue's fields**: write `summary`, `description` (text) or `labels` (a list of texts): the peer sends the change; the entity shows what Jira holds after the next fetch (it is fetched again at once). The receipt is sent when Jira has answered (each request to Jira is bounded by `--timeout-ms`); a refusal carries what Jira said. The peer keeps serving meanwhile. A value of the wrong type is refused without asking Jira. A write Jira did not answer in time may or may not have been taken. Writes to one issue that are in flight together may reach Jira in any order. `status` is not written: a status change is a Transition.
- **Comment**: create `jira::Comment:<KEY>:<n>` with `{body}` (non-empty text), `<KEY>` an Issue that is watched, `<n>` digits. The create is taken at once (the receipt does not wait for Jira); the peer posts the comment (`POST /issue/<KEY>/comment`) and then shows `id`, `result` and `delivered` on the Comment. Creating the same Comment again does nothing; to say another thing create another `<n>`. A Comment is not edited. It shows in the Issue's `comments` after the next fetch.
- **Change status**: create `jira::Transition:<KEY>:<n>` with `{to}` (the NAME of a status, `"In Progress"`). The peer runs the transition that leads there (a `GET` and a `POST` of `/issue/<KEY>/transitions`) and shows `result` and `delivered`. If none leads there, `result` lists the statuses the issue can go to. A Transition is not edited.
- **Delete** of any entity here is the write of the prop `""` with the value null (what a setter's `entity = None` sends). There is no `retire`.
- **Delete** of an Issue or a Search: **only the watch ends. Nothing is deleted in Jira.** An Issue's Comments and Transitions go with it. **Delete** of a Comment or a Transition forgets it here (if Jira has not answered yet, the answer is dropped); the comment and the move stay in Jira.
- Nothing else is writable. A write that is not taken is refused in the write's receipt, with the reason. The receipt of a Secret's `value` never repeats it.

## Where the key is sent, and what is shown

- `site` must be `https`. Plain `http` is allowed only to this machine (the host is exactly `127.0.0.1`, `localhost` or `[::1]`), for a fake Jira. A URL with user info (`user@host`) is refused.
- **Redirects are never followed**: a 3xx answer is an error, and nothing is sent to the new address.
- **The key never appears in `error`, in a receipt or on stderr**, not inside text Jira sent either: the key and its base64 authorization form are scrubbed from any such text before it is shown.

## Command line

`graphlink-jira serve --peer <name> [--ns jira] --poll-ms <n> --timeout-ms <n> --max-watch <n> --max-results <n> --queue-bytes --window --stall-s --reassembly-bytes --nap-ms [--token-file] [--die-with-parent]` (and the v2 options, as `graphlink-os`). Every number is the owner's: there is no default. There is no option for a site or a key: they are entities.

`--timeout-ms` bounds every request to Jira. A Jira that never answers gives `state: error` and does not stall the peer: writes and other entities keep being served.

## Honesty

- Nothing here has run against a real Jira yet: the tests use a fake Jira (a local HTTP server that answers the shapes of REST v2).
- **A Secret's value passes through the seat on its way to the peer** (it is a write over the link). Whether the seat keeps a write in its journal is the seat's; this page does not claim the value stays out of it.
- The peer polls; it has no Jira webhooks. An issue changed elsewhere shows after the next poll.

## Not built

Creating an issue, assigning (an account id on Jira Cloud), attachments, worklogs, sprints and boards, webhooks, more than one Site.

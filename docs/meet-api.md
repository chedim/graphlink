# graphlink-meet-api: Google Meet as entities

`graphlink-meet-api serve --peer meetapi` is a peer that offers the Google Meet REST API v2 (`https://meet.googleapis.com/v2`) as entities in the namespace `meetapi` (flag `--ns`). It makes Meet spaces, ends their conferences, and reads what a finished meeting left: participants, transcripts, recordings. This page says what the code does now.

**Nothing here has been run against real Google.** The peer's tests run against a local fake server that checks the request shapes against Google's published reference (developers.google.com/workspace/meet/api/reference/rest/v2). Field names that the reference page does not state and that were written from the API's documented shape are listed under "Not verified" at the end.

## Entities

An entity is made once, by one create with its props or by writing the props one by one (the seat's door does that: the entity is made on the first turn, `--nap-ms`, in which no write to it arrived). Deleting an entity forgets it (a request in flight is dropped). Every entity shows `started`, `finished`, `status` (`ok` or `error`), `error` (why, in plain words) and `ms`.

### `meetapi::Space:<key>`: a meeting space

Creating it creates a space (`POST /v2/spaces`). Optional prop `access`: `OPEN`, `TRUSTED` or `RESTRICTED`, written as `config.accessType` and passed through as given (Google refuses a wrong one and its refusal is the `error`); not written, the organization's default applies. Shows `name` (the resource name, `spaces/<id>`), `meeting_uri`, `meeting_code`, `access` (what Google says it is, when it says).

Act `end`: write `end = true` on a made Space to end its active conference (`POST /v2/spaces/<id>:endActiveConference`). `ended` becomes `true`; if Google refuses (no active conference, no scope) `ended` is `false` and `error` says why.

### `meetapi::Search:<key>`: the conferences of a space

Prop `space`: a resource name (`spaces/<id>`), a meeting code (`abc-mnop-xyz`) or a meeting url (`https://meet.google.com/abc-mnop-xyz`). Lists the space's conference records (`GET /v2/conferenceRecords?filter=space.name="spaces/<id>"` or `space.meeting_code="<code>"`, every page). Shows `conferences`: the ids, newest first (Google's order).

### `meetapi::Conference:<id>`: one conference record

`<id>` is an id from a Search (`conferenceRecords/<id>` is accepted too). Shows `start`, `end` (absent while the conference is active), `space` (resource name), `participants` (a list of `{name, start, end}`: the display name, first join, last leave; `end` absent while present), `transcripts` (a list of `{id, state, docs_uri}`; `state` is `STARTED`, `ENDED` or `FILE_GENERATED`; `docs_uri` is the Google Docs export link once the file is generated; `id` is `<conference>/<transcript>`, the key of a Transcript) and `recordings` (`{id, state, drive_uri}`, the link of the file in Drive).

### `meetapi::Transcript:<conference>/<transcript>`: what was said

Created only when wanted, so the entries are read lazily. Shows `entries`: a list of `{participant, text, start}` in the order Google gives, `participant` the display name (the resource name when the participant is not found).

## Authentication

OAuth 2.0 with a refresh token, against Google's token endpoint (`https://oauth2.googleapis.com/token`, `grant_type=refresh_token`). The three secrets are in the vault (docs/vault.md) and are read by name from the system's secret store when a token is needed: `google-client-id`, `google-client-secret`, `google-refresh-token`. The operator writes each as `vault::Secret:<name>`. The consent flow that yields the refresh token is the operator's; the scopes it must grant:

- `https://www.googleapis.com/auth/meetings.space.created` (create spaces, end conferences, read what the app created)
- `https://www.googleapis.com/auth/meetings.space.readonly` (read any space and its conference records, participants, transcripts, recordings the user may see)

The access token is kept in the peer's memory only: it is refreshed when it has expired (`expires_in`) or when Google answers 401, once, and is on no entity, in no log and in no error. A missing secret, or a machine with no store, is `status` `error` with words that name the secret and `vault::Secret:<name>`; a refusal of the refresh says Google's `error` code and description, never a secret. There is no environment fallback.

## Endpoints, for tests

`GRAPHLINK_MEET_API_URL` (default `https://meet.googleapis.com/v2`) and `GRAPHLINK_MEET_TOKEN_URL` (default `https://oauth2.googleapis.com/token`) in the peer's environment name another server. The library takes them explicitly (`Bridge::with`).

## Command line

```
graphlink-meet-api serve --peer meetapi --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
```

`--peer` (required), `--ns` (default `meetapi`), `--nap-ms` (default 500), `--token-file`, `--die-with-parent`, and the four numbers of protocol v2, which are the owner's and have no default. The peer exits gracefully: when the seat's end is gone, or its parent, a request in flight is answered with an `error`. `meetapi::About:main` (`doc`, `text`) says how a mind uses the peer.

There are no default limits: lists are read to their last page (each page asks for 100, the largest page the API allows for conference records), and no request has a timeout.

## Not verified

- Nothing was run against real Google: no token exchange, no space made, no transcript read.
- The reference pages give the resource fields used here (`name`, `meetingUri`, `meetingCode`, `config.accessType`, `earliestStartTime`, `latestEndTime`, `signedinUser`/`anonymousUser`/`phoneUser.displayName`, transcript `state`/`docsDestination.exportUri`, recording `driveDestination.exportUri`, entry `participant`/`text`/`startTime`). The paths and the names of the list response fields (`participants`, `transcripts`, `recordings`, `transcriptEntries`) and `:endActiveConference` come from the API's documented shape, not from a page fetched while writing this.
- Whether `pageSize=100` is accepted by every list (it is the documented maximum of conferenceRecords).
- Whether the two scopes cover participants, transcripts and recordings for spaces the user did not create.

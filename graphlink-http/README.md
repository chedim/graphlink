# graphlink-http

Outbound HTTP as a graph on a GraphLink seat, joined over shared memory. The peer exposes `<ns>::Fetch:<name>` (`http` by default); there is no `Fetch.request` verb. The seat creates the entity with the request as its props, the peer makes the request, and the response is read back from the same entity (the model is HAR: a request and its response in one record).

**Request props** (given when the entity is created; nothing else is writable): `url` (http or https), `method` (GET), `headers` (an object), `body` (text; any other JSON is sent as its text), `stream` (bool), `lines` (with `stream`: each chunk holds whole lines), `keep` (with `stream`: `body` also holds the whole text), `bearer_env` (the name of an environment variable whose value is sent as `Authorization: Bearer <value>`; read by the peer, so it is on no entity, and the value is masked as `***` where the server prints it back, however short), `timeout_s` (no default: without it the request waits as long as the server does), `ca_pem` (https: PEM text of extra trusted roots, a private CA or a test; the webpki roots are always trusted; a failed verification is an `error` whose `head` names the certificate problem), `as` (how `body` is given: `raw`, the default, is the response text exactly as it came; `text` is an HTML page as readable text, with no tags, scripts or styles and the block structure (paragraphs, headings, list items, table rows) kept as line breaks; `markdown` is the page as markdown: headings, lists, links, code; the inline link targets are written as the page wrote them, `links` has them absolute. A body that is not HTML (JSON, plain text, anything whose `content-type` is not `text/html` or `application/xhtml+xml`) is left as it is in every mode. Any other value is an `error`. It changes `body` and `links` only: `headers`, `head` and `chunks` stay raw. The conversion is done here, in Rust, with no model call: `html2text` for `text` and `htmd` for `markdown`, both maintained, html5ever-based converters; `scraper` reads the links).

**Response props** (published as they change): `started` (seconds since the epoch), `finished` (false until the request is over), `chunks` (with `stream`: the pieces so far, a list of text), then at the end `status` (`ok` or `error`), `http_status`, `head` (the status line, or the reason of an error), `headers` (an object, names in lower case), `body` (the whole body, however long: there is no cap; not set when `stream` without `keep`), `error` (the reason, when `status` is `error`), `ms` (how long it took), `final_url` (the url the response came from; see Redirects), `links` (only with `as` `text` or `markdown` and an HTML body: a list of `{text, url}`, one per `<a href>` in page order, `text` the link's words and `url` made absolute against `final_url`; a fragment-only, `javascript:` or `mailto:` href is not listed).

**Redirects** are not followed: a 301/302/303/307/308 is the response, with its `http_status`, its `location` header (as the server wrote it, possibly relative) and whatever body it has. So the url that answered is always the url that was asked, and `final_url` says it; to follow a redirect, create a new Fetch with the `location`, made absolute.

**Made by one create or by prop writes.** A Fetch or a Query is made by one create with its props, or by writing its props one by one (the seat's door, `entity_create`, does that: one write per prop). Written one by one, the props are kept and the request is made once, on the first turn (`--nap-ms`) in which no write to it arrived; once it is made, a prop write is refused. A missing `url` (Fetch) or `text` (Query) cannot be refused any more then: the entity is made and over, `status` `error`, with the reason in `error`. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).

Removing the entity forgets the request: its props go, and a response still in flight is dropped. Making the same request again is a new entity. https is rustls (ring, the webpki roots, as the engine's Fetch was). A secret (the `bearer_env` value) that the server prints back is masked as `***` also when it is cut across two pieces of a stream: the tail that could start a secret is held back until the next piece, and the end releases it.

**Search.** `<ns>::Query:<name>` is a web search, made once like a Fetch (a new name for each; deleting the entity forgets it; it runs on its own thread). Props given at creation: `text` (the question, required), `site` (a domain or a list of domains: only results from them), `recent` (whole days: only results from the last n days), `count` (how many results). A prop not written is not sent: the service's own defaults apply. Published: `finished`, `status` (`ok` or `error`), `results` (a list of `{title, url, snippet}`, best first) and `error` (why, in plain words: the secret `tavily` is not written, the service refused it, no network). The results are pages to read: give a `url` to a Fetch with `as: text`. A request still in flight when the peer stops is answered with an `error`.

The service is a detail behind `Query`: `src/search.rs` holds it in one function (today Tavily, `POST https://api.tavily.com/search`, `Authorization: Bearer <key>`, body `{query, include_domains, start_date, max_results}`, the results' `content` is the `snippet`). The key is the vault secret named `tavily` (docs/vault.md): the peer reads it from the system's secret store by that name at the moment it builds a request, so it is written once, as `vault::Secret:tavily` (peers share a secret by its name, not through the link). It is on no entity and in no log, and there is no environment fallback. With no such secret, or no store on the machine, the Query shows `status` `error` and an `error` that names the secret and says how to write it. The endpoint is a constant that the environment variable `GRAPHLINK_SEARCH_URL` overrides (a test server, another gateway).

**Help** is the entity `http::About:main` (class About): `doc`, one line, and `text`, how a mind uses the peer (how to make a request and what to read on the Fetch). The peer publishes it when it connects.

**No limits.** There is no default cap on a body (the engine's 64 MiB is gone), no default time limit (`timeout_s` is the request's own opt-in) and no minimum length for a masked secret. A body larger than the seat's link takes is the link's matter: over protocol v2 the seat's `reassembly_bytes` is the only bound.

```
graphlink-http serve --peer http
```


Every flag but `--peer` has a default; a flag given beats it. The defaults are the seat wizard's, so a seat that declares the peer with its defaults needs no number here.

| flag | default | why |
|---|---|---|
| `--ns` | the peer's own name | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |

The four protocol v2 options work as in graphlink-os. Not here: the inbound door (`Http.listen`, `Request.*`), which is the engine's listener.

# graphlink-http

Outbound HTTP as a graph on a GraphLink seat, joined over shared memory. The peer exposes `<ns>::Fetch:<name>` (`http` by default); there is no `Fetch.request` verb. The seat creates the entity with the request as its props, the peer makes the request, and the response is read back from the same entity (the model is HAR: a request and its response in one record).

**Request props** (given when the entity is created; nothing else is writable): `url` (http or https), `method` (GET), `headers` (an object), `body` (text; any other JSON is sent as its text), `stream` (bool), `lines` (with `stream`: each chunk holds whole lines), `keep` (with `stream`: `body` also holds the whole text), `bearer_env` (the name of an environment variable whose value is sent as `Authorization: Bearer <value>`; read by the peer, so it is on no entity, and the value is masked as `***` where the server prints it back, however short), `timeout_s` (no default: without it the request waits as long as the server does), `ca_pem` (https: PEM text of extra trusted roots, a private CA or a test; the webpki roots are always trusted; a failed verification is an `error` whose `head` names the certificate problem).

**Response props** (published as they change): `started` (seconds since the epoch), `finished` (false until the request is over), `chunks` (with `stream`: the pieces so far, a list of text), then at the end `status` (`ok` or `error`), `http_status`, `head` (the status line, or the reason of an error), `headers` (an object, names in lower case), `body` (the whole body, however long: there is no cap; not set when `stream` without `keep`), `error` (the reason, when `status` is `error`), `ms` (how long it took).

Removing the entity forgets the request: its props go, and a response still in flight is dropped. Making the same request again is a new entity. https is rustls (ring, the webpki roots, as the engine's Fetch was). A secret (the `bearer_env` value) that the server prints back is masked as `***` also when it is cut across two pieces of a stream: the tail that could start a secret is held back until the next piece, and the end releases it.

**No limits.** There is no default cap on a body (the engine's 64 MiB is gone), no default time limit (`timeout_s` is the request's own opt-in) and no minimum length for a masked secret. A body larger than the seat's link takes is the link's matter: over protocol v2 the seat's `reassembly_bytes` is the only bound.

```
graphlink-http serve --peer http --slots 8192 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000000 --depth 32 --nap-ms 20
```

Every number is the owner's; the four protocol v2 options work as in graphlink-os. Not here: the inbound door (`Http.listen`, `Request.*`), which is the engine's listener.

# graphlink-http

Outbound HTTP as a graph on a GraphLink seat, joined over shared memory. The peer exposes `<ns>::Fetch:<name>` (`http` by default); there is no `Fetch.request` verb. The seat creates the entity with the request as its props, the peer makes the request, and the response is read back from the same entity (the model is HAR: a request and its response in one record).

**Request props** (given when the entity is created; nothing else is writable): `url` (http only), `method` (GET), `headers` (an object), `body` (text; any other JSON is sent as its text), `stream` (bool), `lines` (with `stream`: each chunk holds whole lines), `keep` (with `stream`: `body` also holds the whole text), `bearer_env` (the name of an environment variable whose value is sent as `Authorization: Bearer <value>`; read by the peer, so it is on no entity, and a value of 16 or more characters is masked as `***` where the server prints it back), `timeout_s` (60).

**Response props** (published as they change): `started` (seconds since the epoch), `finished` (false until the request is over), `chunks` (with `stream`: the pieces so far, a list of text), then at the end `status` (`ok` or `error`), `http_status`, `head` (the status line, or the reason of an error), `headers` (an object, names in lower case), `body` (not set when `stream` without `keep`), `error` (the reason, when `status` is `error`), `ms` (how long it took).

Removing the entity forgets the request: its props go, and a response still in flight is dropped. Making the same request again is a new entity. https is refused (`error`: no tls in this peer yet).

```
graphlink-http serve --peer http --slots 8192 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000000 --depth 32 --nap-ms 20
```

Every number is the owner's; the four protocol v2 options work as in graphlink-os. Not here: the inbound door (`Http.listen`, `Request.*`), which is the engine's listener.

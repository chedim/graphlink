# graphlink-router

A transparent **router** for GraphLink. A client asks a link to reach a namespace it does not own (protocol v3 `seek`); the router answers as if it were the owner of that namespace and forwards the client's ops to the owner — directly, or through another router. The owner and the graph never learn a router was involved.

```
graphlink-router listen <addr> --name <router-name> [--route <ns>=<addr>]... [--secret-file <f>] [--allow-remote]
```

- **`--route <ns>=<addr>`** (repeatable): where a seek for `ns` (or any `ns::...` id) goes; the longest matching route wins. The next hop is the owner itself or another router, which seeks on in turn.
- **`--name <router-name>`**: the router's name, put on a seek's `path`; a router that finds its own name there refuses a loop. A seek's `ttl` is spent one per router.
- **`--secret-file <f>`**: every client hello must carry a token that verifies and names the client's namespace. The client's token is forwarded to the next hop, so the owner still authenticates the original requester.
- **`--allow-remote`**: listen beyond loopback; requires `--secret-file`.

The client (a host resolver) opens a link with `seek = <ns>` and offers protocol 3; the router fronts that namespace and relays `sub`, `unsub`, `read`, `wr`, `q` to the owner and `val`, `res`, `page` back. Loop prevention rides in the seek (`path`, `ttl`). Part of [GraphLink](https://github.com/chedim/graphlink). MIT licensed.

# graphlink-vault

Secrets for GraphLink peers: a library with the rules of a write-only `Secret` entity over the safest store the machine has, and a peer, `graphlink-vault serve`, that offers `<ns>::Secret:<name>` to a seat. The reference is docs/vault.md.

```
graphlink-vault serve --peer vault --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
```

| flag | default | why |
|---|---|---|
| `--ns` | `vault` | the namespace |
| `--nap-ms` | 500 | the loop's nap |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2: the owner's, required |
| `--token-file` | none | no token, no grants |
| `--die-with-parent` | off | stop when the process that started it ends |

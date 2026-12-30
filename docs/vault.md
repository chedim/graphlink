# graphlink-vault: secrets for peers

A library that every GraphLink peer holding credentials embeds, and a peer program, `graphlink-vault serve`, that offers the same `Secret` entity to a seat by itself. It gives a peer the `Secret` entity with the rules a secret needs, and keeps the values in the safest store the machine has. This page says what the code does now.

## The Secret entity

A peer that embeds the vault offers `<ns>::Secret:<name>` and routes its writes to the vault:

- **Create** (optionally with `{value}`), **edit** its `value`, **delete** (`retire = true`): the value is forgotten.
- `value` is **write-only**: the vault has no call that returns it to an entity, a receipt, an error or a log. What the peer shows is `set` (a value is held) and `set_at` (when it was written, seconds since 1970).
- The only reader of a value is the embedding peer's own code, through `Vault::value(name)`, at the moment it needs it (to build a request). It does not keep it in a node.
- A refusal never repeats the value. A name is 1 to 128 characters of letters, digits, `-`, `_` and `.`; a value is not empty and is one line (no control character).

## The peer: `graphlink-vault serve`

```
graphlink-vault serve --peer vault
```

A peer in the shape of graphlink-cron and graphlink-http (shared memory, no listener, no TCP), offering `<ns>::Secret:<name>` with the rules above. The flags are the other peers': `--peer` (required), `--ns` (default `vault`), `--nap-ms` (default 500), `--token-file`, `--die-with-parent`, and the four numbers of protocol v2 (`--queue-bytes --window --stall-s --reassembly-bytes`), which are the owner's and have no default.

- **Create** with one `{props: {value}}`, or with no props, or prop by prop: the seat's door writes the props one at a time, so the props written are kept and the Secret is made once, on the first turn (`--nap-ms`) in which no write to it arrived. A prop other than `value` is refused. A name or a value that breaks the rules is refused at the write that carries it, with words that never repeat the value. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).
- **Edit** `value` on a Secret that exists: written to the store. **Delete** (`retire`): the value is forgotten, in the store too.
- The entity shows `set` and `set_at`, nothing else; `value` is the one setter. `<ns>::About:main` (`doc`, `text`) says how a mind uses it.
- The store is `Vault::open()` (`Native`), opened when the peer starts. On a machine with no secret store the peer still runs and answers every Secret it is asked to make with `status` `error` and `error` in words (`no secret store on this machine: …`); nothing is kept. A store failure on a write is the same: the Secret shows `status` `error` and the reason, never the value. The peer exits gracefully: when the seat's end is gone, or its parent, it stops.
- Peers share a secret by its name through the store: `vault::Secret:work-key` and `jira::Secret:work-key` are one secret.

## Where the values live

Behind the `Store` trait: `set`, `get`, `delete`.

- **`Native`**: the system's own secret store, through the `keyring` crate: the login Keychain on macOS, Credential Manager on Windows, the Secret Service (GNOME Keyring, KWallet) on Linux and the BSDs. Service `graphlink-vault`, account = the secret's name. **The name is the key, not the namespace**: `jira::Secret:work-key` and `google::Secret:work-key` are the same secret, so peers share a secret by its name, through the store, not through the link. The stores encrypt at rest under the person's login. macOS asks the person (a dialog) the first time a program it does not know reads an item, and again when that program is rebuilt.
- **`Memory`**: for tests and for a peer that must not keep anything: gone when the process ends.
- `Vault::open()` is `Native`; **a machine with no secret store (a Linux box with no desktop session) is an error**, `no secret store on this machine: …`: there is no plain-file fallback.
- macOS and Linux have been run: on Linux, with `gnome-keyring` as the Secret Service (a blank-password login keyring in a user service), the peer wrote a secret and a second peer (`graphlink-http`) read it by name. The crate builds libdbus from source on Linux (`vendored`), so a cross-built peer needs no libdbus on the machine. The Windows path is written to the crate's documentation and **not tested**. The peer's tests use the `Memory` store and never touch the machine's.

## Not built

Listing the names a store holds, rotating a value, a secret that expires.

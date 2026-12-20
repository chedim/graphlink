# graphlink-vault: secrets for peers

A library (not a peer) that every GraphLink peer holding credentials embeds. It gives the peer a `Secret` entity with the rules a secret needs, and keeps the values in the safest store the machine has. This page says what the code does now.

## The Secret entity

A peer that embeds the vault offers `<ns>::Secret:<name>` and routes its writes to the vault:

- **Create** (optionally with `{value}`), **edit** its `value`, **delete** (`retire = true`): the value is forgotten.
- `value` is **write-only**: the vault has no call that returns it to an entity, a receipt, an error or a log. What the peer shows is `set` (a value is held) and `set_at` (when it was written, seconds since 1970).
- The only reader of a value is the embedding peer's own code, through `Vault::value(name)`, at the moment it needs it (to build a request). It does not keep it in a node.
- A refusal never repeats the value. A name is 1 to 128 characters of letters, digits, `-`, `_` and `.`; a value is not empty and is one line (no control character).

## Where the values live

Behind the `Store` trait: `set`, `get`, `delete`.

- **`Native`**: the system's own secret store, through the `keyring` crate: the login Keychain on macOS, Credential Manager on Windows, the Secret Service (GNOME Keyring, KWallet) on Linux and the BSDs. Service `graphlink-vault`, account = the secret's name. **The name is the key, not the namespace**: `jira::Secret:work-key` and `google::Secret:work-key` are the same secret, so peers share a secret by its name, through the store, not through the link. The stores encrypt at rest under the person's login. macOS asks the person (a dialog) the first time a program it does not know reads an item, and again when that program is rebuilt.
- **`Memory`**: for tests and for a peer that must not keep anything: gone when the process ends.
- `Vault::open()` is `Native`; **a machine with no secret store (a Linux box with no desktop session) is an error**, `no secret store on this machine: …`: there is no plain-file fallback.
- Only macOS has been run. The Windows and Linux paths are written to the crate's documentation and **not tested**.

## Not built

Listing the names a store holds, rotating a value, a secret that expires.

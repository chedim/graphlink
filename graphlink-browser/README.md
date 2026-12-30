# graphlink-browser

A real headless Chrome as a graph on a GraphLink seat, over shared memory. `<ns>::Page:<key>` is a tab: the seat writes `url`, the peer publishes `status`, `title`, `final_url`, `text`, `elements` and `error`, and follows the page as it changes. The acts `Page:<key>:click|type|press|scroll:<n>` do what a person would and answer `ok` or a refusal. Deleting the Page closes the tab.

The browser is the host's (`--chrome <path>`, the `CHROME` environment variable, or the usual names on PATH); nothing is downloaded. Full reference: [docs/browser-peer.md](../docs/browser-peer.md).

```
graphlink-browser serve --peer browser
```

Tests (`cargo test -p graphlink-browser`) need a Chrome; they are skipped with a message when none is installed.

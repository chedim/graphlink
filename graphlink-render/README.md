# graphlink-render

Scenes (2D and 3D) as a graph on a GraphLink seat, joined over shared memory. The seat EDITS `render::Surface:<s>`, `Camera:<c>`, `Node:<n>` and `Pick:<s>`; the peer draws with the renderer library euc (a CPU rasterizer, no GPU or window) and shows `Frame:<s>.png` (base64) and `Pick.hit`.

`graphlink-render serve --peer <name> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> [--ns render] [--nap-ms 100] [--token-file <path>] [--die-with-parent]`

The entities, the mapping of a Node onto each candidate library, the recommendation and what is not built: [docs/graphlink-render.md](../docs/graphlink-render.md). Tests: `cargo test -p graphlink-render`.

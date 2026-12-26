# graphlink-render: scenes as a graph, drawn by an existing renderer library

**Status.** In progress, on main of this repo. NOW (`graphlink-render`, 10 tests): the peer starts, takes a `Surface`, a `Camera` and `Node`s of kind `box` and `quad` (3D and flat/2D), draws one offscreen frame with euc and publishes it as a PNG, answers a `Pick`. NOT built: lines, text, meshes, a node's rotation and scale, `state` (dim, hover), animation, a window, GPU. Each is under "Next".

## What it is

A GraphLink peer over shared memory (the shape of graphlink-cron, graphlink-fs, graphlink-os: `serve --peer <name>`, namespace `render` by default, the four numbers of v2 required and the owner's, memory only: no listener, no TCP; a bridge carries a remote client). The seat EDITS entities; the peer MAPS them onto a renderer library and shows what came out. Behaviour is in the graph; the peer is the host of a library. It writes no rasterizer: the library does the triangles and the depth buffer; the peer's own code is the mapping (entity to library call) and the camera matrices.

The page does the same with its own mapping (`ship_canvas.js`: a perspective on a 2D canvas, painter's algorithm). That stays the page's; the SAME entities would map there onto three.js or babylon (see the table). Not the same as `graphlink-face`: that is a deterministic grid of shaded ASCII cells for the console; nothing in it draws pixels, and nothing is reused from it except the rule that a render is a pure function of its input.

## The entities (backend-neutral: this is the contract, a backend is chosen by which peer the seat loads)

Ids are `<ns>::<Class>:<name>`. Relations are entity ids (a string), never a list of numbers. Every value is plain data.

| Entity | Writable props | Read props (the peer's) |
|---|---|---|
| `Surface:<s>` | `width`, `height` (pixels), `background` (`#rrggbb`), `camera` (id of a `Camera`), `root` (id of a `Node`), `output` (`"png"` or null) | `status` (`ok`, or what is missing), `frame` (id of `Frame:<s>`, once drawn) |
| `Camera:<c>` | `mode` (`persp` or `flat`), `near`, `far`; persp: `yaw`, `pitch`, `dist`, `fov`, `tx`, `ty`, `tz` (the page's camera: orbit round the target); flat: `tx`, `ty`, `zoom` | |
| `Node:<n>` | `parent` (id of a `Node`, or null), `kind` (`box`, `quad`), `pos` ([x,y,z] local to the parent), `size` ([w,h,d]), `colour` (`#rrggbb`) | |
| `Pick:<s>` | `at` ([x,y] pixels on the surface `<s>`) | `for` (the `at` answered), `hit` (the id of the topmost `Node` there, or null) |
| `Frame:<s>` | none | `png` (base64 text), `width`, `height`, `seq` (counts frames) |

- **No defaults.** A prop that is not written is not invented: `Surface.status` names what is missing (`camera needs near`), a node without its `kind`, `size` or `colour` is not drawn (a node without `pos` is at its parent's place: the identity, not a default). Props arrive one at a time (a creation may carry none); a write to an entity that does not exist creates it. Deleting the entity removes it (a `Surface` deleted drops its `Frame`).
- **The scene graph is ours.** `parent` is the hierarchy; the peer derives world positions itself (today the sum of `pos` along the chain). The library never owns the scene, so a backend swap does not move data.
- **Picking by entity id.** The peer draws a second pass with each node's index as its pixel value (an id buffer) and `hit` is the node at the pixel; write `Pick.at`, read `Pick.hit` and `Pick.for` (write-then-read; `for` says which `at` the `hit` answers).
- **How pixels leave.** As `Frame:<s>.png`: base64 text of a PNG, one value; protocol v2 cuts it into chunks and the seat's replica reassembles it under the seat's `reassembly_bytes`: the way graphlink-fs publishes a file's `content`. No new transport. Drawn when the scene changed (nothing at rest), only while `Surface.output` is `png`. A window or a native surface later is another `output` value of the same entities.
- **Animation is data (Next).** A `Node.anim`: `{prop, start, duration, from, to}` with the clock the peer is given; the peer interpolates inside the draw, nothing is written per frame.

## Backends: what a Node maps to

Measured on this Mac (release, clean target, `-j 2`, packages = `cargo tree` unique lines with the features named; the weight of the library alone). "Scene graph" = does the library own one (then a Node maps to a library node) or do we keep world transforms.

| Library | Kind | Packages / clean build | Scene graph | box, quad | line, text, mesh | Picking | Headless (macOS, Linux, Android) | License |
|---|---|---|---|---|---|---|---|---|
| **euc 0.5.3** | CPU 3D rasterizer, shaders are Rust | 29 (default features) / 6 s | none: we keep world transforms | triangles, depth buffer | lines as thin quads; text no (needs a font drawer); mesh = vertices | id buffer, a second pass, on the CPU | yes everywhere: no GPU, no window, pure Rust | Apache-2.0 AND MIT |
| tiny-skia 0.12 | CPU 2D | 35 (with png) / 5 s | none | polygons | paths, strokes yes; text via a font crate | by our own hit test | yes everywhere | BSD-3 |
| wgpu 31 (metal, wgsl) | GPU API | 90 / 48 s | none | our WGSL shaders | same, we write them | id buffer plus readback | macOS Metal yes; Linux needs a Vulkan driver (a headless box may have none); Android Vulkan/GLES | MIT/Apache |
| three-d 0.19 | GL on top | 78 / 20 s (default features) | no (objects) | built in | built in | GPU or ray | needs a GL context: headless only by EGL (Linux); macOS no | MIT |
| vello 0.12 | GPU 2D (on wgpu) | 144 (default) / not built | none | paths | paths, text | ours | as wgpu | Apache/MIT |
| resvg 0.51 | SVG to pixels | 112 / not built | the SVG tree | `rect`, `polygon` | all of SVG | ours | yes (CPU) | Apache/MIT |
| kiss3d 0.47, macroquad, raylib-rs | window toolkits | 404 / 48 / 18 (raylib-sys is C) | their own | yes | yes | yes | a window or GL context is the point of them; not built | BSD-3 / MIT / zlib |
| bevy_render | engine | 405 / not built | yes (ECS) | yes | yes | yes | possible, heavy | MIT/Apache |

Not evaluated: rend3 (not maintained as far as the registry shows); the page's three.js and babylon.js (out of the peer's scope; their mapping is the same table: `box` is a `BoxGeometry` mesh, `quad` a `PlaneGeometry`, `parent` is `Object3D.add`, `Pick` is a raycaster or an id render target, `Frame` is not needed: the page draws to its own canvas).

**Recommendation: euc for the first peer.** It is the only one in the list that gives 3D and 2D (a `flat` camera is an orthographic matrix) with a depth buffer and an id buffer, with no GPU, window or driver: it runs the same on a Mac, a Linux box without a graphics card and an Android process, builds in seconds with a handful of packages, and its output is deterministic (the test compares pixels). What it does not give: lines, text, antialiasing, speed on a big scene, a GPU. Those are the reasons for a second backend, not for the first.

**A second backend is a second peer program, same entities.** `graphlink-render-gpu` (wgpu) or `graphlink-render-2d` (tiny-skia, for paths and text) would be another crate that reads the same entities and publishes the same `Frame`; the seat loads the one it wants (the `peers` fact), a peer does not choose at run time. That adds the least machinery: no backend trait, no feature flags, and the entity shape is the contract between them. The code the two would share (the entity store, the validation, the base64 and the PNG, the camera) is one small library crate if and when a second exists; until then it stays inside this crate.

## Proposals, not approved

These numbers are mine and the operator has not approved them: the light direction `[-0.4, 0.8, 0.45]` (normalised) and the shade `0.45 + 0.55 * max(0, n.l)` of a face in a `persp` view (copied from the page's flat shading); a `flat` view is unshaded; the default nap of the loop, 100 ms; the depth range of a camera is NOT a default: `near` and `far` are the owner's props.

## Next

Lines and text (a second peer on tiny-skia is the likely place), a node's rotation and scale, `state` (dim, hover) as a colour mix, animation as data, `output: "window"`, the camera of a surface following a node.

## Tests

`tests/frame.rs`: a fake seat (the rig of graphlink-cron) writes a surface, a camera and nodes; the PNG it publishes is decoded and compared with the expected colours at known pixels; `Pick`; the refusal of bad values; no frame while `output` is null. `tests/exit.rs`: the real program starts on the seat's rings and ends, saying goodbye, when the seat's end is gone. `tests/defaults.rs`: the command line.

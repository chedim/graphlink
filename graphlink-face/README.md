# graphlink-face

The face kernel: a character's head, flat or turned, as a grid of cells. A cell is a brightness (an index in the 16-glyph ramp ` .'`:-~=+*oxX#%@`) and a layer (the head, or the accent cells); the colours are each surface's own. The design is docs/face-renderer.md in membrane (#1143).

**Built so far (slice 1): the baby, flat and turned.** `Params::load(base.json, characters.json, "baby")`, `FaceR::new(&params, cols, rows).render(&pose, tm)`, `Head3D::new(face).render(&pose, yaw, pitch)`. A character that sets a constant of a part not ported yet (a beak, a lock, wool, rays, ...) is refused by that constant's name; the slices after this one add the parts and the other characters.

- **Deterministic.** The kernel reads no clock and no libm: `sin` and `cos` are its own (`src/math.rs`, the fdlibm kernels), the dither is an integer hash, and `sqrt` is IEEE-exact on every target. The same input gives the same cells on any machine.
- **`reference/`** is the Python renderer the console runs, frozen as the specification (see its README); **`golden/`** holds its output at fixed poses, angles and sizes (`golden.json`: the flat face at 11 sizes; `golden3d.json`: the turned head at 28 and 60 rows) and the generators. `golden/check.sh` regenerates them from `reference/` and compares.
- **Tests** (`cargo test -p graphlink-face`): `tests/golden.rs` compares every cell of every golden frame, flat (42 frames, 215,248 cells) and turned (48 frames, 330,752 cells), with no tolerance: a cell that differs fails the test and the test reports how many and by how many steps of the ramp. `src/math.rs` checks `sin`/`cos` against the platform's within one ulp, and Python's rounding of halves.

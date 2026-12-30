//! A scene as a graph (docs/graphlink-render.md): the seat writes a Surface, a Camera and Nodes; the peer draws with euc and publishes `Frame:<s>.png`; the PNG is compared at known pixels.
mod common;
use common::*;
use graphlink_core::frame::Op;
use graphlink_render::b64;
use graphlink_render::bridge::Bridge;
use serde_json::{json, Value as J};

fn rig(tag: &str) -> (FakeSeat, Bridge) {
    let mut seat = FakeSeat::start(tag);
    let peer = seat.peer();
    let mut b = Bridge::new(peer, NS);
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b)
}
fn turns(seat: &mut FakeSeat, b: &mut Bridge) { for _ in 0..30 { b.tick().unwrap(); seat.pump(); } }
fn make(seat: &mut FakeSeat, wid: &str, id: &str, props: J) { seat.write(wid, &format!("render::{id}"), "", json!({"props": props})); }
fn refusal(seat: &FakeSeat, w: &str) -> Option<Option<String>> { seat.ops().into_iter().find_map(|o| match o { Op::Res { wid, refused } if wid == w => Some(refused), _ => None }) }

/// the decoded frame: (width, height, rgba)
fn frame(seat: &FakeSeat, s: &str) -> (u32, u32, Vec<u8>) {
    let t = seat.cell(&format!("render::Frame:{s}"), "png").expect("a frame was published");
    let bytes = b64::decode(t.as_str().unwrap()).unwrap();
    let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}
fn px(f: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] { let i = ((y * f.0 + x) * 4) as usize; [f.2[i], f.2[i + 1], f.2[i + 2], f.2[i + 3]] }
fn near(a: [u8; 4], want: [u8; 3]) -> bool { (0..3).all(|i| (a[i] as i32 - want[i] as i32).abs() <= 1) && a[3] == 255 }

/// a 200x100 surface seen flat (1 unit = 1 pixel, the target at its centre): a red quad centred on (100, 50)
fn flat_scene(seat: &mut FakeSeat) {
    make(seat, "w1", "Camera:c", json!({"mode": "flat", "near": 0, "far": 10, "tx": 100, "ty": 50, "zoom": 1}));
    make(seat, "w2", "Node:r", json!({"parent": null, "pos": [0, 0, 0]}));
    make(seat, "w3", "Node:q", json!({"parent": "render::Node:r", "kind": "quad", "pos": [100, 50, 1], "size": [40, 20, 0], "colour": "#ff0000"}));
    make(seat, "w4", "Surface:s", json!({"width": 200, "height": 100, "background": "#000000", "camera": "render::Camera:c", "root": "render::Node:r", "output": "png"}));
}

#[test]
fn a_flat_quad_is_drawn_where_the_scene_puts_it() {
    let (mut seat, mut b) = rig("r-flat");
    flat_scene(&mut seat);
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("ok")));
    let f = frame(&seat, "s");
    assert_eq!((f.0, f.1), (200, 100));
    assert!(near(px(&f, 100, 50), [255, 0, 0]), "the quad's centre: {:?}", px(&f, 100, 50));
    assert!(near(px(&f, 85, 45), [255, 0, 0]) && near(px(&f, 115, 55), [255, 0, 0]), "inside its corners");
    assert!(near(px(&f, 10, 10), [0, 0, 0]) && near(px(&f, 100, 80), [0, 0, 0]) && near(px(&f, 130, 50), [0, 0, 0]), "the background outside it (down is +y)");
    assert_eq!(seat.cell("render::Frame:s", "seq"), Some(json!(1)));
    assert_eq!(seat.cell("render::Surface:s", "frame"), Some(json!("render::Frame:s")));
}

#[test]
fn a_child_moves_with_its_parent() {
    let (mut seat, mut b) = rig("r-child");
    flat_scene(&mut seat);
    turns(&mut seat, &mut b);
    seat.write("w5", "render::Node:r", "pos", json!([30, 0, 0]));
    turns(&mut seat, &mut b);
    let f = frame(&seat, "s");
    assert!(near(px(&f, 130, 50), [255, 0, 0]), "the quad now centred on x=130");
    assert!(near(px(&f, 85, 50), [0, 0, 0]), "and no longer at its old place");
    assert_eq!(seat.cell("render::Frame:s", "seq"), Some(json!(2)), "a changed scene is one more frame");
}

/// a green box 2 units on a side at the origin, a red quad 2 units behind it, the camera on +z looking at the origin: the box hides the middle of the quad (the depth buffer, not the order of writing)
fn persp_scene(seat: &mut FakeSeat) {
    make(seat, "w1", "Camera:c", json!({"mode": "persp", "yaw": 0, "pitch": 0, "dist": 10, "fov": 0.5, "tx": 0, "ty": 0, "tz": 0, "near": 0.1, "far": 100}));
    make(seat, "w2", "Node:q", json!({"parent": "render::Node:r", "kind": "quad", "pos": [0, 0, -2], "size": [6, 3, 0], "colour": "#ff0000"}));
    make(seat, "w3", "Node:b", json!({"parent": "render::Node:r", "kind": "box", "pos": [0, 0, 0], "size": [2, 2, 2], "colour": "#00c800"}));
    make(seat, "w4", "Node:r", json!({"pos": [0, 0, 0]}));
    make(seat, "w5", "Surface:s", json!({"width": 200, "height": 100, "background": "#101010", "camera": "render::Camera:c", "root": "render::Node:r", "output": "png"}));
}

#[test]
fn a_box_in_perspective_hides_what_is_behind_it() {
    let (mut seat, mut b) = rig("r-persp");
    persp_scene(&mut seat);
    turns(&mut seat, &mut b);
    let f = frame(&seat, "s");
    // the front face is lit by the proposal light: 200 * (0.45 + 0.55 * 0.4494) = 139
    assert!(near(px(&f, 100, 50), [0, 139, 0]), "the box's front face: {:?}", px(&f, 100, 50));
    assert!(near(px(&f, 135, 50), [178, 0, 0]), "the quad past the box's side, shaded like a face (255 * 0.697): {:?}", px(&f, 135, 50));
    assert!(near(px(&f, 100, 8), [16, 16, 16]) && near(px(&f, 5, 50), [16, 16, 16]), "the background");
}

#[test]
fn pick_answers_with_the_entity_under_the_pixel() {
    let (mut seat, mut b) = rig("r-pick");
    persp_scene(&mut seat);
    make(&mut seat, "p1", "Pick:s", json!({"at": [100, 50]}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(json!("render::Node:b")));
    assert_eq!(seat.cell("render::Pick:s", "for"), Some(json!([100, 50])));
    seat.write("p2", "render::Pick:s", "at", json!([135, 50]));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(json!("render::Node:q")), "the quad behind, where the box is not");
    seat.write("p3", "render::Pick:s", "at", json!([5, 5]));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(J::Null), "nothing there");
    seat.write("p4", "render::Pick:s", "at", json!([5000, 5]));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(J::Null), "outside the surface");
}

#[test]
fn no_frame_without_an_output_and_the_status_says_what_is_missing() {
    let (mut seat, mut b) = rig("r-out");
    flat_scene(&mut seat);
    seat.write("w5", "render::Surface:s", "output", J::Null);
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Frame:s", "png"), None, "nothing is drawn for nobody");
    seat.write("w6", "render::Camera:c", "far", J::Null);
    seat.write("w7", "render::Surface:s", "output", json!("png"));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("camera needs far")));
}

#[test]
fn bad_values_are_refused_and_change_nothing() {
    let (mut seat, mut b) = rig("r-refuse");
    flat_scene(&mut seat);
    seat.write("x1", "render::Node:q", "colour", json!("red"));
    seat.write("x2", "render::Node:q", "kind", json!("sphere"));
    seat.write("x3", "render::Node:q", "pos", json!([1, 2]));
    seat.write("x4", "render::Surface:s", "frame", json!("x"));
    seat.write("x5", "render::Frame:s", "png", json!("x"));
    seat.write("x6", "render::Camera:c", "mode", json!("fisheye"));
    seat.write("x7", "other::Node:q", "colour", json!("#000000"));
    turns(&mut seat, &mut b);
    for w in ["x1", "x2", "x3", "x4", "x5", "x6", "x7"] { assert!(matches!(refusal(&seat, w), Some(Some(_))), "{w}: {:?}", refusal(&seat, w)); }
    assert_eq!(seat.cell("render::Node:q", "colour"), Some(json!("#ff0000")));
    assert!(near(px(&frame(&seat, "s"), 100, 50), [255, 0, 0]));
}

#[test]
fn deleting_the_surface_takes_its_frame_with_it() {
    let (mut seat, mut b) = rig("r-del");
    flat_scene(&mut seat);
    turns(&mut seat, &mut b);
    assert!(seat.cell("render::Frame:s", "png").is_some());
    seat.write("d1", "render::Surface:s", "", J::Null);
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "status"), None);
    assert_eq!(seat.cell("render::Frame:s", "png"), None);
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{props}` create): the same scene is drawn.
#[test]
fn a_scene_made_by_writing_every_prop_one_by_one_is_drawn_as_the_one_made_by_creates() {
    let (mut seat, mut b) = rig("r-flat-props");
    let mut n = 0;
    let mut each = |seat: &mut FakeSeat, id: &str, props: J| for (k, v) in props.as_object().unwrap() { n += 1; seat.write(&format!("p{n}"), &format!("render::{id}"), k, v.clone()); };
    each(&mut seat, "Camera:c", json!({"mode": "flat", "near": 0, "far": 10, "tx": 100, "ty": 50, "zoom": 1}));
    each(&mut seat, "Node:r", json!({"parent": null, "pos": [0, 0, 0]}));
    each(&mut seat, "Node:q", json!({"parent": "render::Node:r", "kind": "quad", "pos": [100, 50, 1], "size": [40, 20, 0], "colour": "#ff0000"}));
    each(&mut seat, "Surface:s", json!({"width": 200, "height": 100, "background": "#000000", "camera": "render::Camera:c", "root": "render::Node:r", "output": "png"}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("ok")));
    let f = frame(&seat, "s");
    assert!(near(px(&f, 100, 50), [255, 0, 0]) && near(px(&f, 10, 10), [0, 0, 0]));
}

/// The seat sends the writes of one setter run as ONE batch: the same scene is drawn, one receipt per batch.
#[test]
fn a_scene_sent_as_batches_is_drawn_as_the_one_made_by_creates() {
    let (mut seat, mut b) = rig("r-flat-batch");
    seat.write_batch("b1", &[("render::Camera:c", "mode", json!("flat")), ("render::Camera:c", "near", json!(0)), ("render::Camera:c", "far", json!(10)), ("render::Camera:c", "tx", json!(100)), ("render::Camera:c", "ty", json!(50)), ("render::Camera:c", "zoom", json!(1))]);
    seat.write_batch("b2", &[("render::Node:r", "parent", J::Null), ("render::Node:r", "pos", json!([0, 0, 0]))]);
    seat.write_batch("b3", &[("render::Node:q", "parent", json!("render::Node:r")), ("render::Node:q", "kind", json!("quad")), ("render::Node:q", "pos", json!([100, 50, 1])), ("render::Node:q", "size", json!([40, 20, 0])), ("render::Node:q", "colour", json!("#ff0000"))]);
    seat.write_batch("b4", &[("render::Surface:s", "width", json!(200)), ("render::Surface:s", "height", json!(100)), ("render::Surface:s", "background", json!("#000000")), ("render::Surface:s", "camera", json!("render::Camera:c")), ("render::Surface:s", "root", json!("render::Node:r")), ("render::Surface:s", "output", json!("png"))]);
    turns(&mut seat, &mut b);
    for w in ["b1", "b2", "b3", "b4"] { assert_eq!(seat.receipts(w), vec![None], "{w}"); }
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("ok")));
    let f = frame(&seat, "s");
    assert!(near(px(&f, 100, 50), [255, 0, 0]) && near(px(&f, 10, 10), [0, 0, 0]));
}

#[test]
fn a_batch_with_a_bad_value_is_one_refusal() {
    let (mut seat, mut b) = rig("r-batch-bad");
    seat.write_batch("b1", &[("render::Surface:z", "width", json!(10)), ("render::Surface:z", "height", json!("tall"))]);
    turns(&mut seat, &mut b);
    let r = seat.receipts("b1");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
}

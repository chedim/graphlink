//! The window output (docs/graphlink-render.md): the frame is handed to a `Presenter` (here a fake that records and replays a scripted pointer), the pointer is reported as `Pointer:<s>` and written into `Pick:<s>.at`, closing is a write.
mod common;
use common::*;
use graphlink_render::bridge::Bridge;
use graphlink_render::window::{Pointer, Presenter};
use serde_json::{json, Value as J};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct State { opened: Vec<(String, String, usize, usize)>, shown: Vec<(usize, usize, Vec<u8>)>, polls: usize, pointer: Pointer, open: bool, closed_calls: usize }
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<State>>);
impl Presenter for Fake {
    fn open(&mut self, key: &str, title: &str, w: usize, h: usize) -> Result<(), String> { let mut s = self.0.borrow_mut(); s.opened.push((key.into(), title.into(), w, h)); s.open = true; Ok(()) }
    fn present(&mut self, _: &str, w: usize, h: usize, rgba: &[u8]) { self.0.borrow_mut().shown.push((w, h, rgba.to_vec())); }
    fn pointer(&mut self, _: &str) -> Pointer { let mut s = self.0.borrow_mut(); s.polls += 1; s.pointer }
    fn is_open(&self, _: &str) -> bool { self.0.borrow().open }
    fn close(&mut self, _: &str) { let mut s = self.0.borrow_mut(); s.open = false; s.closed_calls += 1; }
}

fn rig(tag: &str) -> (FakeSeat, Bridge, Fake) {
    let mut seat = FakeSeat::start(tag);
    let fake = Fake::default();
    let mut b = Bridge::new(seat.peer(), NS).with_presenter(Box::new(fake.clone()));
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b, fake)
}
fn turns(seat: &mut FakeSeat, b: &mut Bridge) { for _ in 0..30 { b.tick().unwrap(); seat.pump(); } }
fn make(seat: &mut FakeSeat, wid: &str, id: &str, props: J) { seat.write(wid, &format!("render::{id}"), "", json!({"props": props})); }

/// the 200x100 scene of the frame tests: a green box 2 units wide at the origin, seen from +z; its front face is at the middle of the surface
fn scene(seat: &mut FakeSeat, output: J) {
    make(seat, "w1", "Camera:c", json!({"mode": "persp", "yaw": 0, "pitch": 0, "dist": 10, "fov": 0.5, "tx": 0, "ty": 0, "tz": 0, "near": 0.1, "far": 100}));
    make(seat, "w2", "Node:r", json!({"pos": [0, 0, 0]}));
    make(seat, "w3", "Node:b", json!({"parent": "render::Node:r", "kind": "box", "pos": [0, 0, 0], "size": [2, 2, 2], "colour": "#00c800"}));
    make(seat, "w4", "Surface:s", json!({"width": 200, "height": 100, "background": "#101010", "camera": "render::Camera:c", "root": "render::Node:r", "output": output, "title": "scene"}));
}

#[test]
fn the_frame_is_shown_in_a_window_of_the_surfaces_size_and_no_png_is_published() {
    let (mut seat, mut b, fake) = rig("w-show");
    scene(&mut seat, json!("window"));
    turns(&mut seat, &mut b);
    let s = fake.0.borrow();
    assert_eq!(s.opened, vec![("s".to_string(), "scene".to_string(), 200, 100)], "opened once, with the title and the size");
    let (w, h, rgba) = s.shown.last().expect("a frame was shown").clone();
    assert_eq!((w, h), (200, 100));
    let i = (50 * 200 + 100) * 4;
    assert!((rgba[i + 1] as i32 - 139).abs() <= 1 && rgba[i] == 0 && rgba[i + 3] == 255, "the box's front face at the middle: {:?}", &rgba[i..i + 4]);
    assert_eq!(seat.cell("render::Frame:s", "png"), None, "a window is not a png");
    assert_eq!(seat.cell("render::Surface:s", "closed"), Some(json!(false)));
    assert!(seat.cell("render::Pointer:s", "seq").is_some());
}

#[test]
fn the_pointer_is_reported_and_picks_through_the_existing_pick() {
    let (mut seat, mut b, fake) = rig("w-ptr");
    scene(&mut seat, json!("window"));
    make(&mut seat, "p1", "Pick:s", json!({}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pointer:s", "x"), Some(J::Null), "outside the window");
    fake.0.borrow_mut().pointer = Pointer { x: Some(100.0), y: Some(50.0), down: true, wheel: 3.0 };
    turns(&mut seat, &mut b);
    for (p, v) in [("x", json!(100.0)), ("y", json!(50.0)), ("down", json!(true)), ("wheel", json!(3.0))] { assert_eq!(seat.cell("render::Pointer:s", p), Some(v), "{p}"); }
    let seq = seat.cell("render::Pointer:s", "seq").unwrap();
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(json!("render::Node:b")), "the pointer's pixel is the pick's");
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pointer:s", "seq"), Some(seq.clone()), "nothing changed: no new event");
    fake.0.borrow_mut().pointer = Pointer { x: Some(5.0), y: Some(5.0), down: false, wheel: 3.0 };
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Pick:s", "hit"), Some(J::Null));
    assert_eq!(seat.cell("render::Pick:s", "at"), Some(json!([5.0, 5.0])));
    assert_ne!(seat.cell("render::Pointer:s", "seq"), Some(seq));
}

#[test]
fn closing_the_window_is_a_write_and_the_peer_goes_on() {
    let (mut seat, mut b, fake) = rig("w-close");
    scene(&mut seat, json!("window"));
    turns(&mut seat, &mut b);
    fake.0.borrow_mut().open = false;   // the person closes it
    let polls = fake.0.borrow().polls;
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "closed"), Some(json!(true)));
    assert_eq!(seat.cell("render::Pointer:s", "seq"), None, "no pointer without a window");
    let shown = fake.0.borrow().shown.len();
    seat.write("w9", "render::Node:b", "colour", json!("#0000ff"));
    turns(&mut seat, &mut b);
    assert_eq!((fake.0.borrow().shown.len(), fake.0.borrow().opened.len()), (shown, 1), "it is not opened again by itself");
    assert!(fake.0.borrow().polls <= polls + 1, "and not polled");
    seat.write("w10", "render::Surface:s", "output", json!("window"));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "closed"), Some(json!(false)), "writing output again opens it");
    assert_eq!(fake.0.borrow().opened.len(), 2);
}

#[test]
fn nothing_of_the_toolkit_runs_without_a_window_output() {
    let (mut seat, mut b, fake) = rig("w-none");
    scene(&mut seat, json!("png"));
    turns(&mut seat, &mut b);
    {
        let s = fake.0.borrow();
        assert_eq!((s.opened.len(), s.shown.len(), s.polls), (0, 0, 0));
    }
    seat.write("w5", "render::Surface:s", "output", json!("window"));
    turns(&mut seat, &mut b);
    assert_eq!(fake.0.borrow().opened.len(), 1);
    seat.write("w6", "render::Surface:s", "output", J::Null);
    turns(&mut seat, &mut b);
    let s = fake.0.borrow();
    assert!(!s.open && s.closed_calls == 1, "the window is closed when the output is taken away");
}

#[test]
fn without_a_presenter_a_window_output_says_so() {
    let mut seat = FakeSeat::start("w-nop");
    let mut b = Bridge::new(seat.peer(), NS);
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    scene(&mut seat, json!("window"));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("render::Surface:s", "status"), Some(json!("no window is available in this build")));
    assert_eq!(seat.cell("render::Surface:s", "closed"), Some(json!(true)));
}

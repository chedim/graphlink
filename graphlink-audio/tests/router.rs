//! The router's entities and routes against a fake sound server (the `Sound` trait): devices mirrored, virtual speakers and microphones made and unmade, routes loaded as loopbacks.
mod common;
use common::*;
use graphlink_audio::bridge::Bridge;
use graphlink_audio::sound::{Dev, Kind, Sound};
use serde_json::{json, Value as J};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// What the fake server holds; the test keeps a handle on it to change the world as the real one would.
#[derive(Default)]
struct World { devs: Vec<Dev>, modules: BTreeMap<u32, (String, Vec<String>)>, next: u32, dirty: bool, fail: Option<String>, ended: bool, prefix: String }
#[derive(Clone, Default)]
struct Fake(Rc<RefCell<World>>);

fn dev(name: &str, kind: Kind) -> Dev { Dev { name: name.into(), kind, description: format!("{name} desc"), state: "idle".into(), volume: Some(100.0), muted: false, monitor_of: None, owner_module: None } }
fn arg(args: &[String], key: &str) -> Option<String> { args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(String::from)) }

impl Sound for Fake {
    fn devices(&mut self) -> Result<Vec<Dev>, String> { Ok(self.0.borrow().devs.clone()) }
    fn modules(&mut self) -> Result<Vec<u32>, String> { Ok(self.0.borrow().modules.keys().copied().collect()) }
    fn load(&mut self, module: &str, args: &[String]) -> Result<u32, String> {
        let mut w = self.0.borrow_mut();
        if let Some(f) = &w.fail { return Err(f.clone()); }
        w.next += 1;
        let n = w.next;
        if let Some(s) = arg(args, "sink_name") {
            let mut d = dev(&s, Kind::Sink);
            d.owner_module = Some(n);
            w.devs.push(d);
            let mut m = dev(&format!("{s}.monitor"), Kind::Source);
            m.monitor_of = Some(s);
            m.owner_module = Some(n);
            w.devs.push(m);
        }
        if let Some(s) = arg(args, "source_name") {
            let mut d = dev(&format!("{}{s}", w.prefix), Kind::Source);
            d.owner_module = Some(n);
            w.devs.push(d);
        }
        w.modules.insert(n, (module.into(), args.to_vec()));
        w.dirty = true;
        Ok(n)
    }
    fn unload(&mut self, idx: u32) -> Result<(), String> {
        let mut w = self.0.borrow_mut();
        let _ = w.modules.remove(&idx).ok_or("no such module")?;
        w.devs.retain(|d| d.owner_module != Some(idx));
        w.dirty = true;
        Ok(())
    }
    fn marked(&mut self, marker: &str) -> Result<Vec<u32>, String> {
        Ok(self.0.borrow().modules.iter().filter(|(_, (_, a))| a.iter().any(|x| x.contains(marker))).map(|(i, _)| *i).collect())
    }
    fn changed(&mut self) -> Result<bool, String> {
        let mut w = self.0.borrow_mut();
        if w.ended { return Err("the sound server went away".into()); }
        Ok(std::mem::take(&mut w.dirty))
    }
}
impl Fake {
    /// a module an earlier run of the peer left in the server
    fn preload(&self, module: &str, args: &[&str]) -> u32 { let mut w = self.0.borrow_mut(); w.next += 1; let n = w.next; w.modules.insert(n, (module.into(), args.iter().map(|a| a.to_string()).collect())); n }
    fn module_there(&self, n: u32) -> bool { self.0.borrow().modules.contains_key(&n) }
    fn modules_named(&self, m: &str) -> Vec<Vec<String>> { self.0.borrow().modules.values().filter(|(n, _)| n == m).map(|(_, a)| a.clone()).collect() }
    fn add(&self, d: Dev) { let mut w = self.0.borrow_mut(); w.devs.push(d); w.dirty = true; }
    fn remove(&self, name: &str) { let mut w = self.0.borrow_mut(); w.devs.retain(|d| d.name != name); w.dirty = true; }
}

fn rig(tag: &str) -> (FakeSeat, Bridge, Fake) {
    let fake = Fake::default();
    fake.0.borrow_mut().devs = vec![dev("mic0", Kind::Source), dev("spk0", Kind::Sink)];
    let mut seat = FakeSeat::start(tag);
    let mut b = Bridge::new(seat.peer(), NS, Box::new(fake.clone())).unwrap();
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b, fake)
}
fn turns(seat: &mut FakeSeat, b: &mut Bridge) { for _ in 0..30 { b.tick().unwrap(); seat.pump(); } }
fn refused_w(seat: &FakeSeat, w: &str) -> bool { seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w)) }

#[test]
fn the_devices_of_the_server_are_entities_and_follow_it() {
    let (mut seat, mut b, fake) = rig("au-dev");
    assert_eq!(seat.cell("audio::Device:mic0", "kind"), Some(json!("source")));
    assert_eq!(seat.cell("audio::Device:mic0", "description"), Some(json!("mic0 desc")));
    assert_eq!(seat.cell("audio::Device:spk0", "kind"), Some(json!("sink")));
    assert_eq!(seat.cell("audio::Device:spk0", "muted"), Some(json!(false)));
    assert_eq!(seat.cell("audio::Device:spk0", "volume"), Some(json!(100.0)));
    assert_eq!(seat.cell("audio::Device:spk0", "monitor_of"), Some(J::Null));
    let mut m = dev("spk0.monitor", Kind::Source);
    m.monitor_of = Some("spk0".into());
    fake.add(m);
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Device:spk0.monitor", "monitor_of"), Some(json!("spk0")));
    fake.remove("mic0");
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Device:mic0", "kind"), None, "a device that left the server leaves the graph");
    seat.write("w1", "audio::Device:spk0", "muted", json!(true));
    turns(&mut seat, &mut b);
    assert!(refused_w(&seat, "w1"), "a Device is a mirror");
}

#[test]
fn a_virtual_speaker_is_a_null_sink_and_its_monitor_is_what_a_listener_records() {
    let (mut seat, mut b, fake) = rig("au-spk");
    seat.write("w1", "audio::Virtual:meet-spk", "", json!({"cls": "Virtual", "props": {"kind": "speaker", "description": "Meet speaker"}}));
    turns(&mut seat, &mut b);
    let loaded = fake.modules_named("module-null-sink");
    assert_eq!(loaded.len(), 1);
    assert!(loaded[0].contains(&"sink_name=meet-spk".to_string()), "{loaded:?}");
    assert!(loaded[0].iter().any(|a| a.contains("device.description=") && a.contains("Meet speaker")), "{loaded:?}");
    assert_eq!(seat.cell("audio::Virtual:meet-spk", "active"), Some(json!(true)));
    assert_eq!(seat.cell("audio::Virtual:meet-spk", "error"), Some(J::Null));
    assert_eq!(seat.cell("audio::Virtual:meet-spk", "sink"), Some(json!("meet-spk")));
    assert_eq!(seat.cell("audio::Virtual:meet-spk", "source"), Some(json!("meet-spk.monitor")));
    assert_eq!(seat.cell("audio::Device:meet-spk", "kind"), Some(json!("sink")), "it is a device, as Chrome sees it");
    seat.write("w2", "audio::Virtual:meet-spk", "", J::Null);
    turns(&mut seat, &mut b);
    assert!(fake.0.borrow().modules.is_empty(), "deleting unloads it");
    assert_eq!(seat.cell("audio::Virtual:meet-spk", "active"), None);
    assert_eq!(seat.cell("audio::Device:meet-spk", "kind"), None);
}

#[test]
fn a_virtual_microphone_is_a_source_fed_by_a_sink_and_both_go_with_it() {
    let (mut seat, mut b, fake) = rig("au-mic");
    seat.write("w1", "audio::Virtual:meet-mic", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    turns(&mut seat, &mut b);
    assert_eq!(fake.0.borrow().modules.len(), 2);
    let src = fake.modules_named("module-virtual-source");
    assert!(src[0].contains(&"source_name=meet-mic".to_string()) && src[0].contains(&"master=meet-mic-feed.monitor".to_string()), "{src:?}");
    assert_eq!(seat.cell("audio::Virtual:meet-mic", "sink"), Some(json!("meet-mic-feed")));
    assert_eq!(seat.cell("audio::Virtual:meet-mic", "source"), Some(json!("meet-mic")));
    assert_eq!(seat.cell("audio::Virtual:meet-mic", "kind"), Some(json!("microphone")));
    assert_eq!(seat.cell("audio::Virtual:meet-mic", "description"), Some(json!("meet-mic")), "the description defaults to the name");
    seat.write("w2", "audio::Virtual:meet-mic", "", J::Null);
    turns(&mut seat, &mut b);
    assert!(fake.0.borrow().modules.is_empty());
}

#[test]
fn a_virtual_that_cannot_be_made_says_why_and_leaves_nothing_loaded() {
    let (mut seat, mut b, fake) = rig("au-fail");
    fake.0.borrow_mut().fail = Some("Failure: Module initialization failed".into());
    seat.write("w1", "audio::Virtual:x", "", json!({"cls": "Virtual", "props": {}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Virtual:x", "active"), Some(json!(false)));
    assert!(seat.cell("audio::Virtual:x", "error").unwrap().as_str().unwrap().contains("Module initialization failed"));
    assert!(fake.0.borrow().modules.is_empty());
}

#[test]
fn names_and_kinds_are_checked_and_a_made_virtual_is_not_writable() {
    let (mut seat, mut b, fake) = rig("au-bad");
    seat.write("w1", "audio::Virtual:has space", "", json!({"cls": "Virtual", "props": {}}));
    seat.write("w2", "audio::Virtual:ok", "", json!({"cls": "Virtual", "props": {"kind": "headset"}}));
    seat.write("w3", "audio::Virtual:q", "", json!({"cls": "Virtual", "props": {"description": "say \"hi\""}}));
    seat.write("w4", "audio::Other:x", "", json!({"cls": "Other", "props": {}}));
    turns(&mut seat, &mut b);
    for w in ["w1", "w2", "w3", "w4"] { assert!(refused_w(&seat, w), "{w} is refused"); }
    assert!(fake.0.borrow().modules.is_empty());
    seat.write("w5", "audio::Virtual:ok", "", json!({"cls": "Virtual", "props": {}}));
    turns(&mut seat, &mut b);
    seat.write("w6", "audio::Virtual:ok", "kind", json!("microphone"));
    turns(&mut seat, &mut b);
    assert!(refused_w(&seat, "w6"), "delete it and make another");
}

#[test]
fn a_route_is_a_loopback_from_a_source_to_a_sink_until_it_is_deleted() {
    let (mut seat, mut b, fake) = rig("au-route");
    seat.write("w1", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "mic0", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    let l = fake.modules_named("module-loopback");
    assert_eq!(l.len(), 1);
    assert!(l[0].contains(&"source=mic0".to_string()) && l[0].contains(&"sink=spk0".to_string()), "{l:?}");
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)));
    assert_eq!(seat.cell("audio::Route:r", "from"), Some(json!("mic0")));
    seat.write("w2", "audio::Route:r", "", J::Null);
    turns(&mut seat, &mut b);
    assert!(fake.0.borrow().modules.is_empty());
    assert_eq!(seat.cell("audio::Route:r", "active"), None);
}

#[test]
fn a_route_written_prop_by_prop_is_made_once_and_a_later_write_replaces_it() {
    let (mut seat, mut b, fake) = rig("au-draft");
    fake.add(dev("spk1", Kind::Sink));
    seat.write("w1", "audio::Route:r", "from", json!("mic0"));
    seat.write("w2", "audio::Route:r", "to", json!("spk0"));
    turns(&mut seat, &mut b);
    assert_eq!(fake.modules_named("module-loopback").len(), 1, "one loopback, made after the last write");
    seat.write("w3", "audio::Route:r", "to", json!("spk1"));
    turns(&mut seat, &mut b);
    let l = fake.modules_named("module-loopback");
    assert_eq!(l.len(), 1, "the loopback is replaced, not added");
    assert!(l[0].contains(&"sink=spk1".to_string()));
    assert_eq!(seat.cell("audio::Route:r", "to"), Some(json!("spk1")));
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)));
}

#[test]
fn a_route_to_a_device_that_is_not_there_waits_for_it_without_a_clock() {
    let (mut seat, mut b, fake) = rig("au-wait");
    seat.write("w1", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "mic0", "to": "later"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(false)));
    assert!(seat.cell("audio::Route:r", "error").unwrap().as_str().unwrap().contains("later"));
    assert!(fake.modules_named("module-loopback").is_empty());
    fake.add(dev("later", Kind::Sink));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)), "the device appeared");
    assert_eq!(seat.cell("audio::Route:r", "error"), Some(J::Null));
}

#[test]
fn a_route_needs_a_source_to_play_from_and_a_sink_to_play_to() {
    let (mut seat, mut b, fake) = rig("au-kind");
    seat.write("w1", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "spk0", "to": "mic0"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(false)));
    assert!(seat.cell("audio::Route:r", "error").unwrap().as_str().unwrap().contains("spk0"));
    assert!(fake.modules_named("module-loopback").is_empty());
}

#[test]
fn a_route_whose_loopback_the_server_dropped_is_not_active_and_comes_back_with_its_device() {
    let (mut seat, mut b, fake) = rig("au-gone");
    seat.write("w1", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "mic0", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    let idx = *fake.0.borrow().modules.keys().next().unwrap();
    fake.0.borrow_mut().modules.remove(&idx);
    fake.0.borrow_mut().dirty = true;
    fake.remove("spk0");
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(false)));
    fake.add(dev("spk0", Kind::Sink));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)));
    assert_eq!(fake.modules_named("module-loopback").len(), 1);
}

#[test]
fn a_graceful_end_unloads_what_the_peer_loaded() {
    let (mut seat, mut b, fake) = rig("au-end");
    seat.write("w1", "audio::Virtual:v", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    seat.write("w2", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "v", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    assert_eq!(fake.0.borrow().modules.len(), 3);
    b.shutdown();
    assert!(fake.0.borrow().modules.is_empty());
}

#[test]
fn a_server_that_goes_away_ends_the_turn_with_a_reason() {
    let (_seat, mut b, fake) = rig("au-away");
    fake.0.borrow_mut().ended = true;
    let e = b.tick().unwrap_err();
    assert!(e.contains("went away"), "{e}");
}

#[test]
fn the_peer_writes_its_own_doc_and_help_on_its_about_entity() {
    let (seat, _b, _f) = rig("au-about");
    let doc = seat.cell("audio::About:main", "doc").expect("doc");
    assert!(doc.as_str().map_or(false, |x| !x.is_empty() && x.len() < 200), "{doc}");
    let t = seat.cell("audio::About:main", "text").expect("text");
    for want in ["audio::Device:", "audio::Virtual:", "audio::Route:", "from", "to", "sink", "source", "PULSE_SOURCE", "PULSE_SINK"] { assert!(t.as_str().unwrap().contains(want), "the help names {want:?}"); }
}

#[test]
fn a_route_sent_as_one_batch_is_made_once_with_one_receipt_and_a_refused_one_makes_none() {
    let (mut seat, mut b, fake) = rig("au-batch");
    seat.write_batch("b1", &[("audio::Route:r", "from", json!("mic0")), ("audio::Route:r", "to", json!("spk0"))]);
    turns(&mut seat, &mut b);
    assert_eq!(seat.receipts("b1"), vec![None]);
    assert_eq!(fake.modules_named("module-loopback").len(), 1, "one loopback");
    seat.write_batch("b2", &[("audio::Route:q", "from", json!("mic0")), ("audio::Route:q", "to", json!("spk0")), ("audio::Nothing:x", "a", json!(1))]);
    turns(&mut seat, &mut b);
    let r = seat.receipts("b2");
    assert!(r.len() == 1 && r[0].is_some(), "one receipt, refused: {r:?}");
    assert_eq!(fake.modules_named("module-loopback").len(), 1, "the refused batch made no second loopback");
}

/// a server that names a virtual source with a prefix, as PipeWire's pulse layer does
fn prefixed(tag: &str) -> (FakeSeat, Bridge, Fake) {
    let fake = Fake::default();
    fake.0.borrow_mut().prefix = "output.".into();
    fake.0.borrow_mut().devs = vec![dev("mic0", Kind::Source), dev("spk0", Kind::Sink)];
    let mut seat = FakeSeat::start(tag);
    let mut b = Bridge::new(seat.peer(), NS, Box::new(fake.clone())).unwrap();
    for _ in 0..30 { b.tick().unwrap(); seat.pump(); }
    (seat, b, fake)
}

#[test]
fn a_microphone_publishes_the_source_name_the_server_really_gave_and_a_route_from_the_plain_name_resolves() {
    let (mut seat, mut b, fake) = prefixed("au-prefix");
    seat.write("w1", "audio::Virtual:memo-voice", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    seat.write("w2", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "memo-voice", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Virtual:memo-voice", "source"), Some(json!("output.memo-voice")));
    assert_eq!(seat.cell("audio::Virtual:memo-voice", "sink"), Some(json!("memo-voice-feed")));
    assert_eq!(seat.cell("audio::Virtual:memo-voice", "active"), Some(json!(true)));
    assert_eq!(seat.cell("audio::Device:output.memo-voice", "kind"), Some(json!("source")));
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)), "{:?}", seat.cell("audio::Route:r", "error"));
    assert!(fake.modules_named("module-loopback")[0].contains(&"source=output.memo-voice".to_string()), "the loopback uses the real name");
    seat.write("w3", "audio::Route:s", "", json!({"cls": "Route", "props": {"from": "output.memo-voice", "to": "memo-voice-feed"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:s", "active"), Some(json!(true)), "the published name works too: {:?}", seat.cell("audio::Route:s", "error"));
}

#[test]
fn a_route_to_the_plain_name_of_a_speaker_and_the_monitor_resolve_when_the_server_keeps_the_names() {
    let (mut seat, mut b, _fake) = rig("au-exact");
    seat.write("w1", "audio::Virtual:out", "", json!({"cls": "Virtual", "props": {"kind": "speaker"}}));
    seat.write("w2", "audio::Virtual:mv", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    seat.write("w3", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "out.monitor", "to": "mv-feed"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Virtual:out", "sink"), Some(json!("out")));
    assert_eq!(seat.cell("audio::Virtual:out", "source"), Some(json!("out.monitor")));
    assert_eq!(seat.cell("audio::Virtual:mv", "source"), Some(json!("mv")));
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)), "{:?}", seat.cell("audio::Route:r", "error"));
}

#[test]
fn a_virtual_claims_no_name_while_the_server_has_no_such_device() {
    let (mut seat, mut b, fake) = prefixed("au-noname");
    fake.0.borrow_mut().prefix = "output.".into();
    seat.write("w1", "audio::Virtual:late", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    seat.write("w2", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "late", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Route:r", "active"), Some(json!(true)));
    fake.remove("output.late");
    turns(&mut seat, &mut b);
    assert_eq!(seat.cell("audio::Virtual:late", "source"), Some(J::Null), "the device is gone from the server: no name is claimed");
    assert_eq!(seat.cell("audio::Virtual:late", "active"), Some(json!(false)));
}

#[test]
fn a_start_unloads_the_modules_an_earlier_run_left_and_only_those() {
    let fake = Fake::default();
    let mark = graphlink_audio::bridge::marker(NS);
    let a = fake.preload("module-null-sink", &["sink_name=old", &format!("sink_properties=\"{mark}\"")]);
    let b2 = fake.preload("module-loopback", &["source=x", "sink=y", &format!("sink_input_properties=\"{mark}\"")]);
    let other = fake.preload("module-null-sink", &["sink_name=someone-elses"]);
    let foreign = fake.preload("module-null-sink", &["sink_name=f", "sink_properties=graphlink.audio=other"]);
    let seat = FakeSeat::start("au-adopt");
    let _b = Bridge::new(seat.peer(), NS, Box::new(fake.clone())).unwrap();
    assert!(!fake.module_there(a) && !fake.module_there(b2), "the leftovers carrying the marker are unloaded");
    assert!(fake.module_there(other) && fake.module_there(foreign), "a module without this marker is not touched");
}

#[test]
fn what_the_peer_loads_carries_the_marker() {
    let (mut seat, mut b, fake) = rig("au-marker");
    seat.write("w1", "audio::Virtual:m", "", json!({"cls": "Virtual", "props": {"kind": "microphone"}}));
    seat.write("w2", "audio::Route:r", "", json!({"cls": "Route", "props": {"from": "mic0", "to": "spk0"}}));
    turns(&mut seat, &mut b);
    let mark = graphlink_audio::bridge::marker(NS);
    for m in ["module-null-sink", "module-virtual-source", "module-loopback"] {
        assert!(fake.modules_named(m).iter().all(|a| a.iter().any(|x| x.contains(&mark))), "{m} carries {mark}");
        assert!(!fake.modules_named(m).is_empty());
    }
}

//! The dish (README of ~/projects/petri, in cliffhanger text): objects are dicts, funclets are patterns + lines, an arriving object is taken by ONE matching funclet chosen by its number of copies.
use graphlink_petri::{Dish, Funclet, Pattern};
use serde_json::{json, Value as J};

fn obj(v: J) -> serde_json::Map<String, J> { v.as_object().unwrap().clone() }
fn pat(name: &str, fields: &[&str]) -> Pattern { Pattern { name: name.into(), fields: fields.iter().map(|s| s.to_string()).collect() } }
fn seating(copies: u64) -> Funclet {
    // user(inQueue), seat(isFree): the user gets the seat's id, and both flags are consumed
    Funclet::new("seating", vec![pat("user", &["inQueue"]), pat("seat", &["isFree"])], &["user.seat = seat.id", "unset user.inQueue", "unset seat.isFree"], copies)
}

#[test]
fn an_object_waits_until_its_partner_arrives_then_the_funclet_runs() {
    let mut d = Dish::new(1);
    d.add_funclet(seating(1));
    d.add_object("u1", obj(json!({"inQueue": true})));
    assert!(d.step().is_empty(), "no seat yet: nothing runs");
    d.add_object("s1", obj(json!({"isFree": true})));
    let ran = d.step();
    assert_eq!(ran.len(), 1);
    assert_eq!(d.object("u1").unwrap()["seat"], json!("s1"), "the link: a field holding the other object's id");
    assert!(d.object("u1").unwrap().get("inQueue").is_none(), "the flag is consumed");
    assert!(d.object("s1").is_none(), "an object with nothing left but its id is gone (all its data was consumed)");
}

#[test]
fn a_funclet_that_ran_loses_a_copy_and_leaves_at_zero_unless_it_returns_itself() {
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("once", vec![pat("a", &["x"])], &["a.y = 1"], 1));
    d.add_funclet(Funclet::new("forever", vec![pat("a", &["z"])], &["a.w = 1", "this"], 1));
    d.add_object("o1", obj(json!({"x": 1})));
    d.add_object("o2", obj(json!({"z": 1})));
    d.step();
    d.add_object("o3", obj(json!({"x": 1})));
    d.add_object("o4", obj(json!({"z": 1})));
    d.step();
    assert_eq!(d.funclet("once"), None, "one copy, used: gone");
    assert_eq!(d.funclet("forever").unwrap().copies, 1, "`this` keeps its copy");
    assert!(d.object("o3").unwrap().get("y").is_none(), "no copy left to take o3");
    assert_eq!(d.object("o4").unwrap()["w"], json!(1));
}

#[test]
fn competing_funclets_take_an_object_in_proportion_to_their_copies_and_a_seed_replays_it() {
    let run = |seed: u64| -> Vec<String> {
        let mut d = Dish::new(seed);
        d.add_funclet(Funclet::new("rare", vec![pat("a", &["x"])], &["a.by = 'rare'", "this"], 1));
        d.add_funclet(Funclet::new("common", vec![pat("a", &["x"])], &["a.by = 'common'", "this"], 9));
        (0..600).map(|i| {
            let id = format!("o{i}");
            d.add_object(&id, obj(json!({"x": 1})));
            d.step();
            d.object(&id).unwrap()["by"].as_str().unwrap().to_string()
        }).collect()
    };
    let a = run(7);
    let rare = a.iter().filter(|s| *s == "rare").count();
    assert!((30..=95).contains(&rare), "1 copy against 9: about a tenth of 600, got {rare}");
    assert_eq!(a, run(7), "the same seed and the same arrivals pick the same funclets");
    assert_ne!(a, run(8), "another seed picks differently");
}

#[test]
fn every_pick_is_logged_with_its_candidates_and_its_draw() {
    let mut d = Dish::new(3);
    d.add_funclet(Funclet::new("p", vec![pat("a", &["x"])], &["a.y = 1"], 2));
    d.add_funclet(Funclet::new("q", vec![pat("a", &["x"])], &["a.y = 2"], 6));
    d.add_object("o1", obj(json!({"x": 1})));
    d.step();
    let p = &d.picks()[0];
    assert_eq!(p.object, "o1");
    assert_eq!(p.candidates, vec![("p".to_string(), 2), ("q".to_string(), 6)]);
    assert!((0.0..1.0).contains(&p.draw));
    assert!(["p", "q"].contains(&p.chosen.as_str()));
}

#[test]
fn a_guard_and_values_are_cliffhanger_expressions_over_the_bound_objects() {
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("big", vec![pat("a", &["n"])], &["a.size = 'big'"], 1).with_guard("a['n'] > 10"));
    d.add_funclet(Funclet::new("double", vec![pat("a", &["m"])], &["a.m2 = a['m'] * 2"], 1));
    d.add_object("o1", obj(json!({"n": 3})));
    d.add_object("o2", obj(json!({"n": 30})));
    d.add_object("o3", obj(json!({"m": 21})));
    d.step();
    assert!(d.object("o1").unwrap().get("size").is_none(), "the guard failed: o1 is left alone");
    assert_eq!(d.object("o2").unwrap()["size"], json!("big"));
    assert_eq!(d.object("o3").unwrap()["m2"], json!(42));
}

#[test]
fn a_funclet_can_make_an_object_and_delete_one() {
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("spawn", vec![pat("c", &["go"])], &["new {'kind': 'seat', 'isFree': True}", "delete c"], 1));
    d.add_object("c1", obj(json!({"go": true})));
    d.step();
    assert!(d.object("c1").is_none(), "deleted");
    let seats: Vec<_> = d.objects().into_iter().filter(|(_, o)| o.get("kind") == Some(&json!("seat"))).collect();
    assert_eq!(seats.len(), 1);
    assert_eq!(seats[0].1["isFree"], json!(true));
}

#[test]
fn a_line_that_does_not_parse_is_refused_when_the_funclet_is_added_and_a_failing_one_is_reported_not_swallowed() {
    let mut d = Dish::new(1);
    let bad = d.try_add_funclet(Funclet::new("bad", vec![pat("a", &["x"])], &["a.y = = 1"], 1));
    assert!(bad.is_err(), "{bad:?}");
    let mut d = Dish::new(1);
    d.add_funclet(Funclet::new("boom", vec![pat("a", &["x"])], &["a.y = nothere['k']"], 1));
    d.add_object("o1", obj(json!({"x": 1})));
    let ran = d.step();
    assert!(ran[0].error.is_some(), "an error in the funclet's text comes back as the outcome's error: {ran:?}");
}

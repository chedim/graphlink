//! The acts of a Page: click, type, press, scroll. Each answers `ok` or a refusal on itself.
mod common;
use common::*;
use serde_json::json;

#[test]
fn a_click_on_a_link_follows_it() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("click", Some(c));
    r.open("a", &format!("{base}/one"));
    let id = r.element("Page:a", "link", "go to two").unwrap();
    r.act("a", "click", 1, json!({"element": id}));
    assert_eq!(r.cell("Page:a:click:1", "ok"), Some(json!(true)));
    r.until("page two", |r| r.cell("Page:a", "title") == Some(json!("Page Two")) && r.text_has("Page:a", "Second page"));
    assert_eq!(r.cell("Page:a", "final_url"), Some(json!(format!("{base}/two"))));
}

#[test]
fn typing_then_clicking_a_button_changes_the_page() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("type", Some(c));
    r.open("a", &format!("{base}/form"));
    let q = r.element("Page:a", "textbox", "your name").expect("the input, named by its placeholder");
    r.act("a", "type", 1, json!({"element": q, "text": "bob"}));
    assert_eq!(r.cell("Page:a:type:1", "ok"), Some(json!(true)));
    r.until("the value shows", |r| r.cell("Page:a", "elements").unwrap().as_array().unwrap().iter().any(|e| e["id"] == q && e["value"] == "bob"));
    let go = r.element("Page:a", "button", "Greet").unwrap();
    r.act("a", "click", 2, json!({"element": go, "wait_ms": 100}));
    r.until("the greeting", |r| r.text_has("Page:a", "hello bob"));
}

#[test]
fn a_key_is_pressed_in_the_focused_field() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("press", Some(c));
    r.open("a", &format!("{base}/form"));
    let q = r.element("Page:a", "textbox", "your name").unwrap();
    r.act("a", "type", 1, json!({"element": q, "text": "x"}));
    r.act("a", "press", 2, json!({"key": "Enter"}));
    assert_eq!(r.cell("Page:a:press:2", "ok"), Some(json!(true)));
    r.until("the key", |r| r.text_has("Page:a", "pressed Enter"));
}

#[test]
fn scrolling_to_the_bottom_moves_the_page() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("scroll", Some(c));
    r.open("a", &format!("{base}/tall"));
    r.act("a", "scroll", 1, json!({"to": "bottom"}));
    assert_eq!(r.cell("Page:a:scroll:1", "ok"), Some(json!(true)));
    r.until("scrolled far", |r| r.text_has("Page:a", "scrolled far"));
    r.act("a", "scroll", 2, json!({"to": "top"}));
    assert_eq!(r.cell("Page:a:scroll:2", "ok"), Some(json!(true)));
    let b = r.element("Page:a", "button", "at the bottom").unwrap();
    r.act("a", "scroll", 3, json!({"to": b}));
    assert_eq!(r.cell("Page:a:scroll:3", "ok"), Some(json!(true)));
}

#[test]
fn an_act_that_cannot_be_done_is_refused_in_words() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("refuse", Some(c));
    r.open("a", &format!("{base}/one"));
    r.act("a", "click", 1, json!({"element": 999}));
    assert_eq!(r.cell("Page:a:click:1", "ok"), Some(json!(false)));
    assert!(r.cell("Page:a:click:1", "result").unwrap().as_str().unwrap().contains("999"), "names the element");
    let link = r.element("Page:a", "link", "go to two").unwrap();
    r.act("a", "type", 2, json!({"element": link, "text": "x"}));
    assert_eq!(r.cell("Page:a:type:2", "ok"), Some(json!(false)), "a link is not a text field");
    r.act("a", "scroll", 3, json!({"to": 999}));
    assert_eq!(r.cell("Page:a:scroll:3", "ok"), Some(json!(false)));
    r.act("a", "click", 4, json!({}));
    assert_eq!(r.cell("Page:a:click:4", "ok"), Some(json!(false)), "no element named");
    r.act("nope", "click", 1, json!({"element": 1}));
    assert_eq!(r.cell("Page:nope:click:1", "ok"), Some(json!(false)), "no such page");
}

#[test]
fn stopping_closes_the_browser_and_the_tabs() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("stop", Some(c));
    r.open("a", &format!("{base}/one"));
    assert_eq!(r.b.tabs(), 1);
    r.b.shutdown();
    assert_eq!(r.b.tabs(), 0);
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`: one write per prop, no `{props}` create): an act is done once, after the last write.
#[test]
fn an_act_made_by_writing_its_props_one_by_one_is_done_once_after_the_last_write() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("act-props", Some(c));
    r.open("a", &format!("{base}/form"));
    let q = r.element("Page:a", "textbox", "your name").unwrap();
    r.seat.write("w1", "browser::Page:a:type:1", "element", json!(q));
    r.seat.write("w2", "browser::Page:a:type:1", "text", json!("bob"));
    r.until("the act answers", |r| r.cell("Page:a:type:1", "ok").is_some());
    assert_eq!(r.cell("Page:a:type:1", "ok"), Some(json!(true)));
    r.until("the value shows", |r| r.cell("Page:a", "elements").unwrap().as_array().unwrap().iter().any(|e| e["id"] == q && e["value"] == "bob"));
    let refused = |r: &Rig, w: &str| r.seat.events.iter().any(|e| matches!(e, graphlink_core::link::Event::Op(graphlink_core::frame::Op::Res { wid, refused: Some(_) }) if wid == w));
    assert!(!refused(&r, "w1") && !refused(&r, "w2"));
}

#[test]
fn an_act_written_prop_by_prop_on_a_page_that_is_not_there_says_so_on_itself() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("act-props-nopage", Some(c));
    r.seat.write("w1", "browser::Page:nope:click:1", "element", json!(1));
    r.until("the act answers", |r| r.cell("Page:nope:click:1", "ok").is_some());
    assert_eq!(r.cell("Page:nope:click:1", "ok"), Some(json!(false)));
}

#[test]
fn an_act_sent_as_one_batch_is_done_once_with_one_receipt() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("act-batch", Some(c));
    r.open("a", &format!("{base}/form"));
    let q = r.element("Page:a", "textbox", "your name").unwrap();
    r.seat.write_batch("b1", &[("browser::Page:a:type:1", "element", json!(q)), ("browser::Page:a:type:1", "text", json!("bob"))]);
    r.until("the act answers", |r| r.cell("Page:a:type:1", "ok").is_some());
    assert_eq!(r.cell("Page:a:type:1", "ok"), Some(json!(true)));
    assert_eq!(r.seat.receipts("b1"), vec![None]);
}

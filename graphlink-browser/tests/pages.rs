//! The Page entity: the seat writes `url`, the peer publishes the page and follows it. These tests drive a real Chrome (CHROME=<path>, else found); with none they say so and pass.
mod common;
use common::*;
use serde_json::json;

#[test]
fn a_page_is_opened_and_read_as_text_and_elements() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("open", Some(c));
    r.open("a", &format!("{base}/one"));
    assert_eq!(r.cell("Page:a", "title"), Some(json!("Page One")));
    assert_eq!(r.cell("Page:a", "final_url"), Some(json!(format!("{base}/one"))));
    assert!(r.text_has("Page:a", "First page\nHello reader."), "a line per block: {:?}", r.cell("Page:a", "text"));
    let id = r.element("Page:a", "link", "go to two").expect("the link is an element");
    let els = r.cell("Page:a", "elements").unwrap();
    let link = els.as_array().unwrap().iter().find(|e| e["id"] == id).unwrap();
    assert_eq!(link["href"], json!(format!("{base}/two")));
}

#[test]
fn hidden_words_are_not_the_page() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("hidden", Some(c));
    r.open("a", &format!("{base}/two"));
    assert!(r.text_has("Page:a", "Second page") && !r.text_has("Page:a", "hidden words"));
}

#[test]
fn without_a_browser_the_page_says_so() {
    let mut r = Rig::new("nochrome", Some("/nonexistent/chrome".into()));
    r.write("Page:a", json!({"url": "http://127.0.0.1:1/"}));
    r.until("an error", |r| r.cell("Page:a", "status") == Some(json!("error")));
    let e = r.cell("Page:a", "error").unwrap().as_str().unwrap().to_string();
    assert!(e.contains("/nonexistent/chrome"), "{e}");
}

#[test]
fn a_page_that_cannot_load_is_an_error() {
    let Some(c) = chrome() else { return };
    let mut r = Rig::new("neterr", Some(c));
    r.write("Page:a", json!({"url": "http://127.0.0.1:1/"}));
    r.until("an error", |r| r.cell("Page:a", "status") == Some(json!("error")));
    assert!(!r.cell("Page:a", "error").unwrap().as_str().unwrap().is_empty());
}

#[test]
fn a_script_that_changes_the_page_republishes_it() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("late", Some(c));
    r.open("a", &format!("{base}/late"));
    r.until("the late text", |r| r.text_has("Page:a", "late text arrived"));
    r.until("the late button", |r| r.element("Page:a", "button", "Late button").is_some());
}

#[test]
fn writing_url_again_navigates_the_same_tab() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("nav", Some(c));
    r.open("a", &format!("{base}/one"));
    r.seat.write("w2", "browser::Page:a", "url", json!(format!("{base}/two")));
    r.until("page two", |r| r.cell("Page:a", "title") == Some(json!("Page Two")) && r.cell("Page:a", "status") == Some(json!("ok")));
    assert_eq!(r.b.tabs(), 1);
}

#[test]
fn deleting_the_page_closes_its_tab() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("del", Some(c));
    r.open("a", &format!("{base}/one"));
    r.open("b", &format!("{base}/two"));
    assert_eq!(r.b.tabs(), 2);
    r.seat.write("d", "browser::Page:a", "", serde_json::Value::Null);
    r.until("one tab", |r| r.b.tabs() == 1);
}

/// The seat's door makes an entity by writing its props one by one (`entity_create`): a Page made by writing its `url` is the one a create makes.
#[test]
fn a_page_made_by_writing_its_url_is_opened_as_by_a_create() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("open-prop", Some(c));
    r.seat.write("w1", "browser::Page:a", "url", json!(format!("{base}/one")));
    r.until("the page is ok", |r| r.cell("Page:a", "status") == Some(json!("ok")));
    assert_eq!(r.cell("Page:a", "title"), Some(json!("Page One")));
}

#[test]
fn a_page_sent_as_one_batch_is_opened_once_with_one_receipt() {
    let Some(c) = chrome() else { return };
    let base = site::serve();
    let mut r = Rig::new("open-batch", Some(c));
    r.seat.write_batch("b1", &[("browser::Page:a", "url", json!(format!("{base}/one")))]);
    r.until("the page is ok", |r| r.cell("Page:a", "status") == Some(json!("ok")));
    r.seat.write_batch("b2", &[("browser::Page:bb", "url", json!(format!("{base}/one"))), ("browser::Nothing:x", "a", json!(1))]);
    for _ in 0..8 { r.tick(); }
    let rc = r.seat.receipts("b2");
    assert!(rc.len() == 1 && rc[0].is_some(), "one receipt, refused: {rc:?}");
    assert_eq!(r.cell("Page:bb", "status"), None, "the page the refused batch began is not opened");
}

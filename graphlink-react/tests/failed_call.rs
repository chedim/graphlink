//! A model call that FAILS must not post an empty reply (operator 2026-12-16: a "quick self-check" overflowed the model's context (34,703 of 32,768 tokens), the server answered HTTP 400, the peer logged it
//! and posted nothing, so the person saw a finished message with no text and no reason). The reply says what failed, in words; a call that simply said nothing stays empty.
use graphlink_react::handler::reply_text;

const CTX: &str = r#"{"error":{"code":400,"message":"request (34703 tokens) exceeds the available context size (32768 tokens), try increasing it","type":"exceed_context_size_error"}}"#;

#[test]
fn a_refused_call_with_no_text_is_answered_with_what_the_server_said() {
    let r = reply_text("", Some(400), CTX);
    assert!(r.contains("HTTP 400"), "{r}");
    assert!(r.contains("34703 tokens") && r.contains("32768 tokens"), "the server's own words reach the person: {r}");
    assert!(r.to_lowercase().starts_with("i could not answer"), "it says it is a failure, not an answer: {r}");
}

#[test]
fn a_reply_the_model_wrote_is_kept_as_it_is_whatever_the_status() {
    assert_eq!(reply_text("  hello  ", Some(200), ""), "hello");
    assert_eq!(reply_text("partial words", Some(500), "boom"), "partial words", "text that arrived before a failure is still the model's reply");
}

#[test]
fn a_call_that_succeeded_and_said_nothing_stays_empty() {
    assert_eq!(reply_text("", Some(200), ""), "");
    assert_eq!(reply_text("   \n", None, ""), "", "no status at all (a stream that ended) is not a refusal");
}

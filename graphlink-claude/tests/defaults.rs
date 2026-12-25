//! A peer started with only `--peer` takes every other flag from its defaults (docs table of the peer); a flag given beats its default.
use graphlink_claude::cli::parse;

fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }

#[test]
fn only_the_peer_name_is_needed() {
    let d = parse(&args(&["--peer", "p"])).unwrap();
    assert_eq!((d.numbers.slots, d.numbers.key_cap, d.numbers.val_cap, d.numbers.epoch, d.numbers.spins, d.numbers.depth, d.nap_ms), (2048, 128, 65536, 1, 1_000_000, 32, 500));
    assert_eq!(d.v2, None, "without the four numbers the link is version 1");
    assert_eq!((d.claude_bin.as_str(), d.model.as_str(), d.ns.as_str(), d.term_wait_ms), ("claude", "sonnet", "claude", 5000));
    assert_eq!(parse(&args(&["--peer", "p", "--slots", "7"])).unwrap().numbers.slots, 7, "a flag given beats the default");
    assert!(parse(&args(&["--peer", "p", "--slots", "many"])).is_err());
    assert!(parse(&args(&[])).is_err(), "the peer name has no default");
}

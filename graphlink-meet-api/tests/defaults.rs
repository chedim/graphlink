//! A peer started with its name and the owner's four numbers of v2 takes every other flag from its defaults; a flag given beats its default.
use graphlink_meet_api::cli::parse;

fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
const V2: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];
fn with(extra: &[&str]) -> Vec<String> { let mut v = args(&["--peer", "p"]); v.extend(args(&V2)); v.extend(args(extra)); v }

#[test]
fn only_the_peer_name_and_the_owners_numbers_are_needed() {
    let d = parse(&with(&[])).unwrap();
    assert_eq!((d.ns.as_str(), d.nap_ms), ("meetapi", 500));
    assert_eq!(parse(&with(&["--ns", "m", "--nap-ms", "7"])).unwrap().ns, "m");
    assert!(parse(&args(&["--peer", "p"])).unwrap_err().contains("--queue-bytes"));
    assert!(parse(&args(&V2)).is_err(), "the peer name has no default");
}

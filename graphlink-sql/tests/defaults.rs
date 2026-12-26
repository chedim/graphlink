//! A peer started with its name and the owner's four numbers of v2 takes every other flag from its defaults (docs table of the peer); a flag given beats its default.
use graphlink_sql::cli::parse;

fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
const V2: [&str; 8] = ["--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];
fn with(extra: &[&str]) -> Vec<String> { let mut v = args(&["--peer", "p"]); v.extend(args(&V2)); v.extend(args(extra)); v }

#[test]
fn only_the_peer_name_and_the_owners_numbers_are_needed() {
    let d = parse(&with(&[])).unwrap();
    assert_eq!(d.nap_ms, 500);
    assert_eq!(d.db, ":memory:", "no file named: a database that lives as long as the peer");
    assert_eq!(parse(&with(&["--nap-ms", "7"])).unwrap().nap_ms, 7, "a flag given beats the default");
    assert!(parse(&with(&["--nap-ms", "many"])).is_err());
    assert!(parse(&args(&["--peer", "p"])).unwrap_err().contains("--queue-bytes"), "the four numbers have no default: they are the owner's");
    assert!(parse(&args(&V2)).is_err(), "the peer name has no default");
}

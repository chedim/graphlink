//! The command line the example (and any program that serves a store) takes: every number is the owner's and has no default, and the program says which one is missing.
use graphlink_store_bridge::cli::parse;

fn args(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
const ALL: [&str; 14] = ["--peer", "lib1", "--ns", "lib", "--nap-ms", "50", "--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"];

#[test]
fn the_four_numbers_of_v2_are_required_and_the_error_names_them() {
    let ok = parse(&args(&ALL)).unwrap();
    assert_eq!((ok.peer.as_str(), ok.ns.as_str(), ok.nap_ms, ok.v2.window), ("lib1", "lib", 50, 64));
    let mut v: Vec<&str> = ALL.to_vec(); v.drain(6..8);
    let e = parse(&args(&v)).unwrap_err();
    assert!(e.contains("--queue-bytes"), "{e}");
}

#[test]
fn an_unknown_option_or_a_value_that_is_not_a_number_is_refused() {
    let mut v = ALL.to_vec(); v.push("--nap"); v.push("1");
    assert!(parse(&args(&v)).unwrap_err().contains("unknown option --nap"));
    let mut w = ALL.to_vec(); w[5] = "soon";
    assert!(parse(&args(&w)).unwrap_err().contains("not a number"));
}

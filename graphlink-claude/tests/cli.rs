//! The command line of `graphlink-claude serve`: every flag but `--peer` and the four numbers of v2 has a default (tests/defaults.rs); the key is never an option.
use graphlink_claude::cli::parse;
use graphlink_claude::handler::Auth;

fn args(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }
const ALL: &str = "--peer p --ns claude --claude-bin /bin/claude --model sonnet --nap-ms 5 --term-wait-ms 3000 --queue-bytes 1048576 --window 64 --stall-s 60 --reassembly-bytes 1048576";

#[test]
fn all_the_options_make_a_config_and_the_login_is_not_the_default() {
    let c = parse(&args(ALL)).unwrap();
    assert_eq!((c.peer.as_str(), c.ns.as_str(), c.model.as_str(), c.auth), ("p", "claude", "sonnet", Auth::ApiKey));
    assert_eq!((c.nap_ms, c.term_wait_ms, c.v2.queue_bytes, c.v2.window, c.v2.reassembly_bytes), (5, 3000, 1048576, 64, 1048576));
    assert_eq!(c.v2.stall_s, 60.0);
    assert!(!c.die_with_parent && c.token_file.is_none());
}

#[test]
fn only_the_peer_and_the_four_numbers_are_required_and_a_number_given_is_checked() {
    let mut v = args(ALL);
    let i = v.iter().position(|a| a == "--peer").unwrap();
    v.drain(i..i + 2);
    assert!(parse(&v).unwrap_err().contains("--peer"));
    assert!(parse(&args(&format!("{ALL} --nap-ms soon"))).is_err());
    assert!(parse(&args("--peer p")).unwrap_err().contains("--queue-bytes"), "the numbers of v2 are the owner's: no defaults");
    assert!(parse(&args(&format!("{ALL} --slots 64"))).unwrap_err().contains("unknown option"), "the cell table's numbers are gone");
}

#[test]
fn the_login_is_asked_for_by_name_and_anything_else_is_refused() {
    assert_eq!(parse(&args(&format!("{ALL} --auth login"))).unwrap().auth, Auth::Login);
    assert_eq!(parse(&args(&format!("{ALL} --auth api_key"))).unwrap().auth, Auth::ApiKey);
    assert!(parse(&args(&format!("{ALL} --auth oauth"))).is_err());
}

#[test]
fn a_key_option_does_not_exist_and_a_bad_number_is_an_error() {
    assert!(parse(&args(&format!("{ALL} --api-key sk-x"))).unwrap_err().contains("unknown option"));
    assert!(parse(&args(&ALL.replace("--window 64", "--window many"))).unwrap_err().contains("--window"));
}

#[test]
fn die_with_parent_and_the_token_file_are_accepted() {
    let c = parse(&args(&format!("{ALL} --die-with-parent --token-file /t"))).unwrap();
    assert!(c.die_with_parent);
    assert_eq!(c.token_file.as_deref(), Some("/t"));
}

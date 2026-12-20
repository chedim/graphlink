use graphlink_vault::{Memory, Vault};
use serde_json::json;
use std::sync::Arc;

const VALUE: &str = "s3cr3t-token-value";

fn vault() -> (Vault, Arc<Memory>) { let m = Arc::new(Memory::default()); (Vault::new(m.clone()), m) }

#[test]
fn a_written_value_is_held_and_the_entity_shows_only_that_it_is_set_and_when() {
    let (mut v, _) = vault();
    v.create("work-key", None, 10.0).unwrap();
    assert_eq!(v.props("work-key").unwrap(), json!({"set": false, "set_at": null}).as_object().unwrap().clone().into_iter().collect::<Vec<_>>());
    v.write("work-key", VALUE, 20.0).unwrap();
    let p = v.props("work-key").unwrap();
    assert_eq!(p, vec![("set".to_string(), json!(true)), ("set_at".to_string(), json!(20.0))]);
    assert!(!format!("{p:?}").contains(VALUE), "the value is in no prop");
    assert_eq!(v.value("work-key"), Some(VALUE.to_string()), "the embedding peer's code can read it");
}

#[test]
fn creating_with_a_value_writes_it() {
    let (mut v, _) = vault();
    v.create("k", Some(VALUE), 5.0).unwrap();
    assert_eq!(v.value("k"), Some(VALUE.to_string()));
    assert_eq!(v.props("k").unwrap()[0], ("set".to_string(), json!(true)));
}

#[test]
fn a_secret_that_is_not_created_has_no_props_and_no_value() {
    let (v, _) = vault();
    assert!(v.props("nope").is_none());
    assert_eq!(v.value("nope"), None);
}

#[test]
fn two_vaults_on_one_store_share_a_secret_by_its_name() {
    let m = Arc::new(Memory::default());
    let (mut a, mut b) = (Vault::new(m.clone()), Vault::new(m));
    a.create("shared", Some(VALUE), 1.0).unwrap();
    b.create("shared", None, 2.0).unwrap();
    assert_eq!(b.value("shared"), Some(VALUE.to_string()), "the second peer finds what the first wrote");
    assert_eq!(b.props("shared").unwrap()[0], ("set".to_string(), json!(true)), "and its entity says it is set");
}

#[test]
fn forgetting_a_secret_deletes_it_from_the_store() {
    let (mut v, m) = vault();
    v.create("k", Some(VALUE), 1.0).unwrap();
    v.forget("k");
    assert!(v.props("k").is_none());
    assert_eq!(m.get_value("k"), None, "gone from the store, not only from the entity");
}

#[test]
fn a_refusal_names_the_problem_and_never_repeats_the_value() {
    let (mut v, _) = vault();
    for bad_name in ["", "has space", "slash/x", &"n".repeat(129)] {
        let e = v.create(bad_name, Some(VALUE), 1.0).unwrap_err();
        assert!(e.contains("name") && !e.contains(VALUE), "{e}");
    }
    v.create("k", None, 1.0).unwrap();
    for bad in ["", "two\nlines", "tab\there"] {
        let e = v.write("k", bad, 2.0).unwrap_err();
        assert!(e.contains("value") && !e.contains("two"), "{e}");
    }
    assert!(v.write("not-created", VALUE, 2.0).unwrap_err().contains("create"), "a write to a secret that was not created says so");
}

#[test]
fn the_debug_of_a_vault_and_of_its_store_never_shows_a_value() {
    let (mut v, m) = vault();
    v.create("k", Some(VALUE), 1.0).unwrap();
    assert!(!format!("{v:?}").contains(VALUE));
    assert!(!format!("{m:?}").contains(VALUE));
}

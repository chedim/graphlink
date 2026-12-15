//! What the prompt tells the model about two things it misread in Memo's self-test: a spawned Process is read by its id (never found by a class query, which only sees
//! local rows), and the time is an expression to run, not an entity.
use graphlink_react::handler::{system_prompt, WORKER_SYS};

#[test]
fn a_spawned_process_is_read_by_id_and_given_time_to_settle() {
    for p in [system_prompt("Memo"), WORKER_SYS.to_string()] {
        assert!(p.contains("never entity_query"), "a Process is read by its id, not queried: {p}");
        assert!(p.contains("settles in a few seconds"), "a pending read is not a broken spawn");
    }
}

#[test]
fn the_clock_is_an_expression_not_an_entity() {
    assert!(system_prompt("Memo").contains("`clock` is an expression"));
}

use graphlink_react::handler::{next_schedule_delay, parse_reactor_gate, reactor_gate_code};

#[test]
fn the_reactor_gate_getter_code_reads_schedule_tool_loop_and_why() {
    let code = reactor_gate_code();
    assert!(code.contains("Reactor:main"), "{code}");
    assert!(code.contains("schedule") && code.contains("tool_loop") && code.contains("why"), "{code}");
}

#[test]
fn the_gate_result_parses_bools_and_quotes() {
    let (s, run, why) = parse_reactor_gate("schedule = '@every 30s'\ntool_loop = False\nwhy = 'quiet hours'\n");
    assert_eq!(s.as_deref(), Some("@every 30s"));
    assert!(!run);
    assert_eq!(why.as_deref(), Some("quiet hours"));
    let (s, run, why) = parse_reactor_gate("schedule = null\ntool_loop = True\nwhy = None\n");
    assert!(s.is_none() && run && why.is_none());
}

#[test]
fn the_schedule_is_a_getter_value_every_or_cron() {
    assert_eq!(next_schedule_delay("@every 30s", 1000.0).unwrap(), 30.0);
    assert_eq!(next_schedule_delay("@every 5m", 1000.0).unwrap(), 300.0);
    assert_eq!(next_schedule_delay("45", 1000.0).unwrap(), 45.0);
    let d = next_schedule_delay("*/5 * * * *", 1700000000.0).unwrap();
    assert!(d > 0.0 && d <= 300.0, "next 5-minute slot delay {d}");
    let d = next_schedule_delay("0 0 1 1 *", 1700000000.0).unwrap();
    assert!(d > 0.0 && d <= 366.0 * 86400.0, "next yearly slot delay {d}");
    assert!(next_schedule_delay("not a schedule", 1700000000.0).is_err());
}

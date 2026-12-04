//! The mind's shell (#1143): the model asks for a command with `<sh>..</sh>`; the mind runs it through the OS peer's ONE open shell (`<os>::Shell:main`), by clifflets the seat runs (a write of `.cmd`,
//! reads of `.done`), and takes the answer into the next window ONCE. Nothing of it stays in the seat's graph: every clifflet is retired when it has answered.
use graphlink_core::frame::Op;
use graphlink_react::sh::{c1f_text, extract_sh, Sh};
use serde_json::{json, Value as J};
use std::collections::HashMap;

fn code(op: &Op) -> (String, String) { match op { Op::Wr { id, prop, value, .. } if prop == "code" => (id.clone(), value.as_str().unwrap().to_string()), o => panic!("not a code write: {o:?}") } }
fn is_retire(op: &Op, id: &str) -> bool { matches!(op, Op::Wr { id: i, prop, value, .. } if i == id && prop == "retire" && *value == json!(true)) }

struct Cells(HashMap<(String, String), J>);
impl Cells { fn set(&mut self, id: &str, prop: &str, v: J) { self.0.insert((id.into(), prop.into()), v); } fn rd(&self) -> impl Fn(&str, &str) -> Option<J> + '_ { move |i, p| self.0.get(&(i.to_string(), p.to_string())).cloned() } }

#[test]
fn sh_blocks_are_taken_from_a_reply_in_order() {
    let r = "ok\n<sh>pwd</sh> text <sh>\nls -la\n</sh>\n<run>x</run><sh>   </sh>";
    assert_eq!(extract_sh(r), vec!["pwd".to_string(), "ls -la".to_string()], "an empty block is nothing");
    assert!(extract_sh("no shell here").is_empty());
    assert!(extract_sh("<sh>unclosed").is_empty());
}

#[test]
fn a_text_is_a_c1f_string_whatever_it_holds() {
    assert_eq!(c1f_text("pwd"), "'pwd'");
    assert_eq!(c1f_text("echo 'a' \\ b"), r"'echo \'a\' \\ b'");
    assert_eq!(c1f_text("a\nb\tc\r"), r"'a\nb\tc\r'");
}

#[test]
fn a_command_goes_to_the_os_shell_and_its_answer_comes_back_once_and_the_clifflets_are_retired() {
    let mut sh = Sh::new("os", "mind");
    assert!(!sh.busy() && sh.take_window().is_none());
    sh.push(vec!["uname -a".into()]);
    assert!(sh.busy());
    let mut cells = Cells(HashMap::new());
    // 1. the write: one clifflet, it names the shell, an id of the command, and the command text
    let ops = sh.step(&cells.rd());
    assert_eq!(ops.len(), 1);
    let (wc, text) = code(&ops[0]);
    assert!(wc.starts_with("membrane::Cliff:mind:"), "{wc}");
    assert!(text.starts_with("('os::Shell:main').cmd = {'id': '") && text.contains("'text': 'uname -a'"), "{text}");
    let id = text.split('\'').nth(5).unwrap().to_string();
    // nothing happens until the clifflet has run
    assert!(sh.step(&cells.rd()).is_empty());
    cells.set(&wc, "result", json!("null"));
    // 2. the read, and the write's clifflet is retired
    let ops = sh.step(&cells.rd());
    assert!(ops.iter().any(|o| is_retire(o, &wc)), "the write's clifflet is retired: {ops:?}");
    let reads: Vec<_> = ops.iter().filter(|o| matches!(o, Op::Wr { prop, .. } if prop == "code")).collect();
    assert_eq!(reads.len(), 1);
    let (rc, rtext) = code(reads[0]);
    assert!(rtext.contains("'os::Shell:main'") && rtext.contains("'done'") && rtext.contains("'Vm:os'"), "the read asks for the answer and the link: {rtext}");
    // 3. an answer that is not ours (an older line) is not taken: it reads again
    cells.set(&rc, "result", json!([{"id": "older", "seq": 1, "out": "x", "err": "", "rc": 0}, "up"]));
    let ops = sh.step(&cells.rd());
    assert!(ops.iter().any(|o| is_retire(o, &rc)));
    assert!(sh.take_window().is_none(), "not ours yet");
    let again: Vec<_> = ops.iter().filter(|o| matches!(o, Op::Wr { prop, .. } if prop == "code")).collect();
    assert_eq!(again.len(), 1, "a new read is asked: {ops:?}");
    let (rc2, _) = code(again[0]);
    assert_ne!(rc2, rc, "a read is a new clifflet");
    // 4. ours
    cells.set(&rc2, "result", json!([{"id": id, "seq": 2, "out": "Darwin", "err": "warn", "rc": 3}, "up"]));
    let ops = sh.step(&cells.rd());
    assert!(ops.iter().any(|o| is_retire(o, &rc2)));
    assert!(!ops.iter().any(|o| matches!(o, Op::Wr { prop, .. } if prop == "code")), "nothing more is asked");
    assert!(!sh.busy());
    let w = sh.take_window().expect("the answer is a window");
    assert!(w.contains("uname -a") && w.contains("Darwin") && w.contains("warn") && w.contains("3"), "{w}");
    assert!(w.lines().all(|l| l.starts_with("--")), "every line is a c1f comment: {w}");
    assert!(sh.take_window().is_none(), "ONCE");
}

#[test]
fn commands_run_one_after_the_other_and_the_window_comes_when_all_are_done() {
    let mut sh = Sh::new("os", "mind");
    sh.push(vec!["cd /tmp".into(), "pwd".into()]);
    let mut cells = Cells(HashMap::new());
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..40 {
        let ops = sh.step(&cells.rd());
        for o in &ops {
            if let Op::Wr { id, prop, value, .. } = o {
                if prop != "code" { continue; }
                let t = value.as_str().unwrap();
                if t.contains(".cmd =") {
                    seen.push(t.to_string());
                    cells.set(id, "result", json!("null"));
                } else {   // a read: the shell answers the LAST command written
                    let last = seen.last().unwrap();
                    let cid = last.split('\'').nth(5).unwrap();
                    let out = if last.contains("pwd") { "/tmp" } else { "" };
                    cells.set(id, "result", json!([{"id": cid, "seq": 9, "out": out, "err": "", "rc": 0}, "up"]));
                }
            }
        }
        if !sh.busy() { break; }
        assert!(sh.take_window().is_none(), "no window while a command is still to run");
    }
    assert_eq!(seen.len(), 2, "both commands were written, in order: {seen:?}");
    assert!(seen[0].contains("cd /tmp") && seen[1].contains("pwd"));
    let w = sh.take_window().unwrap();
    assert!(w.find("cd /tmp").unwrap() < w.find("pwd").unwrap() && w.contains("/tmp"), "{w}");
}

#[test]
fn a_refused_write_and_an_os_peer_that_is_not_up_end_the_command_with_the_reason() {
    let mut sh = Sh::new("os", "mind");
    sh.push(vec!["ls".into()]);
    let mut cells = Cells(HashMap::new());
    let (wc, _) = code(&sh.step(&cells.rd())[0]);
    cells.set(&wc, "error", json!("refused: os is not a connected peer (its link is not up)"));
    let ops = sh.step(&cells.rd());
    assert!(ops.iter().any(|o| is_retire(o, &wc)));
    assert!(!sh.busy());
    let w = sh.take_window().unwrap();
    assert!(w.contains("ls") && w.contains("not a connected peer"), "{w}");

    sh.push(vec!["ls".into()]);
    let (wc, _) = code(&sh.step(&cells.rd())[0]);
    cells.set(&wc, "result", json!("null"));
    let ops = sh.step(&cells.rd());
    let (rc, _) = code(ops.iter().find(|o| matches!(o, Op::Wr { prop, .. } if prop == "code")).unwrap());
    cells.set(&rc, "result", json!([null, "gone"]));
    sh.step(&cells.rd());
    assert!(!sh.busy(), "a peer that is gone ends the wait: nobody waits for ever");
    assert!(sh.take_window().unwrap().contains("not up"), "and says why");
}

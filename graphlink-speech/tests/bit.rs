//! The robot voice `bit` on a fake `espeak-ng` (docs/speech-peer.md, "The engines"): a script that logs its arguments and writes a wav. No real espeak, no model.
use graphlink_speech::robot::Robot;
use graphlink_speech::synth::Synth;
use graphlink_speech::wav;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// One test at a time: a program written in one test thread and run in another can meet a fork of a third that still holds the file open for writing, and the exec then fails with "Text file busy" on Linux.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn scratch(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("graphlink-speech-bit-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
fn script(dir: &Path, body: &str) -> String {
    let p = dir.join("fake-espeak");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p.to_string_lossy().into_owned()
}
/// a fake that logs one argument a line and writes `samples` at `rate`
fn fake(dir: &Path, samples: &[f32], rate: u32) -> (String, PathBuf) {
    let (wav_file, log) = (dir.join("out.wav"), dir.join("args.log"));
    std::fs::write(&wav_file, wav::encode(samples, rate)).unwrap();
    (script(dir, &format!("for a in \"$@\"; do echo \"$a\" >> {}; done\ncat {}", log.display(), wav_file.display())), log)
}
fn args(log: &Path) -> Vec<String> { std::fs::read_to_string(log).unwrap().lines().map(String::from).collect() }

#[test]
fn bit_is_a_voice_of_the_engine() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(Robot::new("espeak-ng").voices(), vec!["bit".to_string()]);
}

#[test]
fn bit_speaks_the_wav_the_program_writes_with_its_rate_and_the_text_as_one_argument() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = scratch("wav");
    let (program, log) = fake(&d, &[0.0, 0.5, -0.5, 0.25], 22050);
    let a = Robot::new(&program).synth("boot ok.  \"err\" 0; $(x)", "bit", None, None).unwrap();
    assert_eq!(a.rate, 22050);
    let s: Vec<i32> = a.samples.iter().map(|x| (x * 32767.0).round() as i32).collect();
    assert_eq!(s, vec![0, 16384, -16384, 8192]);
    let got = args(&log);
    assert_eq!(&got[..1], ["--stdout"]);
    assert_eq!(got.last().unwrap(), "boot ok.  \"err\" 0; $(x)", "the text is one argument, as it was written");
    assert_eq!(got[got.len() - 2], "--", "a text that begins with a dash is not an option");
    let v = got.iter().position(|x| x == "-v").unwrap();
    assert!(got[v + 1].starts_with("en-us+"), "an English voice with a robot variant: {}", got[v + 1]);
}

#[test]
fn rate_and_pitch_scale_the_speed_and_the_pitch_the_voice_has() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = scratch("scale");
    let (program, log) = fake(&d, &[0.1; 8], 22050);
    let mut bit = Robot::new(&program);
    let num = |l: &[String], o: &str| -> i64 { let i = l.iter().position(|x| x == o).unwrap(); l[i + 1].parse().unwrap() };
    bit.synth("a", "bit", None, None).unwrap();
    let base = args(&log);
    let (s1, p1) = (num(&base, "-s"), num(&base, "-p"));
    std::fs::remove_file(&log).unwrap();
    bit.synth("a", "bit", Some(2.0), Some(1.5)).unwrap();
    let scaled = args(&log);
    assert_eq!(num(&scaled, "-s"), s1 * 2, "rate 2 is twice the speed");
    assert_eq!(num(&scaled, "-p"), (p1 * 3) / 2, "pitch 1.5 is one and a half times the pitch");
    std::fs::remove_file(&log).unwrap();
    bit.synth("a", "bit", Some(1000.0), Some(1000.0)).unwrap();
    let wild = args(&log);
    assert!(num(&wild, "-p") <= 99, "the pitch stays in espeak's range");
    assert!(num(&wild, "-s") <= 450, "the speed stays in espeak's range");
}

#[test]
fn a_missing_program_a_failing_program_and_an_empty_speech_are_each_a_reason_naming_the_program() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let d = scratch("fail");
    let why = Robot::new("/no/such/espeak-ng").synth("boot ok.", "bit", None, None).unwrap_err();
    assert!(why.contains("/no/such/espeak-ng"), "{why}");
    let broken = script(&d, "echo 'no voice' >&2; exit 3");
    let why = Robot::new(&broken).synth("boot ok.", "bit", None, None).unwrap_err();
    assert!(why.contains(&broken) && why.contains("no voice"), "{why}");
    let (empty, _) = fake(&d, &[], 22050);
    let why = Robot::new(&empty).synth("...", "bit", None, None).unwrap_err();
    assert!(why.contains(&empty), "{why}");
    let silent = script(&d, "true");
    assert!(Robot::new(&silent).synth("x", "bit", None, None).unwrap_err().contains(&silent), "no output at all");
    let junk = script(&d, "echo not a wav");
    assert!(Robot::new(&junk).synth("x", "bit", None, None).unwrap_err().contains(&junk), "output that is not a wav");
}

#[test]
fn another_voice_is_not_bits() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    assert!(Robot::new("espeak-ng").synth("hi", "memo", None, None).unwrap_err().contains("memo"));
}

//! A peer started with only `--peer` takes every other flag from its defaults (docs/voice-peer.md "Defaults"); with no models in the default folder it says which file is missing and where it belongs.
use std::process::Command;

#[test]
fn a_peer_started_with_its_name_and_the_owners_numbers_names_the_missing_model_and_its_folder() {
    let home = std::env::temp_dir().join(format!("gl-voice-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_graphlink-voice")).args(["serve", "--peer", "only-a-name", "--queue-bytes", "1048576", "--window", "64", "--stall-s", "60", "--reassembly-bytes", "1048576"]).env("HOME", &home).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "no models: it does not start");
    assert!(err.contains("silero_vad.onnx") && err.contains(".local/share/graphlink/models") && err.contains("downloads nothing"), "{err}");
    assert!(!err.contains("--slots") && !err.contains("missing --"), "no other flag is asked for: {err}");
    let _ = std::fs::remove_dir_all(&home);
}

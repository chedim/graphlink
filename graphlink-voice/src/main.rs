//! `graphlink-voice serve --peer <name> ...`: the program the seat's supervisor starts (docs/voice-peer.md).
use graphlink_voice::{cli::parse, serve};

fn fail(why: &str) -> ! { eprintln!("graphlink-voice: {why}"); std::process::exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => { let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e)); if let Err(e) = serve::run(&cfg) { fail(&e); } }
        _ => fail("usage: graphlink-voice serve --peer <name> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> [--token-file <file>] [--queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>] --device <alsa> --vad-model <file> --stt-model <file> --vad-threshold <p> --pre-roll-ms <n> --hangover-ms <n> --min-speech-ms <n> --max-utterance-ms <n> --stt-threads <n> --nap-ms <n> [--ns <ns>] [--keep <n>] [--feed <wav>] [--die-with-parent]"),
    }
}

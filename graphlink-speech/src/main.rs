//! `graphlink-speech serve --peer <name> ...`: the program the seat's supervisor starts (docs/speech-peer.md).
use graphlink_speech::cli::parse;
use graphlink_speech::engine::Router;
use graphlink_speech::kokoro::Kokoro;
use graphlink_speech::piper::Piper;
use graphlink_speech::robot::Robot;
use graphlink_speech::serve;
use graphlink_speech::synth::Synth;

fn fail(why: &str) -> ! { eprintln!("graphlink-speech: {why}"); std::process::exit(1) }

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => {
            let cfg = parse(&args[1..]).unwrap_or_else(|e| fail(&e));
            let mut parts: Vec<Box<dyn Synth + Send>> = vec![];
            if !cfg.piper.is_empty() { parts.push(Box::new(Piper::new(&cfg.piper, &cfg.espeak))); }
            if let (Some(m), Some(t)) = (&cfg.kokoro_model, &cfg.kokoro_tokens) { parts.push(Box::new(Kokoro::new(m, t, &cfg.kokoro_voices, &cfg.espeak))); }
            parts.push(Box::new(Robot::new(&cfg.espeak)));
            if let Err(e) = serve::run(&cfg, Box::new(Router { parts })) { fail(&e); }
        }
        _ => fail("usage: graphlink-speech serve --peer <name> --slots <n> --key-cap <n> --val-cap <n> --epoch <n> --spins <n> --depth <n> [--token-file <file>] [--queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>] --device <alsa> --aplay <path> --espeak <path> --nap-ms <n> [--ns <ns>] [--keep <n>] [--max-chars <n>] [--piper <name>=<model.onnx>]... [--kokoro-model <file> --kokoro-tokens <file> --kokoro-voice <name>=<file>]... [--die-with-parent]"),
    }
}

# graphlink-speech: the room's speaker as a peer (#1143)

`graphlink-speech` says what the seat writes. The seat creates an entity with the words and the name of a voice; the peer makes the speech on the machine, plays it through the speaker, and shows on the entity how it went. It is the
counterpart of `graphlink-voice` (`docs/voice-peer.md`): that one hears the room, this one speaks into it. It is a shared-memory peer like `graphlink-voice`, `graphlink-os` and `graphlink-fs`: it attaches the regions the seat (or a `graphlink-bridge connect|listen`) made, and a seat on another machine reaches it through the bridge. It speaks protocol v1, and v2 when given the four numbers (`--queue-bytes --window --stall-s --reassembly-bytes`).
English only for now.

**Status.** Built: the entity protocol (below) with its `Synth`/`Player` boundaries and tests; the engines (Piper voices and Kokoro through ONNX Runtime, `espeak-ng` as a separate process for the phonemes), the real speaker (`aplay`),
synthesis on a thread of its own, the command line and the serve loop. The engines and the program are built with the cargo feature `engines` (the crate's `ort`), because the protocol is tested on machines that have no ONNX Runtime; the
protocol and the pure parts (the clauses, the phoneme ids, the wav, `aplay`) build and test without it. The robot voice `bit` (`espeak-ng`'s own voice as a `Synth`) is built too. Not built: the unit enabled (it is installed disabled), and the face's use of it
(`docs/console-face.md` 5u).

## The entities (namespace `--ns`, default `speech`)

| entity | props | written by |
|---|---|---|
| `speech::Say:<key>` | `text`, `voice`, optionally `rate` and `pitch` (numbers): what to say and how. Then `state`: `queued`, `speaking`, `done` or `failed`; `reason`: text, only while `state` is `failed`; `duration_ms`: the length of the speech, once it is made | the seat creates it with `text`, `voice` (and `rate`, `pitch`); the peer writes `state`, `reason`, `duration_ms` |
| `speech::About:main` | `doc` (one line) and `text` (what a mind reads to use the peer: the interface and the voices) | the peer |

- **Creating a `Say` is the request.** It speaks as soon as the ones created before it are done (the order is the order the peer took the creations: one utterance at a time). This is the precedent of `http::Fetch:<name>` and `cron::Cron:<name>`
  (created with its props, it acts), and of `docs/entity-api.md`: no `speak`, no `stop`. `<key>` is a new name of the seat's own.
- **Deleting a `Say` is the stop.** Removed while `queued`, it never speaks; removed while `speaking`, the playback ends at once. A removed entity leaves the graph (the journal keeps what was written).
- **Made by one create or by prop writes.** A `Say` is made by one create with its props, or by writing its props one by one (the seat's door, `entity_create`, does that: one write per prop). Written one by one, the props are kept and the `Say` is made once, on the first turn (`--nap-ms`) in which no write to it arrived; a missing `text` or `voice` cannot be refused any more then: the `Say` is made `failed`, with the reason on `reason`. The seat now sends the writes of one setter run as ONE batch (`wr` with `writes`, docs/frames.md): they arrive in the same turn, so the entity is made once, with all of them, and the peer answers ONE receipt; a refused write refuses the whole batch and the entity it began is not made (an entity already made keeps the writes applied before the refusal).
- **A `Say` is one-shot.** Writing `text`, `voice`, `rate` or `pitch` of an existing `Say` is refused, with the reason (create a new key, or delete this one). Creating a key that exists is refused the same way.
- **`voice`** names one of the peer's voices; the names are listed in `About:main.text`. `rate` is the speed (1 is the voice's own) and `pitch` the shift (a ratio, 1 is the voice's own); absent, the voice's own. An unknown voice is not a
  refusal of the write: the `Say` is created and becomes `failed`, with `reason` naming the voice and the voices there are (the result is on the entity, never only in a receipt: `docs/entity-api.md` rule 6).
- **The results are on the entity.** `state` goes `queued` to `speaking` to `done`, or to `failed` with `reason` (a missing model file names the path; an engine error names the engine). A failed `Say` never takes the peer down.
- **The peer keeps the newest `--keep` finished `Say` entities** (`done` or `failed`) and retires the older ones, as `graphlink-voice` does with its utterances. `--keep` is the owner's number.
- **No length limit of its own.** The owner may give `--max-chars <n>`; then a `Say` whose `text` is longer is refused at the creation, with the reason and the number. Without it nothing is refused for its length (`docs/entity-api.md` rule 10).
- **Nothing else can be written.** A write to any other id, a `Say` with no `text` or no `voice`, or a `text` that is not text, is refused with the reason.

## The two boundaries (the code is the trait, the engines are the next slice)

- **`Synth`**: `synth(text, voice, rate, pitch)` gives mono samples and their rate, or the reason it could not. `voices()` lists the names. The engines are `Synth`s: a Piper voice file through ONNX Runtime (the runtime
  `graphlink-voice` already uses: `ort`), Kokoro through ONNX Runtime, and `espeak-ng` run as a separate process (it is GPL: it is never linked). The protocol knows nothing of them, so it is tested with a fake.
- **`Player`**: `play(samples, rate, now)`, `finished(now)` and `stop()`. The real one writes a wav to a temporary file and runs `aplay -q -D <device>` (the `--device` of the owner: the analog card by name, as the face does:
  the HDMI card is the system default and is silent on the Legion) and ends when `aplay` ends; `stop` kills it. One utterance at a time, so the peer holds no mixer. Another program using the same card at the same moment (the face's cue
  sounds) can find the device busy: an ALSA device that mixes (`dmix`) is the owner's remedy, and the face's order (the cue's sound first, then the voice) is the face's to keep (membrane's `docs/console-face.md` 5u).

Synthesis runs on a thread of its own (`engine::Threaded`, as the voice peer's speech to text does), so that the link and the deletes are served while it works: the protocol hands the engine one `Say` at a time and takes the speech
when it is ready; a `Say` deleted meanwhile never plays. `engine::Inline` is the same boundary run in the turn, for the tests with a fake engine.

## The engines

- **Piper** (`en_US-ljspeech-medium`, MIT-licensed code, the voice's licence is its own: `docs/voice-presence.md` 12b): the voice's `.onnx` and the `.onnx.json` next to it. The words are cut into clauses at `. , ; : ! ?`, each clause is phonemized by a spawned
  `espeak-ng -q --ipa -v <the json's espeak voice>` (a separate process: it is GPL and is never linked), the clause's mark is kept as a phoneme, and the phonemes become ids by the json's `phoneme_id_map` (the begin id, the pad id after it and after
  every phoneme, the end id: the format Piper's own phonemizer makes). The model takes `input`, `input_lengths` and `scales` (the json's noise, length and noise width); `rate` divides the length scale. The samples are the json's `sample_rate`.
- **Kokoro-82M** (`model_q8f16.onnx`, Apache-2.0): the same phonemes, mapped to the model's own symbols (the diphthongs and affricates `eɪ aɪ ɔɪ aʊ oʊ dʒ tʃ` are one symbol each), then to ids by `tokenizer.json`'s vocabulary (a symbol it has no id for is
  dropped), a 0 id at both ends. The voice file is a table of style vectors (256 numbers each), the one for the text's length is the `style`; `speed` is `rate`. The samples are 24000 Hz.
- **`bit`** (the robot voice of the face's Bit, `docs/console-face.md`): `espeak-ng` as a separate process (GPL, never linked) that makes the speech itself: `espeak-ng --stdout -v en-us+robosoft5 -s <speed> -p <pitch> -- <text>` with the text as one argument (no shell), the wav it writes on stdout is the speech (mono, 16 bit, the rate its header says). `robosoft5` is the installed variant with the flattest pitch (measured on the Legion: the spread of its pitch is 1.4 semitones, `en-us` alone 3.6, `robosoft` 7: the monotone is what makes it a machine). `--espeak` names the program, as for the phonemes. `rate` multiplies the speed (`-s`, 160 words a minute at 1) and `pitch` the pitch (`-p`, 50 at 1, kept from 0 to 99); the variant and the three numbers are a proposal, not approved. No word is dropped or spelled out by the peer: what `espeak-ng` makes of the text is what is said. A text it makes no speech of (nothing but marks), or a program that is missing or fails, is a failed `Say` naming the program.
- **pitch** (the neural voices) is the voice's sample rate times the ratio, with the duration kept (the length scale or the speed takes the ratio too): the player plays the samples at the higher rate. No resampler of its own.
- A voice's files are loaded the first time it is used; a file that is missing or cannot be loaded is a failed `Say` naming the path, and `espeak-ng` missing or failing is a failed `Say` naming it. The peer lists every voice it was given.
- Kokoro's model is loaded with the runtime's graph optimiser off: the optimiser crashes the process on its half-precision graph.

## The speaker

The real `Player` (`aplay::Aplay`) writes a mono 16-bit wav to a file in the peer's own temporary directory and runs `aplay -q -D <--device> <file>`; it ends when `aplay` ends, `stop` kills that child (the one this peer started, by its pid) and removes the file. An `aplay` that exits with an error (the device is busy) makes the `Say` `failed`, with its words as the `reason`.
`--aplay <path>` names the program (default `aplay`), so the player is tested with a program that sleeps.

## The command line

`graphlink-speech serve --peer <name>`: the name is the one flag with no default. A flag given beats its default.

| flag | default | why |
|---|---|---|
| `--ns` | `speech` | the namespace of the entities |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required, no default |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the v2 limits are the owner's |
| `--token-file` | none | no token, no grants |
| `--device` | `default` | the ALSA device `aplay` plays to; a machine's card (`plughw:1,0`) is the launcher's flag |
| `--aplay` `--espeak` | `aplay`, `espeak-ng` | the programs, found on the `PATH` |
| `--nap-ms` | 20 | the loop's nap |
| `--keep` | 20 | finished `Say` entities kept |
| `--max-chars` | none | no length limit of its own |
| `--piper <name>=<model.onnx>`, `--kokoro-model`, `--kokoro-tokens`, `--kokoro-voice <name>=<file>` | none | the voices are the owner's files: with none the peer starts and every `Say` fails naming the voices (a missing model file names its path) |

The bridge does the TCP and the TLS, as for `graphlink-voice`.

## Tests

`graphlink-speech/tests/link.rs`: the peer over the shared-memory link as the seat plays it (the About text reaches the seat's cells, a foreign write is refused). `graphlink-speech/tests/protocol.rs`: the peer's bridge on a fake link (an `Owner` that records what is published and answered), a fake `Synth` and a fake `Player`; no model, no speaker. `tests/threaded.rs`: a slow fake engine on its own
thread: the turn is not held while it works, a delete during the synthesis means it never plays, the order is kept. `tests/parts.rs`: the clauses, the Piper ids, the Kokoro tokens, the wav and the real `Player` with a program that sleeps.
`tests/engines.rs` (feature `engines`, run on the Lenovo where the models are, `GRAPHLINK_SPEECH_MODELS=<dir>`): each engine makes a fixed English sentence: samples are not empty and not NaN, the rate is right, the length is in a sane range for the
sentence (0.05 to 0.15 seconds a character: a proposal, not approved), the peak does not clip, and two different texts give different audio.
`tests/bit.rs`: `bit` on a fake `espeak-ng` (a script that logs its arguments and writes a wav): the arguments are the variant, the speed and the pitch of the rate and pitch asked and the text as one argument that is not split by spaces or quotes; the samples and the rate are those of the wav; a missing program, a program that fails and a wav with no samples are each a reason naming the program; `bit` is listed. `tests/engines.rs` also makes "boot ok." with the real `espeak-ng` there: not empty, 22050 Hz, no NaN, no clipping, and it differs from another text.

- a created `Say` is shown `queued`, then `speaking`, then `done` with its `duration_ms` as the length of the fake speech;
- two creations speak in the order they were taken, never together;
- a `Say` with an unknown voice becomes `failed` with a reason naming the voices; the engine failing (a missing model file) becomes `failed` with the path, and the next `Say` still speaks;
- deleting a `Say` that is speaking stops the player; deleting a queued one means it never plays;
- writing a prop of an existing `Say`, a `Say` with no `text`, a key that exists, and a write to any other id are refused, each with its reason;
- `--max-chars` given: a longer text is refused with the number; not given: nothing is refused for its length;
- `About:main` is published with the voices in its text;
- the newest `keep` finished `Say` entities remain and the older are retired.

## Measured on the Legion (2026-12-24, before the port to the shared-memory form)

Built there from a minimal workspace (`cargo build --release --features engines`, two jobs, nice 15); `tests/engines.rs` passes there against the models, as do the others. A one-shot audition through the analog card: Kokoro `memo`,
"Hello, I am Memo.": 1.4 s from the creation to `speaking` (1.8 s of speech, the model's first load in it); Piper `ljspeech`, "Beep boop, boot ok.": 1.1 s (1.6 s of speech, the voice's first load in it); both ended `done`; the peer used 2.7 s of CPU in 45 s
and 310 MB at the peak. The cargo feature `engines` is what builds the program: without it the protocol and the pure parts build and test on a machine with no ONNX Runtime.

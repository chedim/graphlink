# graphlink-voice: the room's microphone as a peer (#1143, slice one)

`graphlink-voice` listens to a microphone, cuts what it hears into utterances (voice activity), turns each utterance into text (speech to text) on the machine, and shows the text as entities. It is slice one of the voice stack in membrane's `docs/voice-presence.md`: a speaker fingerprint (a vector of numbers per utterance) but no speaker identity, no decision whether a phrase was meant for the seat, no speech out. Those are later slices; this peer decides nothing and knows nobody: the fingerprint is raw numbers, and who it belongs to is the seat's business.

It is a shared-memory peer like `graphlink-os` and `graphlink-fs`: it attaches the regions the seat (or a `graphlink-bridge connect|listen`) made, and a seat on another machine reaches it through the bridge. It speaks protocol v1, and v2 when it is given the four numbers (`--queue-bytes --window --stall-s --reassembly-bytes`).

## The entities (namespace `--ns`, default `voice`)

| entity | props | written by |
|---|---|---|
| `voice::Mic:main` | `state`: `listening`, `muted` or `error`; `muted`: boolean; `error`: text, only while `state` is `error`; `utterances`: the list of the ids of the kept `Utterance:<n>` entities, oldest first (a seat reads only the ids it knows, so this list is how it finds them, as `os::Processes:running.members` names the processes; it follows each add and each retire past `--keep`) | the peer; the seat writes `muted` |
| `voice::Utterance:<n>` | `text`, `at` (unix seconds, when the utterance was cut: the end of the speech plus the hangover), `duration_ms`, `confidence` (0 to 1), `level` (the loudness of the speech: its root mean square, 0 to 1), `lang` (the language the speech to text detected, such as `en`; empty when it gives none), `vec` (the speaker fingerprint: a list of 256 numbers, or an empty list: see below) | the peer |

- **The hard mute.** `muted` is the one prop the seat may write (a boolean; anything else is refused with the reason). **The peer starts muted**: nothing is heard until the seat (the person, through the seat) writes `muted` false. While muted the microphone device is closed (the capture process is not running), so no audio reaches this program at all; the face can show it as the microphone indicator. Writing `muted` true again closes the device at once and drops the utterance being heard and any transcription still running (and so does writing it false: what was read before is not mixed with what comes after). `state` follows: `muted`, then `listening`; `error` when the device cannot be opened (`error` says why; the peer retries every 5 seconds while unmuted).
- **`Utterance:<n>`.** `n` is `at` in milliseconds since the epoch (made unique when two fall in the same millisecond), so it is unique across restarts. The entity appears when the text is ready. The audio is never stored: it exists in memory from the capture to the end of the transcription and is dropped. The peer keeps the last 20 utterances and retires the older ones (the seat keeps what it wants). An utterance whose text is empty, or only a sound mark (`[BLANK_AUDIO]`, `(music)`), is not published.
- `confidence` is the mean token probability of the transcript, a number for the seat's own use; the peer does not act on it.
- `level`, `lang` and `vec` are the other numbers the seat's own decisions use (membrane's `docs/voice-presence.md`, section 3); the peer acts on none of them. They arrive in the same entity as the text, written together.

## The speaker fingerprint (`vec`)

With `--spk-model` (an ONNX file: for the Legion the WeSpeaker ResNet34 `voxceleb_resnet34_LM.onnx`, which takes `[1, frames, 80]` features and gives `[1, 256]`) every utterance gets a vector that says how the voice sounds, so that the seat can tell voices apart and compare them with the voiceprints it holds. The peer computes it from the audio it already has in memory and drops the audio as before; the vector is not a recording and cannot be turned back into speech, but it is **biometric data** and it goes only to the seat that holds the link.

- **The features** are the model's own: Kaldi-style filterbank energies, 80 mel bins from 20 Hz to the Nyquist frequency, 25 ms Hamming frames every 10 ms (no frame at the end that is cut short), the samples scaled to 16-bit units, the mean removed from the DC offset, pre-emphasis 0.97, a 512-point power spectrum, the logarithm with a floor, and the mean of every bin over the utterance subtracted. No dither (the training used it as augmentation; the reading does not).
- **The vector** is the model's 256 numbers divided by their length, so that the cosine of two vectors is their dot product. The same voice saying two different things gives a cosine that stays high; two different voices give a lower one. Where the line between "the same" and "not" falls is the seat's to learn from the people it knows: this peer sets no threshold.
- **A short utterance has no fingerprint.** Below `--spk-min-ms` of speech (a number the owner gives, with no default; the Legion service's value is a proposal: 500) `vec` is an empty list: a single word ("yes", "stop") carries little of a voice, and a vector from it would look like a measurement and not be one (membrane's `docs/voice-presence.md`, section 11). An empty `vec` is also what an install without `--spk-model` publishes.
- **It is made from the utterance as it was cut** (the speech with its pre-roll and hangover, which are quiet), in the reading thread and before the text is read, so the link and the mute are served as before. It writes one line to the standard error per fingerprint: the milliseconds of audio and the milliseconds it took (on the Legion about 76 ms for 4 seconds of audio, against about 1.7 s for the text with four threads: it adds little).
- **Licence.** The weights are published under CC-BY-4.0 and were trained on VoxCeleb2, whose own terms say nothing readable about reusing the audio (membrane's `docs/voice-presence.md`, 12b): use here is fine, shipping or fetching it for other people is the project owner's call, and the credit stays with the file. Nothing in this repository contains the weights.

## Where the audio comes from

- **Live (default):** `arecord` (the ALSA tools; no sound server) on `--device` (an ALSA device name, for the Legion `plughw:1,0`), 16 kHz, mono, signed 16-bit. The process owning the card needs access to `/dev/snd`: on the Legion the service runs with `SupplementaryGroups=audio` (the seat's user is not in the group, and is not put in it).
- **A file (`--feed <file.wav>`, for tests and demonstrations):** a 16 kHz mono 16-bit WAV is read in place of the microphone, as fast as the models run, followed by 2 seconds of silence so that the last utterance ends. A file is not a room: **a muted peer does not read the file** (nothing is lost by waiting), and reads it once unmuted. The end of the file is not an error; the peer then stays up with nothing to hear.

## How an utterance is cut and read

- **Voice activity:** Silero VAD (an ONNX file, `--vad-model`), run on the audio in windows of 512 samples (32 ms). A window is speech when its probability is at least `--vad-threshold`. The utterance starts at the first speech window (with `--pre-roll-ms` of the audio before it kept) and ends after `--hangover-ms` of windows that are not speech; an utterance is cut by force at `--max-utterance-ms`. One shorter than `--min-speech-ms` of speech is a noise and is dropped.
- **Speech to text:** whisper.cpp (`--stt-model`, a ggml file such as `ggml-base-q5_1.bin`), on the CPU with `--stt-threads` threads, greedy decoding, no translation, the language detected. One utterance is transcribed at a time; audio that arrives meanwhile waits in the capture pipe (about the length of the work). The peer has no GPU path. It writes one line to the standard error per utterance: the milliseconds of audio read and the milliseconds the reading took.
- All the numbers above are required options with **no defaults**: they are the owner's choice (the same rule as the region numbers of the other peers). The values the Legion service uses are proposals, listed in the service file and in membrane's `docs/voice-presence.md` section 13, not approved.

## Building

`cargo build --release -p graphlink-voice`. It needs `cmake`, a C++ compiler, `libclang` (no ALSA development headers: the microphone is read through the `arecord` program, which must be installed to run live) (whisper.cpp is built by the `whisper-rs` crate, `-march=native`), and the network at the first build (the `ort` crate fetches the ONNX Runtime library). `arecord` (the ALSA tools) is needed to run live. The tests also need `espeak-ng`.

## The command line

```
graphlink-voice serve --peer voice          # the one flag with no default; everything below is optional
```

Every other flag has a default, so a first run needs only the peer's name and the model files in the default folder. A flag given beats its default.

| flag | default | why |
|---|---|---|
| `--ns` | `voice` | the namespace of the peer's entities |
| `--slots` `--key-cap` `--val-cap` | 512, 128, 65536 | the regions (they must equal the seat's `peers` fact); utterances are few, a value is a text of up to 64 KiB |
| `--epoch` `--spins` `--depth` | 1, 1000000, 32 | the numbers the seat's wizard declares |
| `--queue-bytes --window --stall-s --reassembly-bytes` | none (all four or none) | without them the link is version 1; the limits of protocol v2 are the owner's (docs/events-v2.md) |
| `--token-file` | none | no token, no grants |
| `--device` | `default` | the ALSA device `arecord` reads; a machine's own card (`plughw:1,0`) is the launcher's flag |
| `--vad-model` | `$HOME/.local/share/graphlink/models/silero_vad.onnx` | the voice activity model |
| `--stt-model` | `$HOME/.local/share/graphlink/models/ggml-base-q5_1.bin` | the speech to text model (a ggml file) |
| `--spk-model` / `--spk-min-ms` | none (no fingerprint) / 500 | the speaker model is optional; the shortest speech that gets a vector |
| `--vad-threshold` | 0.5 | the probability from which a window is speech |
| `--pre-roll-ms` `--hangover-ms` `--min-speech-ms` `--max-utterance-ms` | 300, 600, 250, 20000 | the cut of an utterance (measured on the Legion; proposals, not approved) |
| `--stt-threads` | 2 | the CPU threads of the transcription |
| `--nap-ms` | 20 | the loop's nap |
| `--keep` | 20 | the utterances kept |
| `--feed <wav>` | none | a file read instead of the microphone (tests) |

**The models** are looked for in `$HOME/.local/share/graphlink/models`. The peer downloads nothing: when a file is missing it stops and says which file, what it is for and where it belongs. Silero VAD is `silero_vad.onnx`, whisper.cpp's ggml files are on its Hugging Face page (`ggml-base-q5_1.bin`), the speaker model is the WeSpeaker `voxceleb_resnet34_LM.onnx`.


`--peer`, the region numbers, `--token-file`, the four v2 numbers (all or none) and `--die-with-parent` are the options of every shared-memory peer (`docs/osgraph.md`). `--spk-model` and `--spk-min-ms` go together: the model gives the fingerprint, and the minimum is the speech length (milliseconds) below which `vec` is empty (no default, the owner's number); without `--spk-model` every `vec` is empty. The first line on the standard output is `listening <addr>`.

## Tests

`graphlink-voice/tests/` (no microphone needed):

- the cutting of utterances (a signal of silence, of tone bursts, of a long run), without models;
- the entity surface against this page, over the shared-memory link with no model (`tests/bridge.rs`): `Mic:main` starts muted with an empty `utterances` list; `utterances` names the kept ids and follows the retiring of the old ones; `Mic:main` starts muted; `muted` is writable and nothing else is; a muted peer shows no utterance; the audio is nowhere on the disk afterwards;

- the fingerprint (without the speaker model the unit tests of the features still run; with it, `wespeaker-resnet34-lm/` in `GRAPHLINK_VOICE_MODELS` too): the features of a tone have the shape `[frames, 80]` and the frame count the 25 ms / 10 ms rule gives; the vector has 256 numbers of length 1; the same samples twice give the same vector; the same speech with a little noise added gives a cosine near 1; speech of another `espeak-ng` voice (another pitch and vowel set, `en-us+m3` against `en-us+f2`) gives a lower cosine than the same voice saying another phrase; an utterance shorter than `--spk-min-ms` has an empty `vec`; and over the link every published `Utterance` has `level`, `lang` and `vec` (a list of 256 numbers, or an empty one). The `espeak-ng` voices are a weak stand-in for different people (they are synthetic and share a method), so the numbers only show that the vector separates and repeats; they say nothing about real voices.


## Running it on a machine

The peer is started by the seat's supervisor (or a unit) with the numbers above, and a `graphlink-bridge` (`connect` or `listen`) joins it to a seat on another machine. The earlier form with `--listen`, `--tls-dir` and `--secret-file` (the peer serving TCP itself) is gone: the bridge does the TCP and the TLS. The values a machine uses (device, models, thresholds) are the owner's and are proposals until approved.

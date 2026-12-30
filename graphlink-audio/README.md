# graphlink-audio

An audio/mic router as a peer of a GraphLink seat: `audio::Device:<name>` mirrors the sources and sinks of the machine's sound server (PipeWire speaking the PulseAudio protocol), `audio::Virtual:<name>` makes a virtual speaker or microphone (what Chrome/Meet is given), `audio::Route:<key>` joins a source to a sink. It talks to the server through `pactl`, so it builds without any system audio library.

`graphlink-audio serve --peer <name> --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n> [--ns audio] [--nap-ms 50] [--pactl pactl] [--token-file <path>] [--die-with-parent]`

`Virtual.sink` and `.source` show the names the server really gave (PulseAudio keeps the requested name, `memo-voice`; PipeWire's pulse layer may prefix it, `output.memo-voice`); a Route accepts either that or the plain name. Modules carry a `graphlink.audio=<ns>` marker and a restarted peer unloads its predecessor's leftovers.

Linux first; never run against a real PipeWire yet. The entities, how voice, speech and Chrome are pointed at a device by name, and what is not built: [docs/audio-router.md](../docs/audio-router.md).

# graphlink-voice

The room's microphone as a GraphLink peer: it listens, cuts what it hears into utterances (Silero VAD), turns each into text on the machine (whisper.cpp) and shows the text as `voice::Utterance:<n>` entities. `voice::Mic:main` is the state and the hard mute (`muted`, which the seat writes; the peer starts muted). No audio is stored; no identity and no decision whether a phrase was meant for anyone: those are later slices.

The page that says what it does, the options and the tests: `docs/voice-peer.md` at the root of this repository. Tests: `tests/segment.rs` (the cutting, no models), `tests/bridge.rs` (the entities over the shared-memory link, no models).

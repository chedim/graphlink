# graphlink-audio: the audio router as a peer (#1143)

`graphlink-audio` routes sound between the programs and devices of one machine through its sound server, and shows the routing as entities. The seat can then connect the listening peer (`graphlink-voice`), the speaking peer (`graphlink-speech`) and Google Meet's Chrome (`graphlink-meet`) to one another and to the real microphone and speakers, by writing entities, never by editing a sound-server config. It is a shared-memory peer like `graphlink-cron`: it attaches the regions the seat made (or a bridge's), speaks protocol v1, and v2 when given the four numbers.

**Linux first.** The machine's sound server is PipeWire speaking the PulseAudio protocol (`pipewire-pulse`); a plain PulseAudio works the same. macOS has no such server and no virtual device without a driver: it is a later slice and the peer says so by failing to start there (no server answers `pactl`). Nothing in the code is a placeholder for it.

**Status: never run against a real PipeWire.** The entity and route logic is tested with a fake sound server (a trait with a fake backend) and the `pactl` JSON with canned output. `tests/pulse.rs` drives a real server through the real `pactl` and skips with a message when `pactl info` finds none: it has run against a PulseAudio 17 (Homebrew, with the CoreAudio modules) on the Mac it was written on, where the null sink, the virtual source and the loopback load and unload as described, but it has never run against `pipewire-pulse`. The first run on the Legion is the first on PipeWire: the commands it issues (`list`, `subscribe`, `load-module module-null-sink|module-virtual-source|module-loopback`, `unload-module`) are the standard ones that `pipewire-pulse` implements, but their exact JSON and error words are not verified.

## How it talks to the server: `pactl`

The peer runs `pactl` (the sound server's own tool, `pulseaudio-utils`; `--pactl <path>` names it) and reads `pactl -f json list sinks|sources|modules short`, `pactl subscribe` and `pactl load-module` / `unload-module`. Why not a protocol client: no PulseAudio client exists in this tree; the pure-Rust ones on crates.io are unproved here, and libpulse bindings need the libpulse headers, which a cross-build for x86_64 linux (zig cc) does not have. `pactl` needs nothing at build time, so `cargo build --target x86_64-unknown-linux-gnu` has no system dependency, and it is the least mechanism that does the job. The cost is a process per command; routing is rare, so it is nothing. `pactl -f json` needs pactl 16 or newer (PipeWire's own is newer).

**Reactive, no timer of ours.** `pactl subscribe` stays running; its events (a sink, a source or a module added, changed or removed) make the peer list the devices again on its next turn. If the subscription ends (the server went away) the peer ends with the reason: it retires its entities, unloads what it loaded, and says goodbye. `--nap-ms` is only the loop's poll of the link, as in the other peers.

## The entities (namespace `--ns`, default `audio`)

| entity | props | written by |
|---|---|---|
| `audio::Device:<name>` | `kind` (`source` or `sink`), `description`, `state` (`running`, `idle`, `suspended`), `volume` (percent of the first channel), `muted`, `monitor_of` (the sink a monitor source listens to, else null) | the peer, read only; one per source and sink the server has, real or virtual, `<name>` is the server's own name |
| `audio::Virtual:<name>` | `kind` (`speaker` or `microphone`, default `speaker`), `description` (the name a program's menu shows, default the name); then `sink` and `source` (the names the server really gave, below), `active`, `error` | the seat creates it with `kind`, `description`; the peer writes the rest |
| `audio::Route:<key>` | `from` (a source `Device` name), `to` (a sink `Device` name); then `active`, `error` | the seat creates it with `from`, `to` (or writes them); the peer writes `active`, `error` |
| `audio::About:main` | `doc`, `text`: what a mind reads to use the peer | the peer |

- **A `Virtual` is a device other programs use.** Creating it loads modules in the sound server; deleting it unloads them. A **speaker** is a null sink: a program plays to `sink` (requested as `<name>`), and `source` (requested as `<name>.monitor`) is what a listener records to hear it. A **microphone** is a source other programs record from (`source`, requested as `<name>`), fed by whatever is routed to `sink` (requested as `<name>-feed`, a null sink the peer makes with it). The published names are the real ones (next bullets). So Meet's Chrome is given a microphone and a speaker like this: a `Virtual:meet-mic` (microphone) for Chrome to record from, a `Virtual:meet-speaker` (speaker) for Chrome to play to, and routes between them and the real devices or the other peers' devices. Both appear as `Device` entities, where Chrome's menu lists them by `description`.
- **A `Route` is a loopback**: audio flows from the source `from` into the sink `to` as long as the route is `active`. Deleting the route stops it. Writing `from` or `to` of a made route replaces the loopback. To hear Meet's participants in the listening peer: route `Virtual:meet-speaker.source` (its monitor) to the sink that peer records from; to speak into Meet: route the speaking peer's monitor to `Virtual:meet-mic.sink`.
- **Names are checked.** An entity name and the sink or source names are letters, digits, `_`, `.`, `-`. A route naming a device the server does not have is made and left `active` false with `error` saying which; it is tried again when the devices change (a virtual device made after the route appears), not on a clock. A failing server command puts its own words in `error`.
- **Made by one create or by prop writes.** As `graphlink-http`: the seat's door writes the props one by one; the props are kept and the entity is made once, on the first turn with no write to it. A `Virtual` is not writable after it is made (delete it and make another); a `Route`'s `from` and `to` are.
- **The names are the server's, not ours.** The names given to `module-null-sink` and `module-virtual-source` are requests: PulseAudio keeps them (a `Virtual:meet-out` speaker is the sink `meet-out` and the source `meet-out.monitor`), PipeWire's pulse layer may prefix them (a `Virtual:memo-voice` microphone is the source `output.memo-voice`, `pactl list short sources` shows it). So after loading, the peer finds what the server really made: the device whose `owner_module` is the index of the module it loaded (and the monitor of that sink), and `sink` and `source` of the `Virtual` show those real names (on PulseAudio `memo-voice`, on PipeWire `output.memo-voice`). They are null, and `active` is false, until the server announces the devices (its own events; no timer of ours). This real name is the one to give `PULSE_SOURCE` / `PULSE_SINK` and the one a `Device` entity is named by.
- **A route accepts either name.** `from` and `to` of a `Route` take a `Device` name, or the plain name given to a `Virtual` (`memo-voice`, `memo-voice-feed`, `meet-out.monitor`), which the peer resolves to the real one; a device that exists under exactly the given name wins. So a route written against the plain name works on PulseAudio and PipeWire alike.
- **Leaving, and the start after a kill.** On a graceful end (the seat's end of the rings gone, the parent gone) the peer unloads every module it loaded. A killed peer (`kill -9`) cannot, and its modules stay in the server. So every module the peer loads carries a marker in its arguments, `graphlink.audio=<ns>` (as a property of the sink, the source, or the loopback's stream: `sink_properties`, `source_properties`, `sink_input_properties`, next to the description, which stays what a program's menu shows), and at its start the peer unloads every module of the server whose arguments carry the marker of its `--ns`. It does not adopt them (the seat makes its entities again, and adopting would mean guessing which entity a module belonged to): the seat's `Virtual` and `Route` entities are loaded fresh, so a restart leaves no duplicates. Modules without the marker are never touched. Two peers on one server need different `--ns`.

## Pointing the other peers at a device

None of the three needs a change: all of them reach audio through ALSA programs, and the sound server's ALSA plugin names a device of the server by name through the environment of the program.

- **graphlink-voice** (`arecord -D <--device>`): start it with `--device pulse` and `PULSE_SOURCE=<source name>` in its environment. `PULSE_SOURCE` is any `Device` of kind `source`, e.g. a `Virtual` microphone's `source`, or a speaker's monitor to hear Chrome.
- **graphlink-speech** (`aplay -D <--device>`): `--device pulse` and `PULSE_SINK=<sink name>`; for Meet, its sink is a `Virtual` speaker's `sink` feeding a route to the microphone's `sink`, or simply `PULSE_SINK=<mic's sink>`.
- **Chrome** (graphlink-meet's host): the profile's microphone and speaker are chosen in Chrome by `description`, or with `PULSE_SOURCE` / `PULSE_SINK` in the environment Chrome starts with. Which of these graphlink-meet sets is its own page's business.
- The `pulse` (or `pipewire`) ALSA device needs `pipewire-alsa` (or `alsa-plugins`) installed on the machine; on the Legion PipeWire with `pipewire-pulse` runs and `pipewire-alsa` is being installed by the owner. Without it `arecord -D pulse` fails and the voice peer shows `error` with the reason. voice and speech read and play with `arecord` and `aplay`, no sound server of their own, and are not changed: their existing `--device` flag and the environment are enough.

Setting those variables belongs to whatever starts the peer (the seat's `peers` fact or the service file); the router does not start or move anyone else's streams, it makes the devices and the routes between them.

## The command line

```
graphlink-audio serve --peer audio --queue-bytes <n> --window <n> --stall-s <n> --reassembly-bytes <n>
```

| flag | default | why |
|---|---|---|
| `--peer` | none | the peer's name, the one name with no default |
| `--ns` | `audio` | the namespace |
| `--queue-bytes` `--window` `--stall-s` `--reassembly-bytes` | none | the four numbers of protocol v2 (docs/events-v2.md): the owner's, required |
| `--nap-ms` | 50 | the loop's nap; proposal, not approved |
| `--pactl` | `pactl` | the program, found on the `PATH` |
| `--token-file` | none | no token, no grants |
| `--die-with-parent` | off | end when the process that started the peer ends |

## Not built

- macOS (a sound server with virtual devices: BlackHole or a driver of ours).
- Setting a device's volume or mute from the seat (`Device` is a mirror).
- Per-program streams (`sink-input`s): which program plays where. Routes join devices, not programs; a program is pointed at a device by the environment above.
- Resampling, mixing or any processing of the sound: the server's loopback module does the carrying, the peer touches no samples.

Tests: `graphlink-audio/tests/router.rs` (a fake backend behind the `Sound` trait: the entity and route logic), `src/sound.rs` (canned `pactl` output), `tests/pulse.rs` (a real server, skipped when there is none).

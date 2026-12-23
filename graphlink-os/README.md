# graphlink-os

A reactive window of a host's OS onto a GraphLink seat, joined over shared memory: `Host`, `Cpu`, `Memory`, `Mount`, `Net` and `Process`, one entity per observed thing, published as it changes and retired when it is gone.

`graphlink-os serve` attaches the regions a seat made (the same rig as `graphlink-claude`, `graphlink-openai` and `graphlink-store-bridge`) and owns a namespace
(`os` by default). The observed entities are read-only. A `Process:<name>` is **writable**: creating the entity IS starting the program: the seat creates
`Process:<name>` with `{id, argv, cwd?, env_from?, stdin?, stdin_from?, stdout_to?, timeout_s?}` (argv only -- there is no shell), monitors it through
`pid`, `status`, `running`, `rc`, `started`, `finished`, `output`, `errors`, and controls it with `.stop`, `.signal = {id, sig}` and `.stdin = {id, text}`. While the program runs, `output`, `errors`, `rc` and `finished` are not published (the seat reads them as pending; `#meta` lists their names) and `wait_s`, its time limit in seconds, says how long to wait; they appear when it ends, and `wait_s` goes. A finished entity is kept `--keep-finished-s` (600) seconds, then it is gone. Each
write's receipt lands as `<verb>_result` on the same entity. A Process entity is ONE-SHOT: after its program exits (or times out) every further write is refused and the entity's `refused` prop says why; retire it and use a NEW `Process:<key>` for the next spawn. A process may pipe: `stdin_from = {process: <a finished Process's key>}` feeds its collected stdout,
or `{file: path}` feeds a file; `stdout_to: path` sends the output to a file. `env_from: {CHILD_VAR: ENV_VAR}` hands environment secrets to the program (read when
it starts, masked as `***` wherever they appear in the published output). `--out-cap <bytes>` (the owner's number, no default) is the most of one process's stdout
and stderr published (a longer output is cut in the middle and says so); `--max-jobs <n>` (32) bounds the managed processes; `--run-timeout-s <seconds>` (120)
SIGKILLs a process group past its time; `--keep-finished-s <seconds>` (600; 0 = for ever) retires a finished Process entity after the window. Nothing else is writable: every other write is refused.

```
graphlink-os serve --peer os --ns os.laptop --out-cap 1500 \
  --slots 8192 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000000 --depth 32 --nap-ms 1000
```

The namespace defaults to a **per-host** one (`os.<host>`): ownership is by namespace prefix, so several instances — on several machines — must own different
namespaces, and every id is built as `<ns>::<Class>:<key>`. See `docs/osgraph.md` in the babyseat repo for the design, the entity model and what is not built.

## Protocol v2 (opt-in, `docs/events-v2.md`)

Give the peer the four numbers of the link and it lists version 2 in its hello: `--queue-bytes <n>` (the bytes the ring may hold unsent before it stops encoding changes; they stay coalesced), `--window <n>` (the most unacknowledged nonempty frames; ACK-only frames do not count), `--stall-s <seconds>` (a seat that acknowledges no additional nonempty frames for that long while any remain outstanding is dropped as `overloaded` and the peer ends, so the seat that supervises it starts it again), `--reassembly-bytes <n>` (the most bytes of the seat's chunked values not yet whole). **All four or none**: none given is version 1 only, exactly as before; some but not all is an error naming the first missing one; there is no default for any of them (they are the owner's numbers). On a link that agrees version 2 the peer publishes what it owns as coalesced `val` events, only for what the seat subscribed to, reads what the seat sends from a replica, and acknowledges the frames it takes even when it has nothing to say; it makes no cell for the seat, and the seat's cell table is not needed (the peer attaches it only if the seat made it). Against a seat that speaks only version 1 the same peer falls back to the cell table. The code is `graphlink-shm/src/v2.rs` (`Side`), shared by every peer. Tests: `tests/peer_v2.rs`.

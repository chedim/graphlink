# graphlink-os

A reactive window of a host's OS (read-only, except its one open shell) onto a GraphLink seat, joined over shared memory.

`graphlink-os serve` attaches the regions a seat made (the same rig as `graphlink-claude`, `graphlink-openai` and `graphlink-store-bridge`) and owns a namespace
(`os` by default). It maps what the host is now — the host itself, its CPUs, memory, mounts (filesystems), network interfaces and processes — into one entity per
observed thing, and publishes only what changed (an unchanged cell keeps its revision); a thing that is gone is retired. It never reads the seat and refuses its
writes, except `Shell:main.cmd`: the host's ONE long-lived `bash` (state kept between lines, opened again by the next write if it died), whose output is published as `Shell:main.out/.err/.rc/.alive`.

```
graphlink-os serve --peer os --ns os.laptop \
  --slots 8192 --key-cap 128 --val-cap 4096 --epoch 1 --spins 1000000 --depth 32 --nap-ms 1000
```

The namespace defaults to a **per-host** one (`os.<host>`): ownership is by namespace prefix, so several instances — on several machines — must own different
namespaces, and every id is built as `<ns>::<Class>:<key>`. See `docs/osgraph.md` in the babyseat repo for the design, the entity model and what is not built.

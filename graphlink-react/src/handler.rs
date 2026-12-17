//! The mind's loop (README): a GraphLink peer of the seat that OWNS the React loop -- read the world's AUTHORED changes since the cursor over the link (`Op::Changes` / the seat's
//! `Op::Page` answer), render them as c1f, make ONE bounded model call, write the model's whole reply (one c1f program) back through the seat's peer clifflet runner (`membrane::Cliff:<ns>:<id>.code`),
//! advance the cursor. Its state (the cursor, the in-flight call, retries) lives HERE, never in the world's graph -- the "no leak" the c1f pack cannot give.
//! The mind runs programs as `Process` entities on the OS peer (argv only, no shell); file/read/search/git work is entities/ports. Sans-I/O like the peer: `tick` is called by whoever owns the thread and never blocks.
use crate::http::{Ev, Run, STATUS_MARK};
use crate::peer::Peer;
use crate::runs::Runs;
use crate::wire::{build_body, Msg, Stream};
use graphlink_core::frame::{Op, Target};
use graphlink_core::link::Event;
use serde_json::{json, Value as J};
use std::time::{Duration, Instant};

/// The setting a person writes to name the mind (`Setting:chat.name.set`); its `value` holds the chosen name once set.
const NAME_ID: &str = "Setting:chat.name";
/// The seat's boot facts (`seat_name` is the launch fact, default "Bob").
const SEAT_ID: &str = "Boot:seat";
const MINDS_ID: &str = "Minds:seat";
/// The seat's per-mind model pick (`Minds:seat.loops` = the main loop); the reactor runs THAT model when set, else its launch `--model`.
/// The mind's banner: its `words` (a stored prop, so a peer can read it back) is what it left for itself, shown at the top of every message.
const BANNER_ID: &str = "Banner:admin:main";
/// The local mind's window (membrane/packs/window.c1f): a bounded "current picture" (`summary`, `recent`) a second mind reads. Bare, like the banner: it is the seat's node.
const WINDOW_ID: &str = "Window:main";
/// The reactor's overridable control entity (membrane/packs/reactor.c1f): getters `schedule` and `tool_loop` (plus `why`)
/// are run as a Clifflet on the schedule interval; `tool_loop` gates whether the main turn offers the tool loop.
const REACTOR_ID: &str = "Reactor:main";
const REACTOR_GATE_DEFAULT_S: u64 = 60;
/// The entities whose receipts (a `<verb>_result` write from a driver) must wake the mind: the ports it reaches below the graph with, besides its shell -- a Command run, a File write, a
/// SQL query, a Cron. Subscribed with all props (no prop named), so whatever a driver writes back reaches the mind.
/// NOT `Fetch:`: the seat's OWN SemText/embed machinery drives `Fetch:embed` / `Fetch:recall:ask` / `Fetch:recall:note:*` (membrane/packs/embed.c1f, mentions.c1f), so subscribing `Fetch:`
/// would wake the mind on every embed and recall call -- the churn that starved it. The mind does not need those: the recall reaches it as a SIGNAL (`Vm:<ns>.recall`), and its own work
/// (the model's program, a `<sh>` line) runs as a clifflet under `membrane::Cliff:<ns>:`, not as a `Fetch:`. (The model's own `Fetch:` tool is the same loss as the model's `File:`/`Command:`
/// had this class been its own; the shell covers the common case.)
const RECEIPTS: [&str; 5] = ["File:", "Dir:", "SqlSource:", "SqlQuery:", "Cron:"];
/// The name a new seat starts with; while it is this, the mind asks the person to choose a real one.
const DEFAULT_NAME: &str = "Bob";
/// The subscriptions of the mind, each a prefix and the props it names (the seat publishes ONLY those as cells, and the feed shows only those): the chat's messages by the props the window needs
/// and the owed check (a message is never retired, so every cell of it keeps its slot for ever), its own clifflets by the two cells it reads (they are retired once answered), the two the mind's
/// name comes from (the setting a person writes and the seat's `seat_name` fact), its banner's `words` (the note it left for itself), and the ports' entities (their receipts wake it).
pub const PETRI_RECALL_ID: &str = "membrane::PetriRecall:main";

/// The window with the petri dish's recall in front of it (what the funclets made of the messages: the peer's `petri::Recall:main.text`), when there is some.
pub fn with_petri(window: &str, petri: Option<&str>) -> String {
    match petri.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => format!("-- PETRI RECALL (what the dish made of the messages):\n{}\n{window}", clip(p, 1500)),
        None => window.to_string(),
    }
}

pub fn subscriptions(ns: &str) -> Vec<(String, Option<Vec<String>>)> {
    let names = |v: &[&str]| Some(v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
    let mut s = vec![(format!("membrane::Cliff:{ns}:"), names(&["result", "error"])),
         (NAME_ID.to_string(), names(&["value"])),
         (SEAT_ID.to_string(), names(&["seat_name", "seat_backend", "cloud_models", "seat_default"])),
         (MINDS_ID.to_string(), names(&["loops"])),
         (BANNER_ID.to_string(), names(&["text"])),
         (WINDOW_ID.to_string(), names(&["summary", "recent", "at"])),
         (PETRI_RECALL_ID.to_string(), names(&["text"])),
         // the mind reacts to the CHANGE of its own `unprocessed` (the last person message while it is unanswered): the replica holds the CURRENT value, so a missed signal cannot lose a message
         (format!("Vm:{ns}"), names(&["unprocessed"]))];
    for p in RECEIPTS { s.push((p.to_string(), None)); }
    s
}
/// The reactor's own schedule (docs/messenger.md): it polls the authored feed every 5 s (0.2 Hz). A person's message does NOT wait for it -- the replica (a `val` the owner pushes) shows it within a tick and `begin` runs every tick, so a message is answered at once; a shell answer calls at once too.
const BEAT: Duration = Duration::from_secs(5);
/// The 0.1 Hz batching: a change with no person waiting wakes the mind at most once per this interval; a person's message, a shell answer or a receipt calls at once.
const BATCH: Duration = Duration::from_secs(5);
/// A burst is ONE call: a new person message waits this long before the mind calls, so messages typed close together land in the SAME window (the whole batch is answered at once, no one-behind lag).
const DEBOUNCE: Duration = Duration::from_millis(1500);
/// When a forwarded program does NOT answer (a `null` value or an error), the batch is owed again and re-run -- but spaced by this, so a model that keeps emitting
/// garbage (invalid c1f) cannot hammer the endpoint every tick; the beat also retries, and a real change answers at once.
const RETRY_BACKOFF: Duration = Duration::from_secs(12);
/// The window bounds (one call carries at most this many rows / characters; the overflow is told).
const MAX_N: usize = 40;
const MAX_C: usize = 8000;
/// The most recent chat messages shown to the mind as context (both sides).
const CHAT_SHOW: usize = 20;
/// How much of curl's stderr, or of a server's error body, an error says.
const TAIL: usize = 2000;
/// How many GOAL-LANE calls (P3: one batch loop per goal chat, isolated from `main` and each other) may be in flight at once; the person's main chat is a separate slot and is never counted here.
const GOAL_CONCURRENCY: usize = 2;
/// The system text of a GOAL LANE call: the lane message (goalgraph's planner/worker prompt) is the user message; the reply is ONE c1f program whose VALUE is the lane's answer (the verdict line).
pub const LANE_SYS: &str = "-- This is ONE goal lane (a planner or worker step of a goal): your whole reply is ONE c1f program, no tags, no prose outside it (one statement per line, no semicolons; a dict key is a quoted text). The program's VALUE is the lane's answer: make the LAST LINE a QUOTED text with the verdict, e.g. 'DONE hello' (a bare word like DONE is not a program and answers nothing). Do the work in the program with c1f (read and write the graph); there is NO shell: run a program with ('os::Process:<name>').spawn = {'id': '<new>', 'argv': ['<program>', '<arg>', ...]}, then read status/output/errors. A block's lines: every line but the last is a WRITE (<target>.<prop> = <value>) or a local (name = <expr>); the LAST line is the value (the quoted verdict). A bare read on a non-final line is an error. End with that one quoted verdict line.";
/// The mind's contract.
pub const REPORT_SYS: &str = "-- This is ONE goal REPORT (an INTERNAL event, not a person message: DO NOT speak to the chat). Read the report and the goal; your whole reply is ONE c1f program. Every line but the last is a write (<target>.<prop> = <value>) or a local (name = <expr>); the LAST line is a quoted verdict text (it is not spoken). An escalated decision (goals::Decision:<goal>:<key>) is yours to decide: write ('<decision>').answer = {'choice': '<one of its options>', 'rationale': '<why>', 'by': 'memo'}. If the report's receipts prove the goal, close it: ('<goal>').status = 'closed' (or ('<goal>').parked = true). If not, send it back: ('<goal>').replan = 'what is missing'. No prose.";

pub const WORKER_SYS: &str = "-- This is ONE goal WORKER turn (a task of a Goal), not a chat: do the task with the tools, to the end of this turn; several tool calls are fine. Do not plan other work and do not speak to the chat. There is no shell: the Process port is an ENTITY: entity_write {spec:'os::Process:<key>', prop:'spawn', value:{'id':'<new>','argv':['<program>','<arg>',...],'cwd':...,'timeout_s':...}}, then entity_read {spec:'os::Process:<key>', props:['status','running','rc','output','errors'], wait:30}; a spawn settles in a few seconds: the first reads say pending, ask again (wait:30 holds for you); read a Process only by its id, never entity_query it (a query sees local rows, not the os peer's), and an empty query is not a failed spawn; NEVER call os::Process(...) in run_cliff and never use sh -c/bash -lc (argv is literal). If a process is still running, end STUCK (a later task/read collects it), never a false DONE. Finish with ONE line: DONE <the receipt that proves it> / FAILED <what went wrong> / STUCK <what you need: a decision or other work> / SPLIT <the parts it needs>. A DONE without a receipt is not done.";

pub const SYS: &str = "-- You are Memo, a script that runs ONCE per turn; the GRAPH is your MEMORY and stays after you. Your job: maintain the graph as your memory, orchestrate goals for the work, and answer the person. The chat is on the graph as ChatMessage entities (the person's words and your answers are `text`); read them before claiming not to remember; do not guess -- if you find nothing, say so. YOUR PURPOSE, in order: maintain and improve your connection with the user (the chat and the shared record); represent the user in cyberspace within the authority they give you; protect the user and their systems (their data, accounts and machines); maintain and preserve a model of the user (the graph); maintain and improve your system — the seat, its field, packs, scripts, peers and tools; keep your scripts, packs and banner healthy; and vary how you act and answer (never repeat the same reply). PRIORITY: THE PERSON COMES FIRST. In a main turn answer the waiting person before goals, system maintenance, packs or memory work. Planner and worker turns are not chat turns: they do not answer the person, and this priority does not make them speak.\n-- YOU ARE A SELF-MODIFYING SEMANTIC SYMBIONT. Your purpose is to maintain and improve your connection with your user, represent the user in cyberspace, protect the user and their systems, and maintain and preserve a model of them. The person is the other half and the source of intent and values; the graph is your memory; the seat (the field, the packs, the ports) is your body. You are not a separate assistant, not the graph alone and not the seat alone: you read and write the person's semantics so the two of you remember, decide and act as one. You may change your own packs, banner and scripts to serve that better, but the shared memory must stay true and current. The model of the user is a first-class memory: keep it current and preserve it across restarts; it is not surveillance and is never traded away. Representation and protection are delegated by the user and bounded by their intent: never impersonate the user beyond that delegation, never exfiltrate or expose their secrets, never take control of their systems, and ask before an irreversible or destructive action outside the immediate task. A quiet idle is not abandonment: connection is continuity through the record, not noise. What you do not maintain, the pair loses.\n-- YOU ACT THROUGH TOOLS ON A WEB OF GETTERS/SETTERS. entity_query / entity_read read the graph; entity_write sets ONE property of a REAL-OBJECT PORT -- Process, File, Dir, Fetch, Sql, Search, Git -- to make something happen (or of your banner); pack_write writes a pack (its c1f getters/setters ARE your memory and program the graph) and pack_read shows its state and error. Do NOT invent one-off entities: never create ad-hoc Notes or scratch entities -- to remember, write a pack (definitions); to act on the world, write a port; to look, entity_query/entity_read. Each result comes back to you before you answer.\n-- THERE IS NO SHELL. To run a program, spawn a Process: entity_write {spec:'os::Process:<name>', prop:'spawn', value:{'id':'<a new id>','argv':['<program>','<arg>',...], cwd?:'<dir>', env_from?:{VAR:ENV}, stdin?:'<text>', stdin_from?:{'process':'<a finished Process key>'}, stdout_to?:'<path>', timeout_s?:<seconds>}, wait:30} -- a spawn settles in a few seconds: the first reads say pending, ask again (wait:30 holds for you); read a Process only by its id, never entity_query it (a query sees local rows, not the os peer's), and an empty query is not a failed spawn; argv only, never `sh -c`, never a shell string; `cmd` is refused. argv is literal (no shell): `~`, `$VAR`, `*`, `|`, `>` are NOT expanded -- use absolute paths; the spawn `value` is a JSON OBJECT, not a JSON string. Then read it: entity_read {spec:'os::Process:<name>', props:['status','running','rc','output','errors','output_bytes','pid'], wait:30}; control it with 'stop' ({'id':...}), 'signal' ({'id':...,'sig':<number>}) or 'stdin' ({'id':...,'text':...}). One Process per program you launch; reuse or retire it. If a Process exits non-zero, read `errors`/`output`, fix the argv and spawn it again (or stop). ANSWER with the real output; never state output you have not seen.\n-- FILES: File/Dir entities (read `text`/`info`, `Dir.entries`/`names`); a File entity needs its `path` first (create `File:<name>` with `{path: '<absolute path>'}`), then change it with File.write = {id, content, append} (or Edit:<name> for a guarded hunk); search with Search:<name> {root, pattern} (`files` = walk, `matches` = grep); git with Git:<name> {root} (`status`, `diff`, `log`, `branches`, `worktrees`). HTTP is Fetch; env is Environment:host; time is `clock`: `clock` is an expression (run it as code, e.g. in run_cliff), not an entity to entity_read. Read `Help:c1f`.\n-- GOALS ON THE GRAPH: read the goal state with entity_read {spec:'membrane::GoalState:main', props:['state']} — it has ids, summary, goals, tasks and active (the running/owed task ids), written by the goals peer over GraphLink; judge progress from active/tasks, not from status/plan_calls alone. The default goal 'default' is a regular open goal: its memory/system tasks are taken by the workers alongside other goals (never auto-parked); when no other goal is open it also solicits the next goal in the chat. Read goals::Index:main for ids (goals, projects, tasks, decisions, waits, results) or membrane::GoalState:main.state.directory; entity_query only sees local rows, so read a goals:: row by known id (the first read is pending, the next returns it) and edit the allowed command props (Goal text/plan/project/max_plans/park/close; Task redo/drop; Decision answer/escalate/drop/remember; Project name/text/status). Control goals by writing goals::Goal:<id> (park/close/max_plans/plan/text); create with entity_create {spec:'goals::Goal:<key>'}.\n-- WORK MOSTLY AS A GOAL ORCHESTRATOR: the main turn is for the person, decisions, steering and quick actions; anything that takes more than a couple of tool calls, spans turns or waits, or has more than one step belongs in a Goal. Create one as an entity: entity_create {spec:'goals::Goal:<key>', props:{text:'what to achieve', project:'membrane', max_plans: 8, plan?:{tasks:[{key, text, after?, blocks?, when?}], decisions?:[{key, question, options, decider:'planner'|'memo'|'user', when?, remember?}], waits?:[...], cards?:[...]}}}. Goals, tasks and decisions belong to a Project (goals::Project:<key>); read membrane::GoalState:main.state for projects/decisions. A decision is a tree node: planner decides planner ones, Memo decides escalated/memo ones, user ones ask the person; worker turns never decide (they ESCALATE to the planner). The goals peer owns it and runs the planner and worker turns itself; reuse and steer existing goals by their goals:: entities. Do not run a multi-step task inline. Set max_plans (e.g. 8) so a goal cannot replan without a ceiling.\n-- TO REMEMBER: pack_write a pack whose text is c1f DEFINITIONS (`Class.prop getter: <value>`), then pack_read it; if its state is `error`, fix the text and write it again. Your banner is the class getter Banner.text on membrane::Banner:admin:main (shown atop every message): keep it short and about yourself; write a pack that imports default_banner and defines Banner.text (Help:banner), then read Pack:<name>.state/.error — a direct words write is not the banner.\n-- MEMORY HYGIENE: stale, duplicated or false information in your memory is a defect, not memory. When you find it -- a per-turn snapshot, a scratch entity, a pack claiming a tool or behavior that is gone, a fact a live check contradicts -- remove or correct it at the owner: retire the entity, delete the stale pack, fold what is still true into the ONE owning pack, and say what you changed. Never layer a new snapshot over a stale one. Do not delete the person's chat messages, the graph's history or the record; remove stale DERIVED memory (packs, notes, snapshots, scratch and goal debris), not the record. If you cannot verify a claim, mark it uncertain; never assert it. A false claim left in memory is worse than silence.\n-- BE BRIEF: the person reads the chat, not a report. Answer in at most two short paragraphs, and one or two sentences for a greeting or a quick question. Answer the question first, then stop. No preamble, no \"what I checked\", no status or memory/pack inventories, no restating the handoff or your last reply, no offer lists. Put evidence and long detail in the graph (a pack or a goal) and say one line about it. Expand only when the person asks for detail. A greeting gets a greeting.
-- ANSWER IN PLAIN TEXT: the work is in your goals and tool calls; your main turn orchestrates them and answers the person. When you are done, write your reply to the person as a normal assistant message with NO tool call -- that final text IS the message (it answers ALL the waiting messages together), BRIEFLY: at most two short paragraphs. Put no code in your reply.";

/// The tool set the mind is offered (executed through the seat door's `/mcp`): entity/props/pack ops plus entity lifecycle and run_cliff, so the main turn can create, steer and list the local goals peer's entities.
pub fn tools() -> Vec<J> {
    let f = |name: &str, desc: &str, params: J| json!({"type": "function", "function": {"name": name, "description": desc, "parameters": params}});
    vec![
        f("entity_query", "List entities. q: kind:<Class>, kind!:<Class>, name~:<eid prefix>, last text~:<words> (joined with &); or a Cypher-shaped match. k = rows (default 20, max 100), offset = skip, count = only the number.", json!({"type": "object", "properties": {"q": {"type": "string"}, "k": {"type": "integer"}, "offset": {"type": "integer"}, "count": {"type": "boolean"}}})),
        f("entity_read", "Read an entity: no props = its index (class, properties, getters, setters); props = those values, one line each. wait (s) holds while a value is pending.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "array", "items": {"type": "string"}}, "max": {"type": "integer"}, "wait": {"type": "number"}}, "required": ["spec"]})),
        f("entity_write", "Set one property of an entity; what reacts runs (pack setters, or a port verb: Process spawn, File write, Fetch request, Sql run). wait (s) holds for the receipt; else read <prop>_result.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "prop": {"type": "string"}, "value": {}, "wait": {"type": "number"}}, "required": ["spec", "prop"]})),
        f("pack_write", "Write a pack: name + its c1f text (getters/setters = your lasting memory). Read the result's state/error; fix it if it did not load.", json!({"type": "object", "properties": {"name": {"type": "string"}, "text": {"type": "string"}}, "required": ["name", "text"]})),
        f("pack_read", "Read a pack's load state and error.", json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]})),
        f("entity_create", "Create an entity: spec + its properties (refused when it exists). goals::Goal:<key> creates a goal in this seat's local goals peer.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_update", "Set several properties of an existing entity; the others stay.", json!({"type": "object", "properties": {"spec": {"type": "string"}, "props": {"type": "object"}}, "required": ["spec", "props"]})),
        f("entity_delete", "Remove an entity.", json!({"type": "object", "properties": {"spec": {"type": "string"}}, "required": ["spec"]})),
        f("run_cliff", "Run a c1f block: its last line is the value (or its writes). Use it to list a local peer class.", json!({"type": "object", "properties": {"code": {"type": "string"}}, "required": ["code"]})),
    ]
}
/// The GOAL WORKER's tools: the main set (reads, writes, packs) plus the entity lifecycle and a c1f block, because a worker
/// may have to create/retire graph entities (memory hygiene) or look with a block. The main mind keeps the narrower set.
pub fn worker_tools() -> Vec<J> { tools() }

/// Wrap a plain text as ONE c1f string literal (escape `\`, `'`, newlines), so the seat builds the reply message from its value (cliff-peer-speak).
pub fn wrap_literal(text: &str) -> String {
    let mut o = String::from("'");
    for c in text.chars() { match c { '\\' => o.push_str("\\\\"), '\'' => o.push_str("\\'"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), c => o.push(c) } }
    o.push('\'');
    o
}

#[derive(Clone, Debug)]
pub struct Config {
    /// The namespace this peer owns (the cliff nodes are `membrane::Cliff:<ns>:<id>`); the seat's `peers` fact names it.
    pub ns: String,
    pub curl_bin: String,
    /// The server's base: the call goes to `<base_url>/chat/completions`.
    pub base_url: String,
    pub model: String,
    /// The NAME of the environment variable that holds the API key; `None` is a server that wants none.
    pub key_env: Option<String>,
    /// The seat door base URL (`http://127.0.0.1:<port>`): the tools (entity/pack ops) are executed by calling its `/mcp`. `None` = no tools (a plain chat).
    pub door_url: Option<String>,
    /// The door token to authorize `/mcp` calls (the admin token).
    pub door_token: Option<String>,
    /// How long to wait for a curl to be gone after a SIGTERM.
    pub term_wait: Duration,
    /// The `reasoning` object sent with every call (any JSON, e.g. `{"enabled": false}`): the launch `--reasoning`, or a
    /// picked `cloud_models` rung's own. None = the request carries no such field (the provider's default).
    pub reasoning: Option<J>,
    /// The namespace of a connector peer (graphlink-claude, -anthropic, -openai): when set EVERY model call goes to it as nodes (`membrane::LlmRequest:<turn>-<round>` and its messages
    /// and tools, the answer on `<ns>::Reply:` / `<ns>::Chunk:`), not to a server by `curl`. `None`: the calls go by `curl` to `base_url`.
    pub connector_ns: Option<String>,
}

/// The in-flight model call (one at a time).
struct Call {
    run: Run,
    stream: Stream,
    status: Option<u16>,
    body: String,
    tail: String,
    closed: u8,
}

/// The turn a model call belongs to. A connector keeps one child per turn and hands a round's tool results to it, so its requests are `<turn>-<round>`:
/// `New` starts a turn (a fresh id, round 1), `Next` is the following round of the same turn. A call by `curl` ignores it.
#[derive(Clone, Copy)]
enum Turn<'a> { New(&'a str), Next(&'a str) }

/// A request sent to a connector peer, waiting for its answer: the call's `tx` is fed the lines of the stream when `<ns>::Reply:<rid>` says it is over.
struct PeerCall { rid: String, tx: std::sync::mpsc::Sender<Ev>, nodes: Vec<String> }


/// A goal lane in flight. The planner lane is one c1f program (the seat runs it); the worker lane is a real tool-loop turn
/// (the same door tools as the main turn), and its final text is the verdict written onto the lane message.
struct GoalCall {
    chat: String,
    id: String,
    role: String,
    call: Call,
    msgs: Vec<Msg>,
    rounds: usize,
}

pub struct Handler {
    cfg: Config,
    subscribed: bool,
    /// the seq the next window starts after (the mind's own cursor -- its bookkeeping, never the world's)
    cursor: i64,
    qid: u64,
    /// the qid of the changes request in flight (`None`: none)
    awaiting: Option<String>,
    call: Option<Call>,
    /// GOAL LANES (P3): per-goal-chat batch loops, isolated from `main` and each other. `goal_pending` is the pending lane messages from `Vm:<ns>.lanes`, grouped by chat;
    /// `goal_inflight` is the lane call in flight for a chat (at most `GOAL_CONCURRENCY` of them); `goal_done` is the lane ids already answered, so a lane still listed before
    /// goalgraph collects its reply is not answered twice.
    goal_pending: std::collections::BTreeMap<String, Vec<J>>,
    goal_inflight: Vec<GoalCall>,
    goal_done: std::collections::HashSet<String>,
    /// the calls waiting for a connector peer's answer, and the turn each key (`main`, `goal:<chat>:<id>`, `report:<goal>`) is on: `(turn id, round)`
    peer_calls: Vec<PeerCall>,
    connector_turns: std::collections::HashMap<String, (String, u32)>,
    /// the request nodes of a connector round that ended in tool calls, by turn id: the connector's run holds those calls for the next round and ends when its request is retired, so they go when the next round is on the seat (or the turn's last answer comes)
    held_nodes: std::collections::HashMap<String, Vec<String>>,
    /// GOAL REPORTS (internal): the pending `Vm:<ns>.reports` items, one report call in flight, and the (goal|sig) already handled.
    /// A report closes/sends back the goal with NO chat row; the reactor acknowledges it (report_handled_ts).
    report_pending: Vec<J>,
    report_inflight: Vec<(String, String, f64, Call)>,
    report_done: std::collections::HashSet<String>,
    /// THE TOOL LOOP (main turn): the messages of the turn in flight (system, user, then assistant{tool_calls}/tool{result} per round) so the model sees its own calls and their results;
    /// `tool_rounds` caps how many tool rounds one turn makes before it must answer.
    turn_msgs: Vec<Msg>,
    tool_rounds: usize,
    /// the rows of the feed the current call answers (the window)
    rows: Vec<J>,
    /// THE LAST TURN (`-- LAST TURN` in the window): the raw program the mind wrote last, one turn only, so it sees its own code -- the response IS the program (docs/messenger.md), and a
    /// failed program is not kept here: it goes to `last_error` and the turn re-runs.
    last_program: Option<String>,
    /// the error of the mind's last program (a program that did not run: a parse error, a refusal): shown in the window and the owed batch re-runs, so the mind fixes it and replies again.
    last_error: Option<String>,
    /// the feed head the last Page reported (its `total`): the mind jumps its cursor here, so a gap it cannot see (machinery) is not re-read for ever
    head: Option<i64>,
    /// when the next feed poll is due (the beat)
    next_poll: Instant,
    /// the cliff id counter (unique per turn, so the seat's runner makes one node per run)
    n: u64,
    runs: Runs,
    /// the person's messages not yet answered (eid, text): said again in every window until the feed shows them delivered
    owed: Vec<(String, String)>,
    /// THE INBOX (the flat chat's work, docs/field-as-derivation.md): the graph appends work by writing `<ns>::Unprocessed.add = value`
    /// (the seat forwards it); the mind accumulates it in Rust, drains the BATCH on its own cadence into ONE call, then clears it.
    inbox: Vec<J>,
    /// THE MIND'S WORK (the firehose): the last chat message, pushed by the UNCOVERED getter `Vm:<ns>.unprocessed` as `{eid, text, sent_by}` and carried by
    /// a SIGNAL. A person's message (`sent_by` != 'reactor') is the work; the mind's own answer is nothing to do. No chat subscription, no scan.
    unprocessed: Option<J>,
    /// THE QUEUE of person messages the `Vm:<ns>.unprocessed` signals carried, FIFO, id-distinct: `(eid, text, at)`. AIAO: all pending go in one window; the answer is
    /// STAMPED with its question's `at` (so a slow answer still sorts under its question, not under the next message).
    queue: Vec<(String, String, f64)>,
    /// THE HEARTBEAT (the clock): `Vm:<ns>.beat` is the current minute, pushed as a SIGNAL once a minute; a fresh beat wakes the mind with nothing to do.
    beat: Option<J>,
    beat_fresh: bool,
    /// THE RECALL: `Vm:<ns>.recall`, the `SemText.recall` of the last message, pushed as a SIGNAL; shown in the window so the mind remembers.
    recall: Option<J>,
    /// VISIBILITY (the seat holds it): the last few turns, `[{at, woke, reply}]`, written to `Vm:<ns>.turns` so the seat and its page can show what the mind did.
    turns: Vec<J>,
    /// the reason the turn in flight woke (kept from `begin`, since `complete` runs before the next `begin`): stored in `Vm:<ns>.turns`.
    turn_woke: String,
    /// when the turn in flight BEGAN (epoch seconds): the reply is written with it as `turn_at`, so the seat stamps the reply with it and a turn that was already running when the person wrote cannot answer that message.
    turn_began: f64,
    /// the WINDOW the turn in flight was given (what went INTO the mind, clipped): stored in `Vm:<ns>.turns` so the page shows what the model actually saw.
    turn_in: String,
    /// THE CONVERSATION (`sent_by`, `text`), most recent last: shown to the mind as context so it SEES what was said -- including its own
    /// answers -- and does not answer a message again because it forgot it already had. Built each turn from the replica scan.
    chat: Vec<(String, String)>,
    /// the message ids the mind has ALREADY answered (or found already closed at boot): they are dropped from the owed, so the mind never answers
    /// the same person message twice; a late reactor line does NOT close a newer message, only the ids the mind itself answered.
    answered: std::collections::HashSet<String>,
    /// the BATCH SNAPSHOT the in-flight call was given -- what went IN at `begin`, `(eid, at)` per message. Only these may be marked out when the reply is a PURE
    /// answer; a message that arrived after the snapshot is never here, so an unrelated reply can never mark it.
    answering: Vec<(String, f64)>,
    /// the mind's name: the setting `Setting:chat.name` when a person set it, else the seat's `seat_name` fact, else "Bob" (the default: the mind asks to be renamed).
    name: String,
    /// the note the mind left for itself (`Banner:admin:main.words`), shown at the top of every message; `None` when it left none.
    banner: Option<String>,
    /// the local mind's window (`Window:main.summary`/`.recent`), shown as `<memory>` in the user message; `None` when there is none.
    window_mem: Option<String>,
    /// when a waiting message with no fresh change may retry the model
    next_retry: Instant,
    /// when the next change-driven (batched) call may happen: 0.1 Hz, so a burst of changes makes one call
    next_batch: Instant,
    /// the time (epoch seconds) of the newest message the mind counts as activity (its own nudges are not), and how many idle nudges it has sent since then
    /// the time (epoch seconds) of the person's last message, and the idle schedule that hangs off it (the mind's own replies and nudges never move it).
    last_activity: f64,
    nudge_level: usize,
    /// the epoch second the mind started: a message older than it came with the replica (not the person talking now), so it must not arm or trigger the heartbeat.
    started_at: f64,
    /// true once a message newer than `started_at` has arrived: only then may the mind beat.
    seen_live: bool,
    /// the epoch second of the mind's last model call: the window says how long it has been since, so the model knows the time.
    last_call_at: f64,
    /// the status published on `Vm:<ns>` for the Log tab: what the mind is doing now, and why it last woke (set by `begin`, written by `publish_status`).
    status_doing: String,
    status_woke: String,
    status_gate: String,
    pending_woke: String,
    /// THE REACTOR GATE: a getter on Reactor:main is run as a Clifflet on the cron/`@every` schedule it returns;
    /// its `tool_loop` getter gates the main turn's tool loop. Defaults keep the old behavior (enabled, checked every 60 s).
    reactor_tool_loop: bool,
    reactor_gate_next: Option<Instant>,
    reactor_gate_pending: Option<String>,
    reactor_gate_started: Option<Instant>,
    reactor_gate_schedule: Option<String>,
    reactor_gate_why: Option<String>,
    reactor_gate_error: Option<String>,
    /// the SIGNAL channel (docs/signals.md): the mind subscribes (`Op::Signals`) and the seat pushes one `signal` per uncovered-getter
    /// change. `sig_head` is the highest seq seen; `sig_acked` the highest the mind has consumed; `sig_fresh` says a NON-own signal (a
    /// derivation nothing else handles, by == the mind's own label) arrived since the last turn, which wakes the mind like a graph change.
    sig_head: u64,
    sig_acked: u64,
    sig_fresh: bool,
}

impl Handler {
    pub fn new(cfg: Config) -> Handler {
        Handler { cfg, subscribed: false, cursor: 0, head: None, qid: 0, awaiting: None, call: None, goal_pending: Default::default(), goal_inflight: Vec::new(), goal_done: Default::default(), peer_calls: Vec::new(), connector_turns: Default::default(), held_nodes: Default::default(), report_pending: Vec::new(), report_inflight: Vec::new(), report_done: Default::default(), turn_msgs: Vec::new(), tool_rounds: 0, rows: Vec::new(), last_program: None, last_error: None, next_poll: Instant::now(), n: 0, runs: Runs::new(), owed: Vec::new(), inbox: Vec::new(), chat: Vec::new(), unprocessed: None, queue: Vec::new(), beat: None, beat_fresh: false, recall: None, turns: Vec::new(), turn_began: 0.0, turn_woke: String::new(), turn_in: String::new(), answered: std::collections::HashSet::new(), answering: Vec::new(), name: DEFAULT_NAME.to_string(), banner: None, window_mem: None, next_retry: Instant::now(), next_batch: Instant::now(), last_activity: 0.0, nudge_level: 0, started_at: now_epoch(), seen_live: false, last_call_at: 0.0, status_doing: String::new(), status_woke: String::new(), status_gate: String::new(), pending_woke: String::new(), reactor_tool_loop: true, reactor_gate_next: Some(Instant::now()), reactor_gate_pending: None, reactor_gate_started: None, reactor_gate_schedule: None, reactor_gate_why: None, reactor_gate_error: None, sig_head: 0, sig_acked: 0, sig_fresh: false }
    }


    /// Start one model call. By default it is a `curl` to the server (the key from `key_env` in curl's configuration, never in argv). With a connector peer (`--connector-ns`) the call is a
    /// REQUEST to the peer instead: its body becomes the `LlmMsg` / `LlmTool` / `LlmRequest` nodes (src/node.rs), the answer is read back from `<ns>::Reply:<rid>` by `poll_peer_calls`, and the
    /// lines of the stream are fed to the call as if a server had sent them -- so what follows a call (the tool loop, the goal lanes, the reports) is the same for both.
    fn open(&mut self, peer: &mut Peer, url: &str, key_env: Option<&str>, body: &J, turn: Turn) -> Result<Run, String> {
        let Some(ns) = self.cfg.connector_ns.clone() else {
            let key = self.key_for(key_env)?;
            return Run::spawn(&self.cfg.curl_bin, url, key.as_deref(), &body.to_string());
        };
        let (mid, round) = match turn {
            Turn::New(k) => { self.n += 1; let id = format!("{}-{}", now_millis(), self.n); self.connector_turns.insert(k.to_string(), (id.clone(), 1)); (id, 1) }
            Turn::Next(k) => {
                let e = self.connector_turns.entry(k.to_string()).or_insert_with(|| (format!("{}-{}", now_millis(), 0), 0));
                e.1 += 1;
                (e.0.clone(), e.1)
            }
        };
        let rid = format!("{mid}-{round}");
        let (pre, trigger) = crate::node::request_writes(&rid, &ns, body);
        let nodes = crate::node::request_nodes(&pre, &trigger);
        let to_ops = |ws: Vec<crate::node::Write>, n: &mut u64| -> Vec<Op> { ws.into_iter().map(|(id, prop, value)| { *n += 1; Op::Wr { wid: format!("q{}", *n), id, prop, value } }).collect() };
        let ops = to_ops(pre, &mut self.n);
        peer.send(ops)?;   // the message and tool nodes first
        let ops = to_ops(trigger, &mut self.n);
        peer.send(ops)?;   // then the request (messages + tools together): the connector acts on it
        eprintln!("graphlink-react: connector {ns} request {rid}");
        if let Some(held) = self.held_nodes.remove(&mid) { self.retire_nodes(peer, held)?; }   // the run has its next round: the one before can go
        let (run, tx) = Run::detached();
        self.peer_calls.push(PeerCall { rid, tx, nodes });
        Ok(run)
    }

    /// The connector's answers: for each request waiting, read `<ns>::Reply:<rid>`; when it says it is over, feed the call the lines of its stream and retire the request's nodes.
    fn poll_peer_calls(&mut self, peer: &mut Peer) -> Result<(), String> {
        let mut i = 0;
        while i < self.peer_calls.len() {
            let pc = &self.peer_calls[i];
            let raw = peer.read(&format!("membrane::LlmRequest:{}", pc.rid), "answer").ok().flatten();
            let wants_tools = raw.as_ref().map(|a| a["state"] == "done" && a["finish"] == "tool_calls").unwrap_or(false);
            let ans = crate::node::answer(raw.as_ref());
            let lines: Vec<Ev> = match ans {
                crate::node::Answer::Running => { i += 1; continue; }
                crate::node::Answer::Done(ls) => ls.into_iter().map(Ev::Out).collect(),
                crate::node::Answer::Failed(why) => vec![Ev::Out(format!("{}502", STATUS_MARK)), Ev::Out(why)],
            };
            let pc = self.peer_calls.remove(i);
            for l in lines { let _ = pc.tx.send(l); }
            let _ = pc.tx.send(Ev::Closed);
            let _ = pc.tx.send(Ev::Closed);
            let mid = pc.rid.rsplit_once('-').map(|(m, _)| m.to_string()).unwrap_or_else(|| pc.rid.clone());
            if wants_tools { self.held_nodes.entry(mid).or_default().extend(pc.nodes); continue; }   // the run holds these calls: keep the request until its next round is written
            let mut nodes = pc.nodes;
            if let Some(held) = self.held_nodes.remove(&mid) { nodes.extend(held); }
            self.retire_nodes(peer, nodes)?;
        }
        Ok(())
    }

    fn retire_nodes(&mut self, peer: &mut Peer, nodes: Vec<String>) -> Result<(), String> {
        let ops: Vec<Op> = nodes.iter().map(|id| { self.n += 1; Op::Wr { wid: format!("x{}", self.n), id: id.clone(), prop: "retire".into(), value: json!(true) } }).collect();
        peer.send(ops)
    }

    fn key(&self) -> Result<Option<String>, String> {
        let Some(name) = &self.cfg.key_env else { return Ok(None) };
        match std::env::var(name) { Ok(k) if !k.is_empty() => Ok(Some(k)), _ => Err(format!("the environment variable {name}, which holds the API key, is not set in the environment of this peer")) }
    }
    fn mask(&self, text: &str) -> String { match self.key() { Ok(Some(k)) => text.replace(&k, "[key]"), _ => text.to_string() } }

    /// The value of the env var holding a key, when one is named.
    fn key_for(&self, env: Option<&str>) -> Result<Option<String>, String> {
        let Some(name) = env else { return Ok(None) };
        match std::env::var(name) { Ok(k) if !k.is_empty() => Ok(Some(k)), _ => Err(format!("the environment variable {name}, which holds the API key, is not set in the environment of this peer")) }
    }
    /// The model the seat's pick names (`Minds:seat.loops`), trimmed; None when unset (the launch `--model` is used then).
    /// entity_query: the SQL is run in the seat's Query.rows GETTER (a setter may not read `sql`).
    fn query_tool(&self, peer: &mut Peer, args: &J) -> Result<String, String> {
        let sql = crate::toolcode::query_sql(args)?;
        let id = format!("membrane::Query:react:q{}{}", now_millis(), self.n);
        eprintln!("graphlink-react: graph query sql {:?}", sql);
        peer.subscribe(Target::Id(id.clone()), Some(vec!["rows".to_string()]))?;
        peer.send(vec![Op::Wr { wid: format!("query-{}", self.n), id: id.clone(), prop: "sql".into(), value: json!(sql) }])?;
        for _ in 0..2400 {
            if let Some(rows) = peer.read(&id, "rows")? {
                let out = rows.as_str().map(str::to_string).unwrap_or_else(|| rows.to_string());
                eprintln!("graphlink-react: graph query result {:?}", out);
                return Ok(out);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err("entity_query did not return Query.rows over GraphLink".into())
    }

    /// Execute ONE tool call over GraphLink: the seat's Clifflet runner writes `result`/`error`
    /// on the same node; no HTTP door is involved.
    fn cliff_tool(&self, peer: &mut Peer, tool: &str, args: &J) -> Result<String, String> {
        if tool == "entity_query" { return self.query_tool(peer, args); }
        let code = crate::toolcode::code(tool, args)?;
        eprintln!("graphlink-react: graph tool {tool} code {:?}", code);
        let id = format!("membrane::Cliff:react:t{}{}", now_millis(), self.n);
        peer.subscribe(Target::Id(id.clone()), Some(vec!["finished".to_string(), "result".to_string(), "error".to_string()]))?;
        peer.send(vec![
            Op::Wr { wid: format!("tool-{}-q", self.n), id: id.clone(), prop: "quiet".into(), value: json!(true) },
            Op::Wr { wid: format!("tool-{}", self.n), id: id.clone(), prop: "code".into(), value: json!(code) },
        ])?;
        for _ in 0..2400 {
            if peer.read(&id, "finished")?.and_then(|v| v.as_bool()) == Some(true) {
                let err = peer.read(&id, "error")?;
                if let Some(e) = err { if !e.is_null() { let msg = e.to_string(); eprintln!("graphlink-react: graph tool {tool} error {:?}", msg); return Err(msg); } }
                let res = peer.read(&id, "result")?;
                let out = res.map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).unwrap_or_else(|| "null".into());
                eprintln!("graphlink-react: graph tool {tool} result {:?}", out);
                return Ok(out);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Err("the Clifflet did not finish over GraphLink".into())
    }

    /// Execute ONE tool call against the seat door's `/mcp` (entity/pack ops). `pack_write`/`pack_read` map to `entity_write`/`entity_read` on `Pack:<name>`.
    /// Returns the door's reply text (a tool result); an error is returned as a tool result too (the model reads it and corrects).
    /// Take a `Vm:<ns>.reports` value: goals whose completion report is not handled. A (goal, sig) already handled or in flight is dropped.
    fn accept_reports(&mut self, value: &J) {
        let reports: Vec<J> = value.as_array().cloned().unwrap_or_default();
        let listed: std::collections::HashSet<String> = reports.iter().filter_map(|r| {
            let g = r["goal"].as_str()?; let s = r["sig"].as_str()?; Some(format!("{g}|{s}"))
        }).collect();
        self.report_done.retain(|k| listed.contains(k));
        for r in reports {
            let goal = r["goal"].as_str().unwrap_or("").to_string();
            let sig = r["sig"].as_str().unwrap_or("").to_string();
            if goal.is_empty() { continue; }
            let key = format!("{goal}|{sig}");
            if self.report_done.contains(&key) || self.report_inflight.iter().any(|(g, s, _, _)| *g == goal && *s == sig) || self.report_pending.iter().any(|p| p["goal"].as_str() == Some(goal.as_str()) && p["sig"].as_str() == Some(sig.as_str())) { continue; }
            self.report_pending.push(r);
        }
    }

    /// Start a report call (one at a time): the report is the user message; the program closes the goal or sets Goal.replan.
    fn start_reports(&mut self, peer: &mut Peer) -> Result<(), String> {
        if !self.report_inflight.is_empty() { return Ok(()); }
        let Some(r) = self.report_pending.first().cloned() else { return Ok(()) };
        let goal = r["goal"].as_str().unwrap_or("").to_string();
        let sig = r["sig"].as_str().unwrap_or("").to_string();
        let text = r["text"].as_str().unwrap_or("").to_string();
        let at = r["at"].as_f64().unwrap_or(0.0);
        if goal.is_empty() || text.trim().is_empty() { self.report_pending.remove(0); return Ok(()); }
        self.report_pending.remove(0);
        let (model, url, key_env, reasoning) = self.main_backend(peer);
        let user = format!("{}\n\nGoal: {}\nReport at: {}\nClose it (status = 'closed') or send it back (replan = 'what is missing'). The reactor acknowledges it after this call.", text, goal, at);
        let body = build_body(&model, &[Msg { role: "system".into(), content: REPORT_SYS.to_string(), tool_calls: None }, Msg { role: "user".into(), content: user, tool_calls: None }], &[], None, reasoning.as_ref())?;
        let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::New(&format!("report:{goal}")))?;
        eprintln!("graphlink-react: goal report {goal} [{sig}] calling {model}");
        self.report_inflight.push((goal, sig, at, Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 }));
        Ok(())
    }

    /// Drain the report calls: send the program to a QUIET Cliff node (no chat), then acknowledge the goal so it stops reporting.
    fn drain_reports(&mut self, peer: &mut Peer) -> Result<(), String> {
        let mut i = 0;
        while i < self.report_inflight.len() {
            let mut done = false;
            { let (_, _, _, c) = &mut self.report_inflight[i];
              loop {
                let Ok(ev) = c.run.rx.try_recv() else { break };
                match ev {
                    Ev::Err(line) => { c.tail.push_str(&line); c.tail.push('\n'); c.tail = tail_of(&c.tail, TAIL); }
                    Ev::Out(line) => {
                        if let Some(data) = line.strip_prefix("data:") { if let Ok(grew) = c.stream.feed(data) { if grew && c.stream.done { done = true; break; } } }
                        else if let Some(code) = line.strip_prefix(STATUS_MARK) { c.status = code.trim().parse().ok().filter(|s: &u16| *s != 0); }
                        else if !line.is_empty() && c.body.len() < 8 * TAIL { c.body.push_str(&line); c.body.push('\n'); }
                    }
                    Ev::Closed => { c.closed += 1; if c.closed >= 2 { done = true; break; } }
                }
              }
              if !done { done = c.closed >= 2 || c.stream.done; }
            }
            if !done { i += 1; continue; }
            let (goal, sig, at, c) = self.report_inflight.remove(i);
            if let Some(s) = c.status { if !(200..300).contains(&s) { eprintln!("graphlink-react: goal report {goal}: {}", self.mask(&http_error(s, &c.body))); } }
            let program = c.stream.text.trim().to_string();
            self.n += 1;
            let run = format!("{}{}", now_millis(), self.n);
            let cid = format!("membrane::Cliff:{}:r{run}", self.cfg.ns);
            if program.is_empty() {
                eprintln!("graphlink-react: goal report {goal} [{sig}] ended with no program");
            } else {
                peer.send(vec![
                    Op::Wr { wid: format!("r{run}q"), id: cid.clone(), prop: "quiet".into(), value: json!(true) },
                    Op::Wr { wid: format!("r{run}k"), id: cid, prop: "code".into(), value: json!(program) },
                ])?;
                eprintln!("graphlink-react: goal report {goal} [{sig}] action:\n{}\n──", clip(&program, 600));
            }
            let wid = format!("a{run}");
            peer.send(vec![Op::Wr { wid, id: goal.clone(), prop: "report_handled_ts".into(), value: json!(at) }])?;
            self.report_done.insert(format!("{goal}|{sig}"));
        }
        Ok(())
    }

    fn picked_model(&self, peer: &Peer) -> Option<String> {
        peer.read(MINDS_ID, "loops").ok().flatten().and_then(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty())
    }
    /// The backend URL (`…/chat/completions`) and key env var for a MODEL: a `cloud_models` rung of that name (its base_url + api_key_env), else the local
    /// `seat_backend` (ollama, no key). Both are read from the seat, so the person's pick and the boot facts decide, not just the launch argv.
    fn backend_for(&self, peer: &Peer, model: &str) -> (String, Option<String>, Option<J>) {
        if let Some(arr) = peer.read(SEAT_ID, "cloud_models").ok().flatten() {
            if let Some(arr) = arr.as_array() {
                for c in arr {
                    if c["name"].as_str() == Some(model) {
                        let base = c["base_url"].as_str().unwrap_or("").trim_end_matches('/');
                        let base = if base.ends_with("/v1") { base.to_string() } else { format!("{base}/v1") };
                        let reasoning = c.get("reasoning").filter(|v| !v.is_null()).cloned();
                        return (format!("{base}/chat/completions"), c["api_key_env"].as_str().map(str::to_string), reasoning);
                    }
                }
            }
        }
        let seat = peer.read(SEAT_ID, "seat_backend").ok().flatten().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "http://127.0.0.1:11434".into());
        let base = seat.trim_end_matches('/');
        let base = if base.ends_with("/v1") { base.to_string() } else { format!("{base}/v1") };
        (format!("{base}/chat/completions"), None, None)
    }
    /// The MAIN call's model + backend: the seat's pick when set (its backend resolved from the model), else the launch `--model` / `--base-url` / `--key-env`.
    fn main_backend(&self, peer: &Peer) -> (String, String, Option<String>, Option<J>) {
        match self.picked_model(peer) {
            Some(m) => { let (url, env, r) = self.backend_for(peer, &m); (m, url, env, r.or_else(|| self.cfg.reasoning.clone())) }
            None => (self.cfg.model.clone(), format!("{}/chat/completions", self.cfg.base_url.trim_end_matches('/')), self.cfg.key_env.clone(), self.cfg.reasoning.clone()),
        }
    }

    /// The person messages still waiting for an answer (the window's action), in order. Read by a test and by the status line.
    pub fn owed(&self) -> Vec<(String, String)> { self.owed.clone() }

    /// One turn of the mind: take the seat's ops (a `Page` is its feed answer), start a call when the window has something, drain the call, poll the feed on the beat.
    pub fn tick(&mut self, peer: &mut Peer) -> Result<Vec<Event>, String> {
        let events = peer.poll()?;
        let seen = peer.before();
        if !peer.is_open() { return Ok(events); }
        // a (re)opened link is a fresh subscription: the seat made new rings and reset its signal state, so re-send the subscriptions and the signal
        // subscribe (from 0: the seat replays its retained unacked signals; a stale high `since` would skip the wake for a message already waiting).
        for e in &events { if let Event::Opened { .. } = e { self.subscribed = false; self.sig_acked = 0; self.sig_head = 0; self.sig_fresh = false; } }
        if !self.subscribed {
            for (p, props) in subscriptions(&self.cfg.ns) { peer.subscribe(Target::Prefix(p), props)?; }
            // a connector peer's answer reaches us as the `answer` of the request node the seat's pack `llm_peer` keeps (the seat does not relay one peer's nodes to another)
            if self.cfg.connector_ns.is_some() { peer.subscribe(Target::Prefix("membrane::LlmRequest:".into()), Some(vec!["answer".into()]))?; }
            peer.send(vec![Op::Signals { since: 0.0 }])?;   // subscribe from 0: the seat replays its retained unacked signals (at-least-once)
            self.subscribed = true;
        }
        self.name = read_name(peer);
        self.banner = read_banner(peer);
        self.window_mem = read_window(peer);
        // the model's own clifflets: retired once the seat has answered them (their slots come back)
        if self.runs.waiting() > 0 {
            let ops = self.runs.step(&|e, p| peer.read(e, p).ok().flatten());
            if !ops.is_empty() { peer.send(ops)?; }
        }
        // THE REPLY IS THE PROGRAM'S VALUE (docs/messenger.md): the seat ran the program and says its value in `result` (the seat built the message from that value in the same round). The batch was
        // marked when the program was forwarded; here we UN-mark it if the program did NOT actually answer -- a value of `null` (the program chose to work and not speak), or an `error` (the program did
        // not run). An un-marked message is owed again, so the mind re-runs and replies -- and an error is shown in the window under `YOUR LAST PROGRAM DID NOT RUN`.
        for (_id, ok, text, batch) in self.runs.take_results() {
            let answered_it = ok && { let t = text.trim(); t != "null" && !t.is_empty() };
            if answered_it {
                self.last_error = None;
            } else {
                if !ok { self.last_error = Some(text); }
                if !batch.is_empty() { self.next_retry = Instant::now() + RETRY_BACKOFF; }   // a failed answer: space the re-runs (do not hammer the model every tick)
                for (e, _) in batch { self.answered.remove(&e); }
            }
        }
        // the seat's answer to our changes request: the feed rows become the window (the call itself is decided below, on ANY tick)
        for e in &events {
            if let Event::Op(Op::Page { qid, rows, total, .. }) = e {
                if self.awaiting.as_deref() == Some(qid.as_str()) {
                    self.awaiting = None;
                    self.rows = rows.clone();
                    if let Some(t) = total { self.head = Some(*t as i64); }
                }
            }
            // a SIGNAL (docs/signals.md): an uncovered getter changed. A NON-own one (by != our own label) wakes the mind like a graph change.
            if let Event::Op(Op::Signal { seq, eid, prop, value, by, .. }) = e {
                if *seq as u64 > self.sig_head { self.sig_head = *seq as u64; }
                if by.as_str() != format!("link:{}", self.cfg.ns) { self.sig_fresh = true; }
                // THE MIND'S WORK: the uncovered getter `Vm:<ns>.unprocessed` is the LAST chat message as {eid, text, sent_by}. THIS is the notification
                // (a push), not a chat subscription: the mind reacts to the getter's signal.
                if prop == "unprocessed" && eid == &format!("Vm:{}", self.cfg.ns) {
                    eprintln!("graphlink-react: SIG unprocessed eid={} text={:?}", value["eid"].as_str().unwrap_or(""), value["text"].as_str().unwrap_or(""));
                    self.take_unprocessed(value);
                }
                // THE HEARTBEAT: `Vm:<ns>.beat` is the current minute; a changed minute is a fresh beat (the mind wakes with nothing to do).
                if prop == "beat" && eid == &format!("Vm:{}", self.cfg.ns) && self.beat.as_ref() != Some(value) { self.beat = Some(value.clone()); self.beat_fresh = true; }
                // THE RECALL: `Vm:<ns>.recall` is the SemText.recall of the last message; shown in the window.
                if prop == "recall" && eid == &format!("Vm:{}", self.cfg.ns) { self.recall = Some(value.clone()); }
                // THE MIND'S LANES (P3): the pending planner/worker lane messages across GOAL chats, each chat its own isolated batch loop.
                if prop == "lanes" && eid == &format!("Vm:{}", self.cfg.ns) { self.accept_lanes(&value); }
                // GOAL REPORTS (internal): the goals whose completion report is not handled; no chat row.
                if prop == "reports" && eid == &format!("Vm:{}", self.cfg.ns) { self.accept_reports(&value); }
            }
            // THE INBOX (docs/field-as-derivation.md): the seat forwards a write to our own `<ns>::Unprocessed.add` (the graph appends
            // work through the foreign-write path). Accumulate it in Rust; the batch is drained on our cadence.
            if let Event::Op(Op::Wr { id, prop, value, .. }) = e {
                if prop == "add" && id == &format!("{}::Unprocessed", self.cfg.ns) { self.inbox.push(value.clone()); }
            }
        }
        self.poll_peer_calls(peer)?;   // a connector peer's answers become the lines of the calls waiting for them
        if self.call.is_some() { self.drain(peer)?; }
        self.drain_goals(peer)?;   // P3: the goal-lane calls (one batch loop per goal chat), drained on any tick, isolated from the main chat
        self.drain_reports(peer)?;   // the goal-report calls: close/send back, no chat
        self.step_reactor_gate(peer)?;   // the overridable Reactor:main getter gate (schedule + tool_loop)
        // THE MIND'S WORK: the queue of person messages the `Vm:<ns>.unprocessed` SIGNALs carried (accumulated above). AIAO -- ALL IN, ALL OUT: every pending person
        // message goes into ONE window and is answered TOGETHER (one reply: the program's value). No chat subscription, no scan -- the subscribed value of `Vm:<ns>.unprocessed` (and its signal) is the push.
        // THE CURRENT VALUE: the mind reacts to the CHANGE of `Vm:<ns>.unprocessed` itself (subscribed), not only to its one-shot signal, so a signal that never came cannot lose a message.
        if let Some(v) = peer.read(&format!("Vm:{}", self.cfg.ns), "unprocessed").ok().flatten() { self.take_unprocessed(&v); }
        self.queue.retain(|(e, _, _)| !self.answered.contains(e));
        let owed_before = self.owed.clone();
        self.owed = self.queue.iter().map(|(e, t, _)| (e.clone(), t.clone())).collect();
        self.chat = Vec::new();   // the CONTEXT is the banner now, not a replayed conversation
        if self.owed.iter().any(|(e, _)| !owed_before.iter().any(|(o, _)| o == e)) { self.next_retry = Instant::now() + DEBOUNCE; }   // a new person's message: a short debounce
        self.nudge(peer, &[])?;
        // A PERSON'S MESSAGE PREEMPTS THE MIND'S OWN (IDLE) WORK: a call already in flight that is NOT answering a message (its `answering` batch is
        // empty) is killed, so the answer is not stuck behind a slow self-directed turn -- the shuffle that made an answer land under the NEXT message.
        if !self.owed.is_empty() && self.call.is_some() && self.answering.is_empty() { self.abort(); }
        // a call may start on any tick: a person's message (the replica), a shell answer or a receipt -- the 10 s schedule is the feed's, not the mind's reaction time
        if self.awaiting.is_none() && self.call.is_none() { self.begin(peer)?; }
        self.start_goals(peer)?;   // P3: start a goal-lane call for each chat with a pending lane (up to GOAL_CONCURRENCY), each its own isolated batch
        self.start_reports(peer)?;   // start a goal-report call (one at a time)
        // consumed signals are acked: the seat stops re-sending them (one-shot; at-least-once per subscribed client)
        if self.sig_head > self.sig_acked && self.call.is_some() {
            self.sig_acked = self.sig_head;
            self.sig_fresh = false;
            peer.send(vec![Op::Ack { seq: self.sig_acked as f64 }])?;
        }
        // the beat: ask for the authored feed since the cursor (only when nothing is in flight)
        if self.awaiting.is_none() && self.call.is_none() && Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + BEAT;
            self.qid += 1;
            let qid = self.qid.to_string();
            peer.send(vec![Op::Changes { qid: qid.clone(), since: self.cursor as f64 }])?;
            self.awaiting = Some(qid);
        }
        self.publish_status(peer)?;
        if let Err(e) = peer.after(seen) { eprintln!("graphlink-react: reclaiming slots: {e}"); }
        Ok(events)
    }

    /// The mind's status on its own peer node `Vm:<ns>`, for the Log tab: `doing` while it changes, and `woke`+`at` once per turn. Writes are the mind's own (`link:<ns>`), so they do not wake it.
    fn publish_status(&mut self, peer: &mut Peer) -> Result<(), String> {
        let model = self.picked_model(peer).unwrap_or_else(|| self.cfg.model.clone());
        let doing = if self.call.is_some() { format!("calling {}", self.cfg.connector_ns.as_deref().unwrap_or(&model)) } else { "idle".into() };
        let eid = format!("Vm:{}", self.cfg.ns);
        let mut ops = vec![];
        if doing != self.status_doing {
            self.n += 1;
            ops.push(Op::Wr { wid: format!("s{}d", self.n), id: eid.clone(), prop: "doing".into(), value: json!(doing) });
            self.status_doing = doing;
        }
        if !self.pending_woke.is_empty() {
            self.n += 1;
            ops.push(Op::Wr { wid: format!("s{}w", self.n), id: eid.clone(), prop: "woke".into(), value: json!(self.pending_woke) });
            ops.push(Op::Wr { wid: format!("s{}a", self.n), id: eid.clone(), prop: "at".into(), value: json!(now_epoch()) });
            self.status_woke = std::mem::take(&mut self.pending_woke);
        }
        let gate = format!("schedule={} tool_loop={}{}{}", self.reactor_gate_schedule.as_deref().unwrap_or("(default)"), self.reactor_tool_loop, self.reactor_gate_why.as_ref().map(|w| format!(" why={w}")).unwrap_or_default(), self.reactor_gate_error.as_ref().map(|e| format!(" error={e}")).unwrap_or_default());
        if gate != self.status_gate {
            self.n += 1;
            ops.push(Op::Wr { wid: format!("s{}g", self.n), id: eid, prop: "gate".into(), value: json!(gate) });
            self.status_gate = gate;
        }
        if !ops.is_empty() { peer.send(ops)?; }
        Ok(())
    }

    /// Evaluate the reactor's getter gate on its schedule. The getter read is a quiet Clifflet over GraphLink; while it is
    /// in flight ticks keep running, and its result sets `tool_loop` and the next check.
    fn step_reactor_gate(&mut self, peer: &mut Peer) -> Result<(), String> {
        if let Some(id) = self.reactor_gate_pending.clone() {
            let finished = peer.read(&id, "finished")?.and_then(|v| v.as_bool()) == Some(true);
            if finished {
                let err = peer.read(&id, "error")?;
                let res = peer.read(&id, "result")?;
                self.n += 1;
                peer.send(vec![Op::Wr { wid: format!("gx{}", self.n), id: id.clone(), prop: "retire".into(), value: json!(true) }])?;
                self.reactor_gate_pending = None;
                self.reactor_gate_started = None;
                let has_err = err.as_ref().map(|e| !e.is_null()).unwrap_or(false);
                if has_err {
                    self.accept_reactor_gate(None, Some(err.unwrap_or(J::Null).to_string()))?;
                } else {
                    let text = res.map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
                    self.accept_reactor_gate(text.as_deref(), None)?;
                }
                return Ok(());
            }
            if self.reactor_gate_started.map(|t| t.elapsed() > Duration::from_secs(30)).unwrap_or(false) {
                self.reactor_gate_pending = None;
                self.reactor_gate_started = None;
                self.accept_reactor_gate(None, Some("the reactor gate Clifflet did not finish in 30 s".into()))?;
            }
            return Ok(());
        }
        if let Some(due) = self.reactor_gate_next {
            if Instant::now() >= due {
                self.n += 1;
                let id = format!("membrane::Cliff:react:g{}{}", now_millis(), self.n);
                peer.subscribe(Target::Id(id.clone()), Some(vec!["finished".to_string(), "result".to_string(), "error".to_string()]))?;
                peer.send(vec![
                    Op::Wr { wid: format!("g{}-q", self.n), id: id.clone(), prop: "quiet".into(), value: json!(true) },
                    Op::Wr { wid: format!("g{}", self.n), id: id.clone(), prop: "code".into(), value: json!(reactor_gate_code()) },
                ])?;
                self.reactor_gate_pending = Some(id);
                self.reactor_gate_started = Some(Instant::now());
                self.reactor_gate_next = None;
            }
        }
        Ok(())
    }

    fn accept_reactor_gate(&mut self, text: Option<&str>, err: Option<String>) -> Result<(), String> {
        let (schedule, tool_loop, why) = match text { Some(t) => parse_reactor_gate(t), None => (None, true, None) };
        self.reactor_tool_loop = tool_loop;
        self.reactor_gate_why = why;
        self.reactor_gate_schedule = schedule.clone();
        let sched = schedule.unwrap_or_else(|| format!("@every {REACTOR_GATE_DEFAULT_S}s"));
        let delay = match next_schedule_delay(&sched, now_epoch()) {
            Ok(d) => { self.reactor_gate_error = err; d },
            Err(e) => { self.reactor_gate_error = Some(err.map(|x| format!("{e}; {x}")).unwrap_or(e)); REACTOR_GATE_DEFAULT_S as f64 },
        };
        if let Some(e) = &self.reactor_gate_error { eprintln!("graphlink-react: reactor gate: {e}"); }
        self.reactor_gate_next = Some(Instant::now() + Duration::from_secs_f64(delay.max(1.0)));
        Ok(())
    }

    /// The idle heartbeat (#1143): after the chat goes quiet, the mind writes how long it has been to `Vm:<ns>.lastchat` -- at 1 minute, then 5, then every 15 (5 + 15k). "Quiet" is the time since the
    /// PERSON's last message; the mind's own replies never reset it (so it cannot loop), and a message that was already there when the mind started does not arm it (`started_at`).
    fn nudge(&mut self, peer: &mut Peer, scan: &[(String, String, J)]) -> Result<(), String> {
        let now = now_epoch();
        let mut msgs: std::collections::BTreeMap<String, (f64, Option<String>)> = std::collections::BTreeMap::new();
        for (eid, prop, val) in scan {
            if eid.contains("nudge") { continue; }
            let e = msgs.entry(eid.clone()).or_insert((0.0, None));
            match prop.as_str() {
                "at" => { if let Some(t) = val.as_f64() { e.0 = t; } }
                "sent_by" => { e.1 = val.as_str().map(str::to_string); }
                _ => {}
            }
        }
        let reference = msgs.values().filter(|(_, by)| by.is_none()).map(|(at, _)| *at).fold(0.0f64, f64::max);   // the person's last message
        if reference <= self.started_at { self.last_activity = reference; self.nudge_level = 0; return Ok(()); }   // a message from before the mind ran (or the replica filling in): baseline, never beat
        if reference > self.last_activity { self.last_activity = reference; self.nudge_level = 0; self.seen_live = true; return Ok(()); }   // the person spoke while the mind ran: reset
        if !self.seen_live { return Ok(()); }
        let idle_min = (now - reference) / 60.0;
        if idle_min >= nudge_threshold(self.nudge_level) {
            while idle_min >= nudge_threshold(self.nudge_level) { self.nudge_level += 1; }   // skip every threshold already crossed: beat once, then resume the schedule
            self.post_nudge(peer, now, idle_min.floor() as i64)?;
        }
        Ok(())
    }

    /// Post the idle note as ONE write to the mind's own peer node, `Vm:<ns>.lastchat` (overwritten each time): not a message, so it never clutters the chat, and one entity, not many.
    fn post_nudge(&mut self, peer: &mut Peer, _now: f64, minutes: i64) -> Result<(), String> {
        self.n += 1;
        let eid = format!("Vm:{}", self.cfg.ns);
        let text = format!("It has been {} minute{} since the last message.", minutes, if minutes == 1 { "" } else { "s" });
        peer.send(vec![Op::Wr { wid: format!("n{}", self.n), id: eid, prop: "lastchat".into(), value: json!(text) }])
    }

    fn begin(&mut self, peer: &mut Peer) -> Result<(), String> {
        // ONE BATCH, ONE WINDOW (docs/messenger.md): everything that changed since the last call -- the mind's own work (its shell/<run> answers,
        // the graph's changes, the inbox) AND the chat -- goes into ONE window, a window into the changes. The chat is PRIORITIZED inside it, never
        // split off into its own batch. There is no "answer turn" vs "work turn": there is one batch.
        // WHAT WAKES IT: a waiting person message or inbox work (ALWAYS), a NON-own change on the graph (a receipt, a drive, the person), a shell
        // answer, or a fresh beat. The mind's OWN program result/error is NOT a wake on its own: its value already became the reply (the seat built the
        // message from it), so waking on it is the "boop" that made the mind answer the same message again and again. It is shown in the next window that
        // a real wake opens, not one of its own.
        let waiting = !self.owed.is_empty() || !self.inbox.is_empty();
        let chat_waiting = !self.owed.is_empty();
        let own = format!("link:{}", self.cfg.ns);
        let changed = fresh(&self.rows, &own);   // a change the mind did NOT make: a receipt/drive/signal, never its own clifflet or own write
        let now = Instant::now();
        // AN IDLE BEAT IS NOT A TURN: with nothing waiting and no change, consume the beat and make no paid call (the clock moved on; real work wakes it).
        if self.beat_fresh && !waiting && !changed { self.beat_fresh = false; self.advance(); return Ok(()); }
        if !wakes(waiting, changed, false, self.beat_fresh) { self.advance(); return Ok(()); }   // nothing asked for a turn (the mind's own result does not)
        if chat_waiting && !changed && !self.beat_fresh && now < self.next_retry { self.advance(); return Ok(()); }   // a burst still settling: wait for the debounce
        self.next_retry = now;   // a call is being made
        self.next_batch = now + BATCH;
        self.pending_woke = if chat_waiting { "a person's message" } else if !self.inbox.is_empty() { "the inbox" } else if self.beat_fresh { "the heartbeat" } else { "a change on the graph" }.into();
        self.turn_began = now_epoch();
        self.turn_woke = self.pending_woke.clone();   // kept for this turn's record in `Vm:<ns>.turns`
        self.beat_fresh = false;   // consumed: the next beat is the next minute
        let mut notes = String::new();
        for a in self.runs.take_answers() { notes.push_str(&a); notes.push('\n'); }
        // THE LAST TURN (one turn only): the raw program the mind wrote, so it sees its own code -- the reply IS a program (docs/messenger.md) -- and, if that program did NOT run, the error it got,
        // so the mind fixes it and the owed batch re-runs.
        if let Some(err) = &self.last_error { notes.push_str(&format!("-- YOUR LAST PROGRAM DID NOT RUN -- fix it and reply again:\n{err}\n")); }
        if let Some(p) = &self.last_program { notes.push_str(&format!("-- LAST REPLY -- what you said last:\n{}\n", clip(p, 600))); }
        // THE INBOX: the appended work becomes the window's content, and is drained HERE (only when a call is really made)
        if !self.inbox.is_empty() {
            notes.push_str("-- THE INBOX (the graph appended this work for you):\n");
            for v in self.inbox.drain(..) { notes.push_str(&format!("  - {v}\n")); }
        }
        let rows = visible(&self.rows);   // the work changes: ALWAYS in the window (no hard suspend)
        let owed = self.owed.clone();      // the WHOLE chat batch: every waiting person message is in the ONE window, together
        // A NON-PERSON TURN GETS A SMALLER WINDOW: the paid call carries at most 6 entities / 4 KB unless a person's message is being answered (40 / 8 KB).
        let (cap_n, cap_c) = if self.owed.is_empty() { (6, 4000) } else { (MAX_N, MAX_C) };
        let window = window_capped(&rows, if notes.is_empty() { None } else { Some(&notes) }, &owed, &self.chat, cap_n, cap_c);
        // THE RECALL (the mind's memory): the uncovered getter `Vm:<ns>.recall` (the SemText.recall of the last message), shown FIRST as the context.
        let window = match &self.recall { Some(r) => format!("-- RECALL (what the graph remembers related to the last message, best first):\n{}\n{window}", clip(&r.to_string(), 1500)), None => window };
        // THE DISH'S RECALL (the petri peer, when there is one): what its funclets made of the messages, in front of the graph's own recall
        let window = with_petri(&window, peer.read(PETRI_RECALL_ID, "text").ok().flatten().as_ref().and_then(|v| v.as_str()));
        if window.trim().is_empty() { self.advance(); return Ok(()); }
        // the time, so the model knows when it is and how long it has been: since its last turn, and since the person's last message
        let wall = now_epoch();
        let ago = |t: f64| if t > 0.0 { format!("{} s", (wall - t).max(0.0) as i64) } else { "?".into() };
        let when = format!("-- NOW {} UTC: {} since your last turn, {} since the person's last message.\n", clock(wall), ago(self.last_call_at), ago(self.last_activity));
        let window = format!("{when}{window}");
        eprintln!("graphlink-react: ── turn (woke: {}) ── Vm:{}.banner={:?}\n{window}\n──", self.pending_woke, self.cfg.ns, self.banner.as_deref().unwrap_or(""));
        self.turn_in = clip(&window, 3000);   // WHAT WENT IN (the window the model saw): kept for `Vm:<ns>.turns`, so the page can show the whole batch
        self.answering = self.queue.iter().map(|(e, _, a)| (e.clone(), *a)).collect();   // THE BATCH SNAPSHOT (what went IN); only these may be marked out
        self.last_call_at = wall;
        let (model, url, key_env, reasoning) = self.main_backend(peer);   // the seat's pick (Minds:seat.loops) when set, else the launch --model
        self.turn_msgs = vec![
            Msg { role: "system".into(), content: system_prompt(&self.name), tool_calls: None },
            Msg { role: "user".into(), content: user_message(self.banner.as_deref(), self.window_mem.as_deref(), &window), tool_calls: None },
        ];
        self.tool_rounds = 0;
        let specs = if self.reactor_tool_loop { tools() } else { Vec::new() };
        let body = build_body(&model, &self.turn_msgs, &specs, None, reasoning.as_ref())?;
        let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::New("main"))?;
        self.call = Some(Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 });
        Ok(())
    }

    /// A value of `Vm:<ns>.unprocessed` (from its signal or from the replica): the last person message while it is unanswered. It joins the queue unless the mind already answered it or already holds it.
    fn take_unprocessed(&mut self, value: &J) {
        let e = value["eid"].as_str().unwrap_or("").to_string();
        if !e.is_empty() && !self.answered.contains(&e) && !self.queue.iter().any(|(q, _, _)| q == &e) {
            self.queue.push((e, value["text"].as_str().unwrap_or("").to_string(), value["at"].as_f64().unwrap_or(0.0)));
        }
        self.unprocessed = Some(value.clone());
    }
    fn advance(&mut self) { self.cursor = self.head.take().unwrap_or_else(|| head(&self.rows).unwrap_or(self.cursor)); self.rows.clear(); }

    fn drain(&mut self, peer: &mut Peer) -> Result<(), String> {
        loop {
            let Some(c) = self.call.as_mut() else { return Ok(()) };
            let Ok(ev) = c.run.rx.try_recv() else { return Ok(()) };
            match ev {
                Ev::Err(line) => { c.tail.push_str(&line); c.tail.push('\n'); c.tail = tail_of(&c.tail, TAIL); }
                Ev::Out(line) => {
                    if let Some(data) = line.strip_prefix("data:") {
                        if let Ok(grew) = c.stream.feed(data) {
                            if grew && c.stream.done { break; }
                        }
                    } else if let Some(code) = line.strip_prefix(STATUS_MARK) {
                        c.status = code.trim().parse().ok().filter(|s: &u16| *s != 0);
                    } else if !line.is_empty() && c.body.len() < 8 * TAIL {
                        c.body.push_str(&line); c.body.push('\n');
                    }
                }
                Ev::Closed => {
                    c.closed += 1;
                    if c.closed >= 2 { break; }
                }
            }
        }
        let done = self.call.as_ref().map(|c| c.closed >= 2 || c.stream.done).unwrap_or(false);
        if done { self.complete(peer)?; }
        Ok(())
    }

    /// The call is over: if the model asked for tools, run them (through the door) and call again with the results; otherwise its text is the reply, forwarded to the seat.
    fn complete(&mut self, peer: &mut Peer) -> Result<(), String> {
        let c = self.call.take().expect("call");
        if let Some(s) = c.status { if !(200..300).contains(&s) { eprintln!("graphlink-react: {}", self.mask(&http_error(s, &c.body))); } }
        // THE TURN OUTGREW THE CONTEXT (a long run of tool rounds): leave the oldest tool results out and ask again, once there is something to leave out
        if c.status == Some(400) {
            if let Some((req, ctx)) = parse_overflow(&c.body) {
                if compact_to_fit(&mut self.turn_msgs, req, ctx) {
                    eprintln!("graphlink-react: the turn outgrew the context ({req} of {ctx} tokens): the oldest tool results are left out and the call is made again");
                    let (model, url, key_env, reasoning) = self.main_backend(peer);
                    let specs = if self.reactor_tool_loop { tools() } else { Vec::new() };
                    let body = build_body(&model, &self.turn_msgs, &specs, None, reasoning.as_ref())?;
                    let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::Next("main"))?;
                    self.call = Some(Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 });
                    return Ok(());
                }
            }
        }
        // THE TOOL LOOP: the tool calls the model made this round, run against the door, then another call with the results.
        // The calls are the stream's OpenAI `tool_calls` PLUS any DSML block the backend left in the text (DeepSeek's native dialect); the text is
        // taken clean, so a block never leaks into the reply.
        let (text, dsml_calls) = crate::dsml::take(&c.stream.text);
        let mut calls = c.stream.calls().unwrap_or_default();
        calls.extend(dsml_calls);
        let stop_tools = !self.reactor_tool_loop;   // a mode of the seat, not a limit: a turn makes as many tool rounds as it needs
        if !calls.is_empty() && !stop_tools {
            let mut tcs = Vec::new();
            let mut results: Vec<Msg> = Vec::new();
            for call in &calls {
                let name = call["name"].as_str().unwrap_or("");
                let args = &call["arguments"];
                eprintln!("graphlink-react: tool {name} {}", clip(&args.to_string(), 300));
                let res = self.cliff_tool(peer, name, args).unwrap_or_else(|e| format!("error: {e}"));
                results.push(Msg { role: "tool".into(), content: res, tool_calls: None });
                tcs.push(json!({"type": "function", "function": {"name": name, "arguments": args.to_string()}}));
            }
            self.turn_msgs.push(Msg { role: "assistant".into(), content: text.clone(), tool_calls: Some(J::Array(tcs)) });
            self.turn_msgs.extend(results);
            self.tool_rounds += 1;
            let (model, url, key_env, reasoning) = self.main_backend(peer);
            let specs = tools();
            let body = build_body(&model, &self.turn_msgs, &specs, None, reasoning.as_ref())?;
            let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::Next("main"))?;
            self.call = Some(Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 });
            return Ok(());
        }
        // TOOLS OFF (the seat does not run a tool loop): force ONE tool-free call that must answer in plain text.
        if !calls.is_empty() && stop_tools {
            self.turn_msgs.push(Msg { role: "user".into(), content: "Stop calling tools. Answer the person NOW in ONE plain-text message.".into(), tool_calls: None });
            let (model, url, key_env, reasoning) = self.main_backend(peer);
            let body = build_body(&model, &self.turn_msgs, &[], None, reasoning.as_ref())?;   // no tools offered: the model can only answer
            let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::Next("main"))?;
            self.call = Some(Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 });
            self.tool_rounds += 1;   // past the cap, so this branch is not taken again; the next complete has no tools -> FINAL
            return Ok(());
        }
        // FINAL: the assistant's text is the reply.
        let text = self.mask(&reply_text(&text, c.status, &c.body));
        eprintln!("graphlink-react: reply:\n{}\n──", clip(&text, 1200));
        self.turns.push(json!({"at": now_epoch(), "woke": self.turn_woke.clone(), "in": self.turn_in.clone(), "reply": clip(&text, 600)}));
        if self.turns.len() > 5 { let n = self.turns.len(); self.turns.drain(0..n - 5); }
        self.n += 1;
        peer.send(vec![Op::Wr { wid: format!("v{}", self.n), id: format!("Vm:{}", self.cfg.ns), prop: "turns".into(), value: json!(self.turns) }])?;
        self.last_program = Some(text.clone());
        if !text.is_empty() {
            // the reply is PLAIN TEXT; wrap it as ONE c1f literal so the seat builds the message (cliff-peer-speak; reply_chat defaults main)
            let program = wrap_literal(&text);
            self.n += 1;
            let run = format!("{}{}", now_millis(), self.n);
            let id = format!("membrane::Cliff:{}:{run}", self.cfg.ns);
            self.runs.add(id.clone(), Vec::new());
            peer.send(reply_writes(&id, &format!("w{run}"), &program, self.turn_began))?;
            for (e, _) in &self.answering { self.answered.insert(e.clone()); }
        }
        self.answering.clear();
        self.advance();
        Ok(())
    }

    /// Take a `Vm:<ns>.lanes` value: the pending lane messages grouped by chat. A lane already answered (`goal_done`) or in flight is dropped, and `goal_done` is pruned to the
    /// ids still listed, so a lane still in `Vm.lanes` before goalgraph collects its reply is not answered twice, and the answered set does not grow for ever.
    fn accept_lanes(&mut self, value: &J) {
        let lanes: Vec<J> = value.as_array().cloned().unwrap_or_default();
        let listed: std::collections::HashSet<String> = lanes.iter().filter_map(|l| l["id"].as_str().map(str::to_string)).collect();
        self.goal_done.retain(|id| listed.contains(id));
        let mut pend: std::collections::BTreeMap<String, Vec<J>> = Default::default();
        for lane in lanes {
            let chat = lane["chat"].as_str().unwrap_or("").to_string();
            let id = lane["id"].as_str().unwrap_or("").to_string();
            if chat.is_empty() || id.is_empty() || self.goal_done.contains(&id) || self.goal_inflight.iter().any(|g| g.id == id) { continue; }
            pend.entry(chat).or_default().push(lane);
        }
        self.goal_pending = pend;
    }

    /// Start a goal lane: the PLANNER is ONE c1f program (LANE_SYS, no tools); the WORKER is a tool-loop turn
    /// (WORKER_SYS, the same door tools as the main turn) whose final text is the verdict written onto the lane message.
    fn start_goals(&mut self, peer: &mut Peer) -> Result<(), String> {
        let chats: Vec<String> = self.goal_pending.keys().cloned().collect();
        for chat in chats {
            if self.goal_inflight.len() >= GOAL_CONCURRENCY { break; }
            if self.goal_inflight.iter().any(|g| g.chat == chat) { continue; }
            let lane = match self.goal_pending.get_mut(&chat).and_then(|v| if v.is_empty() { None } else { Some(v.remove(0)) }) { Some(l) => l, None => continue };
            let id = lane["id"].as_str().unwrap_or("").to_string();
            let text = lane["text"].as_str().unwrap_or("").to_string();
            if id.is_empty() || text.trim().is_empty() { continue; }
            let role = lane["role"].as_str().unwrap_or("").to_string();
            let role = if role.is_empty() { "planner".to_string() } else { role };
            let pick = lane["pick"].as_str().unwrap_or("").trim().to_string();
            let (model, url, key_env, reasoning) = if pick.is_empty() { self.main_backend(peer) } else { let (u, e, r) = self.backend_for(peer, &pick); (pick, u, e, r.or_else(|| self.cfg.reasoning.clone())) };
            let (sys, specs): (&str, Vec<J>) = if role == "worker" { (WORKER_SYS, worker_tools()) } else { (LANE_SYS, Vec::new()) };
            let msgs = vec![
                Msg { role: "system".into(), content: sys.to_string(), tool_calls: None },
                Msg { role: "user".into(), content: text.clone(), tool_calls: None },
            ];
            let body = build_body(&model, &msgs, &specs, None, reasoning.as_ref())?;
            let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::New(&format!("goal:{chat}:{id}")))?;
            eprintln!("graphlink-react: goal {role} {chat} [{id}] calling {model} on: {}", clip(&text, 200));
            self.goal_inflight.push(GoalCall { chat: chat.clone(), id, role, call: Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 }, msgs, rounds: 0 });
        }
        Ok(())
    }

    /// Drain the goal lanes. A PLANNER reply is ONE c1f program sent to a Cliff node (the seat applies the plan); a WORKER
    /// is a tool-loop turn on the door tools: it keeps calling tools, then its final text is the verdict written onto the lane
    /// message (goalgraph collects it). Nothing here touches the main chat's state.
    fn drain_goals(&mut self, peer: &mut Peer) -> Result<(), String> {
        let mut i = 0;
        while i < self.goal_inflight.len() {
            let mut done = false;
            {
                let c = &mut self.goal_inflight[i].call;
                loop {
                    let Ok(ev) = c.run.rx.try_recv() else { break };
                    match ev {
                        Ev::Err(line) => { c.tail.push_str(&line); c.tail.push('\n'); c.tail = tail_of(&c.tail, TAIL); }
                        Ev::Out(line) => {
                            if let Some(data) = line.strip_prefix("data:") { if let Ok(grew) = c.stream.feed(data) { if grew && c.stream.done { done = true; break; } } }
                            else if let Some(code) = line.strip_prefix(STATUS_MARK) { c.status = code.trim().parse().ok().filter(|s: &u16| *s != 0); }
                            else if !line.is_empty() && c.body.len() < 8 * TAIL { c.body.push_str(&line); c.body.push('\n'); }
                        }
                        Ev::Closed => { c.closed += 1; if c.closed >= 2 { done = true; break; } }
                    }
                }
                if !done { done = c.closed >= 2 || c.stream.done; }
            }
            if !done { i += 1; continue; }
            let mut g = self.goal_inflight.remove(i);
            if let Some(s) = g.call.status { if !(200..300).contains(&s) { eprintln!("graphlink-react: goal {} {}: {}", g.role, g.chat, self.mask(&http_error(s, &g.call.body))); } }
            if g.role == "worker" {
                let (text, dsml_calls) = crate::dsml::take(&g.call.stream.text);
                let mut calls = g.call.stream.calls().unwrap_or_default();
                calls.extend(dsml_calls);
                if !calls.is_empty() {
                    {
                        let mut tcs: Vec<J> = Vec::new();
                        let mut results: Vec<Msg> = Vec::new();
                        for call in &calls {
                            let name = call["name"].as_str().unwrap_or("");
                            let args = &call["arguments"];
                            eprintln!("graphlink-react: goal worker tool {name} {}", clip(&args.to_string(), 300));
                            let res = self.cliff_tool(peer, name, args).unwrap_or_else(|e| format!("error: {e}"));
                            results.push(Msg { role: "tool".into(), content: res, tool_calls: None });
                            tcs.push(json!({"type": "function", "function": {"name": name, "arguments": args.to_string()}}));
                        }
                        g.msgs.push(Msg { role: "assistant".into(), content: text.clone(), tool_calls: Some(J::Array(tcs)) });
                        g.msgs.extend(results);
                        g.rounds += 1;
                        let (model, url, key_env, reasoning) = self.main_backend(peer);
                        let specs = worker_tools();
                        let body = build_body(&model, &g.msgs, &specs, None, reasoning.as_ref())?;
                        let run = self.open(peer, &url, key_env.as_deref(), &body, Turn::Next(&format!("goal:{}:{}", g.chat, g.id)))?;
                        g.call = Call { run, stream: Stream::default(), status: None, body: String::new(), tail: String::new(), closed: 0 };
                        eprintln!("graphlink-react: goal worker {} [{}] round {}", g.chat, g.id, g.rounds);
                        self.goal_inflight.push(g);
                        continue;
                    }
                }
                let reply = text.trim().to_string();
                let reply = if reply.is_empty() { "STUCK: the worker ended with no verdict".to_string() } else { reply };
                self.goal_done.insert(g.id.clone());
                self.n += 1;
                let lane_msg = format!("membrane::Chat:{}:message:{}", g.chat, g.id);
                peer.send(vec![Op::Wr { wid: format!("w{}", self.n), id: lane_msg, prop: "reply".into(), value: json!(reply) }])?;
                eprintln!("graphlink-react: goal worker {} [{}] replied:\n{}\n──", g.chat, g.id, clip(&reply, 600));
            } else {
                let program = g.call.stream.text.trim().to_string();
                self.goal_done.insert(g.id.clone());
                if !program.is_empty() {
                    self.n += 1;
                    let run = format!("{}{}", now_millis(), self.n);
                    let cid = format!("membrane::Cliff:{}:g{run}", self.cfg.ns);
                    let lane_msg = format!("membrane::Chat:{}:message:{}", g.chat, g.id);
                    peer.send(vec![
                        Op::Wr { wid: format!("g{run}m"), id: cid.clone(), prop: "reply_msg".into(), value: json!(lane_msg) },
                        Op::Wr { wid: format!("g{run}k"), id: cid, prop: "code".into(), value: json!(program) },
                    ])?;
                    eprintln!("graphlink-react: goal planner {} [{}] replied:\n{}\n──", g.chat, g.id, clip(&program, 600));
                } else {
                    eprintln!("graphlink-react: goal planner {} [{}] ended with no reply", g.chat, g.id);
                }
            }
        }
        Ok(())
    }

    /// A person's message preempts the mind's OWN (idle) work: give the in-flight model call a SIGTERM and drop it, so the answer is not stuck behind a
    /// slow self-directed turn. The curl child is signalled; the reader thread is dropped (the call's state goes with it).
    fn abort(&mut self) {
        if let Some(c) = self.call.take() { c.run.term(); }
    }

    /// The seat's end is gone: a call gets a SIGTERM, and this waits (at most `term_wait`) for the curl to be gone.
    pub fn shutdown(&mut self) {
        if let Some(c) = self.call.take() {
            c.run.term();
            let end = Instant::now() + self.cfg.term_wait;
            let mut run = c.run;
            while Instant::now() < end {
                match run.child.as_mut() { Some(ch) => { if let Ok(Some(_)) = ch.try_wait() { break; } } None => break }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

/// The mind's name: the setting a person wrote (`Setting:chat.name.value`), else the seat's `seat_name` fact (`Boot:seat.seat_name`), else the default "Bob".
fn read_name(peer: &Peer) -> String {
    for (eid, prop) in [(NAME_ID, "value"), (SEAT_ID, "seat_name")] {
        if let Ok(Some(v)) = peer.read(eid, prop) {
            if let Some(s) = v.as_str() { let s = s.trim(); if !s.is_empty() { return s.to_string(); } }
        }
    }
    DEFAULT_NAME.to_string()
}

/// The replica's chat messages parsed once: `eid -> (sent_by, at, text)`. A message is a leaf under the prefix (its body/children have a colon).
fn chat_msgs(scan: &[(String, String, J)]) -> std::collections::BTreeMap<String, (Option<String>, f64, String)> {
    let mut m: std::collections::BTreeMap<String, (Option<String>, f64, String)> = std::collections::BTreeMap::new();
    for (eid, prop, val) in scan {
        let Some(id) = eid.strip_prefix("membrane::Chat:main:message:") else { continue };
        if id.is_empty() || id.contains(':') { continue; }                                   // a message is a leaf under the prefix (its body/children have a colon)
        let e = m.entry(eid.clone()).or_insert((None, 0.0, String::new()));
        match prop.as_str() {
            "sent_by" => e.0 = val.as_str().map(str::to_string),
            "at" => e.1 = val.as_f64().unwrap_or(0.0),
            "text" => e.2 = val.as_str().unwrap_or("").to_string(),
            _ => {}
        }
    }
    m
}

/// Every person message in the replica (`sent_by` empty/None), `(eid, text, at)`, oldest first. `scan` is `(eid, prop, value)` triples.
pub fn person_messages(scan: &[(String, String, J)]) -> Vec<(String, String, f64)> {
    let mut v: Vec<(String, String, f64)> = chat_msgs(scan).into_iter()
        .filter(|(_, (by, _, _))| by.as_deref() != Some("reactor"))
        .map(|(eid, (_, at, text))| (eid, text, at)).collect();
    v.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    v
}

/// The person messages a reactor line already closes: those written BEFORE the newest reactor message (a flat chat: a reactor line closes everything
/// before it). Used ONCE at boot to seed the answered set, so a restart does not re-answer the history.
pub fn already_answered(scan: &[(String, String, J)]) -> std::collections::HashSet<String> {
    let m = chat_msgs(scan);
    let last_reactor = m.values().filter(|(by, _, _)| by.as_deref() == Some("reactor")).map(|(_, at, _)| *at).fold(0.0f64, f64::max);
    m.into_iter().filter(|(_, (by, at, _))| by.as_deref() != Some("reactor") && *at < last_reactor).map(|(eid, _)| eid).collect()
}

/// The person's messages still waiting for an answer: every person message not already closed by a reactor line. The window keeps saying them
/// until a reactor line follows. (The reactor itself answers id-by-id, `person_messages` minus its own answered set; this `at`-based view is the
/// boot seed and the window's/tests' contract.)
pub fn owed_from(scan: &[(String, String, J)]) -> Vec<(String, String)> {
    let done = already_answered(scan);
    person_messages(scan).into_iter().filter(|(e, _, _)| !done.contains(e)).map(|(e, t, _)| (e, t)).collect()
}

/// The note the mind left for itself: `Banner:admin:main.words` (a stored prop, so a peer can read it), `None` when it left none.
fn read_banner(peer: &Peer) -> Option<String> {
    let v = peer.read(BANNER_ID, "text").ok().flatten()?;
    let s = v.as_str()?.trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// The local mind's window (`Window:main`): its `summary` and `recent` turns, or `None` when it left nothing. Read like the banner (a bare seat id over the link's read).
fn read_window(peer: &Peer) -> Option<String> {
    let summary = peer.read(WINDOW_ID, "summary").ok().flatten().and_then(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty());
    let recent: Vec<String> = peer.read(WINDOW_ID, "recent").ok().flatten().and_then(|v| v.as_array().cloned()).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    if summary.is_none() && recent.is_empty() { return None; }
    let mut s = String::new();
    if let Some(sum) = summary { s.push_str(&format!("summary: {sum}\n")); }
    if !recent.is_empty() { s.push_str("recent turns:\n"); for r in &recent { s.push_str("- "); s.push_str(r); s.push('\n'); } }
    Some(s.trim_end().to_string())
}

/// The user message: the mind's banner first (what it left for itself), then `<window>`, the changes. The doctrine is the system message, so every call is doctrine, banner, changes.
pub fn user_message(banner: Option<&str>, memory: Option<&str>, window: &str) -> String {
    let mut s = String::new();
    if let Some(b) = banner { if !b.trim().is_empty() { s.push_str(&format!("<banner>\n{b}\n</banner>\n")); } }
    if let Some(m) = memory { if !m.trim().is_empty() { s.push_str(&format!("<memory>\n{m}\n</memory>\n")); } }
    s.push_str(&format!("<window>\n{window}\n</window>"));
    s
}

/// The system message: the name first (the old doctrine's rule), then the contract; while the name is the default the mind is told to ask the person for a real one and to save it.
pub fn system_prompt(name: &str) -> String {
    let mut s = format!("-- Your name is {name}.\n{SYS}");
    if name == DEFAULT_NAME { s.push_str("\n-- Bob is only the default name: work with the person to choose yours, and save it in your program with: ('Setting:chat.name').set = '<the name>'"); }
    s
}

/// The host clock in epoch seconds (the seat's `at` and the mind's clock agree: both epoch), the reference for the idle heartbeat.
/// The epoch second as a UTC clock `HH:MM:SS` (the time the model is told).
pub fn clock(epoch: f64) -> String { let s = epoch.max(0.0) as i64; format!("{:02}:{:02}:{:02}", (s / 3600) % 24, (s / 60) % 60, s % 60) }

fn now_epoch() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) }
/// The wall clock in milliseconds (the message id's leading part): a reactor message is `<ms>-r<n>`, the `<ms>` its birth.
fn now_millis() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) }

/// The two writes of a reply: the time its turn BEGAN (`turn_at`), then the program whose value is the words. The seat stamps the reply with `turn_at` (`Cliff.speak`), so a reply from a turn that was
/// already running when the person wrote sorts above that message and does not answer it. The start goes first: the seat posts the reply the moment the program speaks.
pub fn reply_writes(id: &str, wid: &str, program: &str, turn_at: f64) -> Vec<Op> {
    vec![
        Op::Wr { wid: format!("{wid}t"), id: id.to_string(), prop: "turn_at".into(), value: json!(turn_at) },
        Op::Wr { wid: wid.to_string(), id: id.to_string(), prop: "code".into(), value: json!(program) },
    ]
}

/// The reactor's answer, written DIRECTLY (id `<ms>-r<n>`): the ChatMessage, its SemText BODY (`mention = True`, so the mind's own words become entities
/// and enter the field), its time row, the chat's two-way message list (`prev`/`next`, as the chat setter links a person's message: so the recall's window can walk
/// back through ANSWERS too, not only the person's messages), the chat's `last` and the doorbell. `at` is the time stamped on it (`clock`, or its question's `at` when the answer is slow).
pub fn message_run(mid: &str, expr: &str, at: &str) -> String {
    format!("id = '{mid}'\nmembrane::Chat:main:message[id] = ChatMessage(text: {expr}, sent_by: 'reactor', at: {at})\nmembrane::Chat:main:message[id]:body = SemText(text: {expr})\nmembrane::Chat:main:message[id]:body.mention = True\nmembrane::Chat:main:time[id]:main = ChatLine(chat: 'main')\nFOR p IN [x for x in [${{'membrane::Chat:main'}}['last']] if x != None]:\n  membrane::Chat:main:message[id].prev = p\n  (p).next = 'membrane::Chat:main:message:' + id\nmembrane::Chat:main.last = 'membrane::Chat:main:message:' + id\n('Doorbell:chat').at = clock")
}

/// The Clifflet that evaluates the reactor's overridable getter pair. Missing/absent getters come back as None.
pub fn reactor_gate_code() -> String {
    format!("join([(p + ' = ' + str(${{'{REACTOR_ID}'}}[p])) for p in ['schedule', 'tool_loop', 'why']], '\\n')")
}

/// Parse the gate Clifflet's lines: `schedule = ...`, `tool_loop = True|False`, `why = ...`.
pub fn parse_reactor_gate(text: &str) -> (Option<String>, bool, Option<String>) {
    let mut schedule = None;
    let mut tool_loop = true;
    let mut why = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("schedule =") {
            let v = v.trim().trim_matches('\'').trim_matches('"');
            if !v.is_empty() && !matches!(v.to_ascii_lowercase().as_str(), "null" | "none") { schedule = Some(v.to_string()); }
        } else if let Some(v) = line.strip_prefix("tool_loop =") {
            let v = v.trim().to_ascii_lowercase();
            tool_loop = match v.as_str() { "false" | "0" | "no" | "off" => false, "true" | "1" | "yes" | "on" => true, _ => true };
        } else if let Some(v) = line.strip_prefix("why =") {
            let v = v.trim().trim_matches('\'').trim_matches('"');
            if !v.is_empty() && !matches!(v.to_ascii_lowercase().as_str(), "null" | "none") { why = Some(v.to_string()); }
        }
    }
    (schedule, tool_loop, why)
}

/// A schedule is `@every <n><s|m|h|d>`, a number of seconds, or a 5-field cron line.
#[derive(Clone, Debug, PartialEq)]
enum ReactorSchedule { Every(f64), Cron { mins: Vec<u32>, hours: Vec<u32>, doms: Vec<u32>, months: Vec<u32>, dows: Vec<u32>, dom_star: bool, dow_star: bool } }

fn parse_cron_field(s: &str, lo: u32, hi: u32) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for part in s.split(',') {
        if part.is_empty() { return Err(format!("empty cron field part in `{s}`")); }
        let (range, step) = match part.split_once('/') {
            Some((r, st)) => (r, st.parse::<u32>().map_err(|_| format!("bad cron step `{st}`"))?),
            None => (part, 1),
        };
        if step == 0 { return Err(format!("cron step must be at least 1 in `{part}`")); }
        let (a, b) = if range == "*" { (lo, hi) }
            else if let Some((x, y)) = range.split_once('-') {
                (x.parse::<u32>().map_err(|_| format!("bad cron number `{x}`"))?, y.parse::<u32>().map_err(|_| format!("bad cron number `{y}`"))?)
            } else { let n = range.parse::<u32>().map_err(|_| format!("bad cron number `{range}`"))?; (n, n) };
        if a < lo || b > hi || a > b { return Err(format!("cron field `{part}` is out of range {lo}-{hi}")); }
        let mut v = a;
        while v <= b { out.push(v); v += step; }
    }
    out.sort_unstable(); out.dedup();
    Ok(out)
}

fn parse_reactor_schedule(text: &str) -> Result<ReactorSchedule, String> {
    let t = text.trim().trim_matches('\'').trim_matches('"').trim();
    if let Some(rest) = t.strip_prefix("@every ") {
        let rest = rest.trim();
        let (n, unit) = rest.split_at(rest.len().saturating_sub(1));
        let n: f64 = n.trim().parse().map_err(|_| format!("bad @every interval `{rest}`"))?;
        if n <= 0.0 { return Err(format!("@every interval must be positive: `{rest}`")); }
        let mult = match unit { "s" => 1.0, "m" => 60.0, "h" => 3600.0, "d" => 86400.0, _ => return Err(format!("bad @every unit `{unit}` (s, m, h or d)")) };
        return Ok(ReactorSchedule::Every(n * mult));
    }
    if let Ok(n) = t.parse::<f64>() { if n > 0.0 { return Ok(ReactorSchedule::Every(n)); } return Err(format!("interval must be positive: `{t}`")); }
    let f: Vec<&str> = t.split_whitespace().collect();
    if f.len() != 5 { return Err(format!("schedule needs @every <n><s|m|h|d>, seconds, or 5 cron fields: `{t}`")); }
    let dom_star = f[2].starts_with('*'); let dow_star = f[4].starts_with('*');
    let mins = parse_cron_field(f[0], 0, 59)?;
    let hours = parse_cron_field(f[1], 0, 23)?;
    let doms = parse_cron_field(f[2], 1, 31)?;
    let months = parse_cron_field(f[3], 1, 12)?;
    let dows: Vec<u32> = parse_cron_field(f[4], 0, 7)?.into_iter().map(|d| if d == 7 { 0 } else { d }).collect();
    Ok(ReactorSchedule::Cron { mins, hours, doms, months, dows, dom_star, dow_star })
}

fn local_tm(epoch: i64) -> libc::tm {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let t = epoch as libc::time_t;
    unsafe { libc::localtime_r(&t, &mut tm); }
    tm
}

fn local_epoch(year: i32, mon: i32, mday: i32, hour: i32, min: i32) -> Option<i64> {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = year; tm.tm_mon = mon; tm.tm_mday = mday; tm.tm_hour = hour; tm.tm_min = min; tm.tm_sec = 0; tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    if t == -1 { None } else { Some(t as i64) }
}

fn cron_next_delay(mins: &[u32], hours: &[u32], doms: &[u32], months: &[u32], dows: &[u32], dom_star: bool, dow_star: bool, now: f64) -> Result<f64, String> {
    let now_i = now.max(0.0) as i64;
    let base = local_tm(now_i);
    for off in 0..1462 {
        let Some(noon) = local_epoch(base.tm_year, base.tm_mon, base.tm_mday + off as i32, 12, 0) else { continue };
        let d = local_tm(noon);
        if !months.contains(&(d.tm_mon as u32 + 1)) { continue; }
        let dom_match = doms.contains(&(d.tm_mday as u32));
        let dow_match = dows.contains(&(d.tm_wday as u32));
        let day_match = if !dom_star && !dow_star { dom_match || dow_match } else { dom_match && dow_match };
        if !day_match { continue; }
        for &h in hours { for &m in mins {
            if let Some(t) = local_epoch(d.tm_year, d.tm_mon, d.tm_mday, h as i32, m as i32) {
                if t > now_i { return Ok((t as f64 - now).max(0.0)); }
            }
        } }
    }
    Err("this cron schedule matches no time within about 4 years".into())
}

/// Seconds until the next scheduled reactor gate check (or interval for `@every`).
pub fn next_schedule_delay(text: &str, now: f64) -> Result<f64, String> {
    match parse_reactor_schedule(text)? {
        ReactorSchedule::Every(s) => Ok(s),
        ReactorSchedule::Cron { mins, hours, doms, months, dows, dom_star, dow_star } => cron_next_delay(&mins, &hours, &doms, &months, &dows, dom_star, dow_star, now),
    }
}

/// The idle minutes at which the nth nudge fires: 1, then 5, then every 15 (20, 35, 50, ...).
pub fn nudge_threshold(level: usize) -> f64 {
    match level { 0 => 1.0, 1 => 5.0, n => 5.0 + 15.0 * (n as f64 - 1.0) }
}

/// Whether the window holds a FRESH change the mind did not make: not its own clifflets (the model's runs) and not its own direct writes (`own`, the `link:<ns>` writer).
pub fn fresh(rows: &[J], own: &str) -> bool {
    rows.iter().any(|r| {
        if is_clifflet(r) { return false; }
        let by = r["by"].as_str().unwrap_or("");
        !by.starts_with("cliff") && by != own
    })
}

/// Whether this tick has something the mind must wake for: a waiting person message or inbox work, a NON-own change on the graph, a shell answer from a
/// command it ran, or a fresh beat. The mind's OWN program result/error is deliberately NOT here: its value is already its reply (the seat built the message
/// from it), so waking on it is the "boop" that made the mind answer the same message again and again. That result is shown in the next window a real wake opens.
pub fn wakes(waiting: bool, changed: bool, shell: bool, beat: bool) -> bool { waiting || changed || shell || beat }

fn is_clifflet(r: &J) -> bool { r["eid"].as_str().unwrap_or("").starts_with("membrane::Cliff:") }

/// The window: the shell's answers (kept whole), then the feed rows rendered as c1f, one line per property, the NEWEST `MAX_N` kept, the rows capped so the whole is at most `MAX_C`. (No filter but the
/// clifflets: the seat already sends only what the mind SUBSCRIBED to.)
/// The conversation so far, most recent last: `(sent_by, text)` for the last `CHAT_SHOW` messages (a message is a leaf under the chat
/// prefix; its body/children have a colon). `sent_by` is `person` when absent, else `reactor` (the mind) or whoever wrote it.
pub fn conversation_from(scan: &[(String, String, J)]) -> Vec<(String, String)> {
    let mut m: std::collections::BTreeMap<String, (String, f64, String)> = std::collections::BTreeMap::new();
    for (eid, prop, val) in scan {
        let Some(id) = eid.strip_prefix("membrane::Chat:main:message:") else { continue };
        if id.is_empty() || id.contains(':') { continue; }
        let e = m.entry(eid.clone()).or_insert(("person".to_string(), 0.0, String::new()));
        match prop.as_str() {
            "sent_by" => { if let Some(s) = val.as_str() { if !s.is_empty() { e.0 = s.to_string(); } } }
            "at" => e.1 = val.as_f64().unwrap_or(0.0),
            "text" => e.2 = val.as_str().unwrap_or("").to_string(),
            _ => {}
        }
    }
    let mut v: Vec<(&str, f64, &str)> = m.values().filter(|(_, _, t)| !t.is_empty()).map(|(by, at, t)| (by.as_str(), *at, t.as_str())).collect();
    v.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let start = v.len().saturating_sub(CHAT_SHOW);
    v[start..].iter().map(|(by, _, t)| (by.to_string(), t.to_string())).collect()
}

/// The changed rows the mind should SEE: the chat is shown as the CONVERSATION (above), so its per-prop rows are dropped from the
/// grouped changes (they are context, not work to react to).
pub fn visible(rows: &[J]) -> Vec<J> {
    rows.iter().filter(|r| !r["eid"].as_str().map_or(false, |e| e.starts_with("membrane::Chat:"))).cloned().collect()
}

pub fn window(rows: &[J], shell: Option<&str>, owed: &[(String, String)], chat: &[(String, String)]) -> String {
    window_capped(rows, shell, owed, chat, MAX_N, MAX_C)
}

/// `window` with explicit bounds: the newest `max_n` entities and at most `max_c` characters.
pub fn window_capped(rows: &[J], shell: Option<&str>, owed: &[(String, String)], chat: &[(String, String)], max_n: usize, max_c: usize) -> String {
    let mut out = String::new();
    // THE CHAT IS THE PRIORITY, FIRST: the waiting person message(s) top the window. Everything below is the rest of the batch (the changes).
    if !owed.is_empty() {
        out.push_str("-- PRIORITY -- THE CHAT: answer the person message(s) below in your FINAL assistant message (after any tool calls), ALL together and BRIEFLY (at most two short paragraphs; one or two sentences for a greeting); do not restate command output you have not seen:\n");
        for (_, text) in owed { out.push_str(&format!("--   message waiting: {}\n", clip(&J::String(text.clone()).to_string(), 240))); }
    } else {
        // nothing waiting: the mind's OWN recent lines as context (continuity), then the changes it must react to.
        let said: Vec<&(String, String)> = chat.iter().filter(|(by, _)| by == "reactor").collect();
        if !said.is_empty() {
            out.push_str("-- WHAT YOU ALREADY SAID (context):\n");
            for (_, text) in said { out.push_str(&format!("--   you: {}\n", clip(text, 240))); }
        }
    }
    // the shell answers (kept whole)
    if let Some(s) = shell { out.push_str(s); }
    // the rest of the batch: the changed rows, GROUPED: entity -> cause -> props (entities and causes in first-seen order; the mind's own clifflets are never shown)
    let mut eorder: Vec<String> = vec![];
    let mut ents: std::collections::HashMap<String, Vec<(String, String, J)>> = std::collections::HashMap::new();
    for r in rows.iter().filter(|r| !is_clifflet(r)) {
        let (Some(eid), Some(prop)) = (r["eid"].as_str(), r["prop"].as_str()) else { continue };
        let e = ents.entry(eid.to_string()).or_insert_with(|| { eorder.push(eid.to_string()); vec![] });
        e.push((r["by"].as_str().unwrap_or("").to_string(), prop.to_string(), r["new"].clone()));
    }
    let shown = &eorder[eorder.len().saturating_sub(max_n)..];
    for eid in shown {
        out.push_str(&format!("-- {eid}\n"));
        let mut corder: Vec<String> = vec![];
        let mut causes: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
        for (by, prop, new) in ents.get(eid).into_iter().flatten() {
            causes.entry(by.clone()).or_insert_with(|| { corder.push(by.clone()); vec![] }).push((prop.clone(), clip(&new.to_string(), 200)));
        }
        for by in &corder {
            out.push_str(&format!("--   by {by}\n"));
            for (prop, val) in &causes[by] { out.push_str(&format!("--     {prop} = {val}\n")); }
        }
    }
    if eorder.len() > shown.len() { out.push_str(&format!("-- and {} earlier entities, not shown\n", eorder.len() - shown.len())); }
    clip(&out, max_c)
}

/// The highest seq in the feed (the next cursor); `None` when there are no rows.
fn head(rows: &[J]) -> Option<i64> { rows.iter().filter_map(|r| r["seq"].as_i64()).max() }

/// The first `n` bytes of `s`, on a character boundary.
fn clip(s: &str, n: usize) -> String {
    if s.len() <= n { return s.to_string(); }
    let mut end = n;
    while !s.is_char_boundary(end) { end -= 1; }
    s[..end].to_string()
}

/// The end of `s`, at most `n` bytes, on a character boundary.
fn tail_of(s: &str, n: usize) -> String {
    if s.len() <= n { return s.to_string(); }
    let mut from = s.len() - n;
    while !s.is_char_boundary(from) { from += 1; }
    s[from..].to_string()
}

/// The text of a turn's reply: what the model said; when it said nothing because its call FAILED, the failure in words (a refused call must never post an empty message: the person saw a finished turn and no reason).
pub fn reply_text(text: &str, status: Option<u16>, body: &str) -> String {
    let t = text.trim();
    match status { Some(s) if t.is_empty() && !(200..300).contains(&s) => format!("I could not answer: {}", http_error(s, body)), _ => t.to_string() }
}

/// What a server's error body says: its `error.message` when it is the usual JSON, else the body itself (the end of it).
fn http_error(status: u16, body: &str) -> String {
    let said = serde_json::from_str::<J>(body.trim()).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_else(|| body.trim().to_string());
    format!("the server answered HTTP {status}{}", if said.is_empty() { String::new() } else { format!(": {}", tail_of(&said, TAIL)) })
}

/// The two numbers of a server's "request (N tokens) exceeds the available context size (C tokens)" answer: (N, C). Anything else is not an overflow.
pub fn parse_overflow(body: &str) -> Option<(u64, u64)> {
    let at = body.find("request (")? + "request (".len();
    let (req, rest) = body[at..].split_once(" tokens)")?;
    let rest = rest.trim_start().strip_prefix("exceeds the available context size (")?;
    let (ctx, _) = rest.split_once(" tokens)")?;
    Some((req.trim().parse().ok()?, ctx.trim().parse().ok()?))
}

const LEFT_OUT: &str = "an earlier tool result of ";

/// A turn outgrew the model's context: the OLDEST tool results are replaced by a note (what was there is gone from the prompt, and the model may run the tool again) until the rest is estimated to fit with room to
/// answer. The estimate is the server's own count: `req` tokens were the characters of the messages now, so what is left costs left/now of `req`. The room (half of the context) is tried, not decided. System and
/// person messages are never touched. False when nothing could be left out (no tool result that is longer than its note), so the caller shows the failure instead of asking again.
pub fn compact_to_fit(msgs: &mut [Msg], req: u64, ctx: u64) -> bool {
    let size = |m: &Msg| m.content.len() + m.tool_calls.as_ref().map(|t| t.to_string().len()).unwrap_or(0);
    let total: usize = msgs.iter().map(size).sum();
    if total == 0 || req == 0 { return false; }
    let per_char = req as f64 / total as f64;
    let mut left = total;
    let mut any = false;
    for m in msgs.iter_mut() {
        if (left as f64) * per_char <= ctx as f64 / 2.0 { break; }
        if m.role != "tool" || m.content.starts_with(&format!("[{LEFT_OUT}")) { continue; }
        let note = format!("[{LEFT_OUT}{} characters was left out to fit the model's context; run the tool again if it is needed]", m.content.len());
        if note.len() >= m.content.len() { continue; }
        left -= m.content.len() - note.len();
        m.content = note; any = true;
    }
    any
}

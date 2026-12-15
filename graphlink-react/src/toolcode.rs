//! Translate the familiar model tools into one c1f block for the seat's GraphLink Clifflet runner.
//! The seat is the only place that can read/write its field; a peer never gets an HTTP door.
use serde_json::Value as J;

fn qs(s: &str) -> String {
    let mut o = String::from("'");
    for c in s.chars() { match c { '\\' => o.push_str("\\\\"), '\'' => o.push_str("\\'"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"), c => o.push(c) } }
    o.push('\''); o
}

fn lit(v: &J) -> String {
    match v {
        J::Null => "None".into(),
        J::Bool(b) => if *b { "True".into() } else { "False".into() },
        J::Number(n) => n.to_string(),
        J::String(s) => qs(s),
        J::Array(a) => format!("[{}]", a.iter().map(lit).collect::<Vec<_>>().join(", ")),
        J::Object(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{}: {}", qs(k), lit(v))).collect::<Vec<_>>().join(", ")),
    }
}

fn spec(args: &J) -> Result<String, String> {
    let s = args["spec"].as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or("tool needs spec (the entity id)")?;
    // The os peer owns only what it observes and Process (graphlink-os README). A read of an `os::` id it does not own is never answered: it stays `pending` for ever and the model keeps waiting.
    // Say what is wrong instead (the model reached for `os::File:`; files are the seat's own `File:<name>`).
    if let Some(rest) = s.strip_prefix("os::") {
        let class = rest.split(':').next().unwrap_or("");
        if !["Process", "Processes", "Host", "Cpu", "Memory", "Mount", "Net"].contains(&class) {
            return Err(format!("the os peer has no `{class}`: `os::` holds Process (spawn programs), Host, Cpu, Memory, Mount, Net and Processes. A file is the seat's own `File:<name>` (create it with {{path}}, read its `text`), not `os::File:`."));
        }
    }
    Ok(s)
}
fn prop(args: &J) -> Option<String> { args["prop"].as_str().filter(|s| !s.is_empty()).map(str::to_string) }
fn text(v: &J) -> String { v.as_str().map(str::to_string).unwrap_or_else(|| lit(v)) }

/// The SQL for entity_query (the seat runs it in the Query.rows GETTER; a setter may not read sql).
pub fn query_sql(args: &J) -> Result<String, String> {
    let q = args["q"].as_str().unwrap_or("");
    if q.trim().is_empty() { return Err("entity_query needs q".into()); }
    let k = args["k"].as_u64().unwrap_or(20).min(100);
    let off = args["offset"].as_u64().unwrap_or(0);
    let count = args["count"].as_bool().unwrap_or(false);
    let mut kind = String::new(); let mut not_kind = String::new(); let mut name = String::new(); let mut find = String::new();
    for term in q.split('&').map(str::trim) {
        if let Some(v) = term.strip_prefix("kind!") { not_kind = v.trim_start_matches(':').to_string(); }
        else if let Some(v) = term.strip_prefix("kind:") { kind = v.to_string(); }
        else if let Some(v) = term.strip_prefix("name~:") { name = v.to_string(); }
        else if let Some((_, v)) = term.split_once("text~:") { find = v.to_string(); }
        else if term.starts_with("match") || term.starts_with("optional match") { return Err("entity_query: match queries are not built over GraphLink; use run_cliff with a c1f block".into()); }
    }
    let esc = |s: &str| s.replace('\\', "\\\\").replace('\'', "''");
    let where_kind = if kind.is_empty() { "1=1".to_string() } else { format!("lower(json_extract(body,'$.cls')) = lower('{}')", esc(&kind)) };
    let where_not = if not_kind.is_empty() { "1=1".to_string() } else { format!("lower(json_extract(body,'$.cls')) != lower('{}')", esc(&not_kind)) };
    let where_name = if name.is_empty() { "1=1".to_string() } else { format!("substr(k,1,{}) = '{}'", name.len(), esc(&name)) };
    let where_text = if find.is_empty() { "1=1".to_string() } else { format!("instr(lower(coalesce(json_extract(body,'$.props.text'),'')), lower('{}')) > 0", esc(&find)) };
    if count { Ok(format!("SELECT count(*) AS n FROM c_field WHERE {} AND {} AND {} AND {}", where_kind, where_not, where_name, where_text)) }
    else { Ok(format!("SELECT k, json_extract(body,'$.cls') AS cls FROM c_field WHERE {} AND {} AND {} AND {} ORDER BY k LIMIT {} OFFSET {}", where_kind, where_not, where_name, where_text, k, off)) }
}

/// The class a constructor names: the segment after the namespace and before the key (`goals::Goal:k` -> Goal,
/// `Note:k` -> Note). `split_once(':')` gave `goals` for a namespaced id and produced `goals(...)` (not c1f).
fn ctor_class(s: &str) -> Result<&str, String> {
    let (left, _) = s.rsplit_once(':').ok_or("entity_create needs <Class>:<key>")?;
    let after_ns = left.rsplit("::").next().unwrap_or(left);
    let cls = after_ns.split(':').next().unwrap_or("");
    if cls.is_empty() { Err(format!("entity_create needs <Class>:<key>, got `{s}`")) } else { Ok(cls) }
}

/// The one c1f block a familiar tool becomes.
pub fn code(tool: &str, args: &J) -> Result<String, String> {
    match tool {
        "run_cliff" => {
            let code = args["code"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string).ok_or_else(|| "run_cliff needs code (a c1f block)".to_string())?;
            let first = code.trim_start().split_whitespace().next().unwrap_or("");
            if ["entity_query", "entity_read", "entity_write", "entity_create", "entity_update", "entity_delete", "pack_read", "pack_write"].contains(&first) {
                return Err(format!("run_cliff is a c1f block, not a tool: `{first}` is a separate tool. Call {first} with its arguments, or write an expression in the block."));
            }
            Ok(code.to_string())
        },
        "entity_read" => {
            let s = spec(args)?;
            let props: Vec<String> = args["props"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
            if props.is_empty() { Ok(format!("meta({})", qs(&s))) }
            else {
                let list = props.iter().map(|p| qs(p)).collect::<Vec<_>>().join(", ");
                Ok(format!("join([(p + ' = null: ' + str(why(${{{}}}[p]))) if ${{{}}}[p] == None else (p + ' = ' + str(${{{}}}[p])) for p in [{}]], '\\n')", qs(&s), qs(&s), qs(&s), list))
            }
        }
        "entity_write" => {
            let s = spec(args)?;
            let over = args.get("value").cloned().unwrap_or(J::Null);
            if prop(args).is_none() && over.is_null() { Ok(format!("(${{{}}}) = None", qs(&s))) }
            else {
                let p = prop(args).ok_or("entity_write needs prop (or value: null with no prop)")?;
                Ok(format!("(${{{}}}).[{}] = {}", qs(&s), qs(&p), lit(&over)))
            }
        }
        "entity_create" => {
            let s = spec(args)?;
            let cls = ctor_class(&s)?;
            let props = args["props"].as_object().ok_or("entity_create needs props {name: value}")?;
            // the engine's constructor names its properties bare (`Goal(text: 'x')`); a quoted name is a parse error
            if let Some(bad) = props.keys().find(|k| !is_name(k)) { return Err(format!("entity_create: {bad:?} is not a property name (letters, digits and _)")); }
            let body = props.iter().map(|(k, v)| format!("{}: {}", k, lit(v))).collect::<Vec<_>>().join(", ");
            Ok(format!("(${{{}}}) = {}({})", qs(&s), cls, body))
        }
        "entity_update" => {
            let s = spec(args)?;
            let props = args["props"].as_object().ok_or("entity_update needs props {name: value}")?;
            let lines = props.iter().map(|(k, v)| format!("(${{{}}}).[{}] = {}", qs(&s), qs(k), lit(v))).collect::<Vec<_>>();
            Ok(lines.join("\n"))
        }
        "entity_delete" => { let s = spec(args)?; Ok(format!("(${{{}}}) = None", qs(&s))) }
        "pack_write" => {
            let name = args["name"].as_str().filter(|s| !s.is_empty()).ok_or("pack_write needs name")?;
            let text = args["text"].as_str().unwrap_or("");
            Ok(format!("(${{{}}}).[{}] = {}", qs(&format!("Pack:{name}")), qs("text"), qs(text)))
        }
        "pack_read" => {
            let name = args["name"].as_str().filter(|s| !s.is_empty()).ok_or("pack_read needs name")?;
            Ok(format!("join([p + ' = ' + str(${{{}}}[p]) for p in ['state', 'error']], '\\n')", qs(&format!("Pack:{name}"))))
        }
        "entity_query" => Ok(format!("sql({})", qs(&query_sql(args)?))),
        other => Err(format!("{other} is not a GraphLink tool")),
    }
}

fn is_name(k: &str) -> bool { let mut c = k.chars(); c.next().is_some_and(|f| f.is_ascii_alphabetic() || f == '_') && c.all(|x| x.is_ascii_alphanumeric() || x == '_') }

pub fn _text(v: &J) -> String { text(v) }

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entity_create_uses_the_class_after_the_namespace() {
        let c = code("entity_create", &json!({"spec":"goals::Goal:g","props":{"text":"x"}})).unwrap();
        assert_eq!(c, "(${'goals::Goal:g'}) = Goal(text: 'x')");
        let c = code("entity_create", &json!({"spec":"Note:n1","props":{"text":"x"}})).unwrap();
        assert_eq!(c, "(${'Note:n1'}) = Note(text: 'x')");
        let c = code("entity_create", &json!({"spec":"membrane::Chat:main:message:m","props":{"text":"x"}})).unwrap();
        assert_eq!(c, "(${'membrane::Chat:main:message:m'}) = Chat(text: 'x')");
    }

    #[test]
    fn entity_create_names_its_properties_bare_and_refuses_a_name_that_is_not_one() {
        let c = code("entity_create", &json!({"spec":"goals::Goal:g","props":{"text":"the user's","max_plans":6}})).unwrap();
        assert_eq!(c, "(${'goals::Goal:g'}) = Goal(text: 'the user\\'s', max_plans: 6)");
        assert!(code("entity_create", &json!({"spec":"Note:n","props":{"a b":"x"}})).is_err());
    }

    #[test]
    fn an_os_id_the_peer_does_not_own_is_refused_with_what_to_use() {
        for tool in ["entity_read", "entity_write", "entity_create"] {
            let e = code(tool, &json!({"spec":"os::File:jirash","prop":"text","props":{"path":"/x"}})).unwrap_err();
            assert!(e.contains("`File:<name>`") && e.contains("Process"), "{tool}: {e}");
        }
        assert!(code("entity_read", &json!({"spec":"os::Process:p","props":["status"]})).is_ok());
        assert!(code("entity_read", &json!({"spec":"os::Host:main","props":["hostname"]})).is_ok());
        assert!(code("entity_read", &json!({"spec":"File:jirash","props":["text"]})).is_ok());
    }
}

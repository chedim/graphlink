//! The web search behind a `Query` entity: one function, today Tavily's search API (`POST /search`, `Authorization: Bearer <key>`). Another service replaces this module and nothing else. The key is the vault secret `tavily`, read from the store by name when the request is built; it is on no entity, in no log and in no message, and there is no environment fallback. Only what the seat wrote is sent: the service's own defaults answer for the rest.
use crate::client;
use graphlink_vault::Store;
use serde_json::{json, Map, Value as J};
use std::time::{SystemTime, UNIX_EPOCH};

/// The endpoint of the service; the environment variable `GRAPHLINK_SEARCH_URL` of the peer overrides it.
pub const ENDPOINT: &str = "https://api.tavily.com/search";
/// the name of the secret in the vault
pub const SECRET: &str = "tavily";

/// What the seat wrote on a Query, checked: the refusal says which prop is wrong.
pub fn check(props: &J) -> Result<(), String> {
    match props.get("text") { Some(J::String(t)) if !t.is_empty() => {} _ => return Err("refused: text (the question) is needed".into()) }
    match props.get("site") {
        None | Some(J::Null) => {}
        Some(J::String(_)) => {}
        Some(J::Array(a)) if a.iter().all(J::is_string) => {}
        Some(_) => return Err("refused: site is a domain or a list of domains".into()),
    }
    for p in ["recent", "count"] {
        match props.get(p) { None | Some(J::Null) => {} Some(v) if v.as_u64().is_some() => {} Some(_) => return Err(format!("refused: {p} is a whole number")) }
    }
    Ok(())
}

/// The results of the question in `props` (`text`, `site`, `recent`, `count`): a list of `{title, url, snippet}`, or why not, in plain words.
pub fn search(props: &J, store: &dyn Store) -> Result<Vec<J>, String> {
    let how = format!("write it as vault::Secret:{SECRET} (create it with a value)");
    let key = match store.get(SECRET) {
        Ok(Some(k)) if !k.is_empty() => k,
        Ok(_) => return Err(format!("the search key is not set: the secret {SECRET} is not in the vault; {how}")),
        Err(e) => return Err(format!("the search key cannot be read: the secret {SECRET} is needed and the vault's store failed ({e}); {how} once the machine has a secret store")),
    };
    let mut body = Map::new();
    body.insert("query".into(), props["text"].clone());
    match props.get("site") {
        Some(J::String(s)) => { body.insert("include_domains".into(), json!([s])); }
        Some(J::Array(a)) => { body.insert("include_domains".into(), J::Array(a.clone())); }
        _ => {}
    }
    if let Some(n) = props.get("recent").and_then(J::as_u64) { body.insert("start_date".into(), json!(days_ago(n))); }
    if let Some(n) = props.get("count").and_then(J::as_u64) { body.insert("max_results".into(), json!(n)); }
    let url = std::env::var("GRAPHLINK_SEARCH_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| ENDPOINT.to_string());
    let req = json!({"url": url, "method": "POST", "headers": {"Content-Type": "application/json"}, "body": J::Object(body).to_string()});
    let r = client::request_with(&req, Some(key), &mut |_| {}).map_err(|e| format!("no network, or the search service cannot be reached: {e}"))?;
    let text = r.body.unwrap_or_default();
    if !(200..300).contains(&r.http_status) { return Err(format!("the search service refused the request ({}){}", r.head, if text.is_empty() { String::new() } else { format!(": {text}") })); }
    let v: J = serde_json::from_str(&text).map_err(|e| format!("the search service answered something that is not JSON: {e}"))?;
    let list = v.get("results").and_then(J::as_array).ok_or("the search service answered without results")?;
    let s = |r: &J, k: &str| r.get(k).and_then(J::as_str).unwrap_or("").to_string();
    Ok(list.iter().map(|r| json!({"title": s(r, "title"), "url": s(r, "url"), "snippet": s(r, "content")})).collect())
}

/// The date `n` whole days ago (UTC) as YYYY-MM-DD.
fn days_ago(n: u64) -> String {
    let today = (SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 86400) as i64;
    let d = today - n as i64 + 719468;
    let era = d.div_euclid(146097); let doe = d.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", yoe + era * 400 + i64::from(m <= 2), m, day)
}

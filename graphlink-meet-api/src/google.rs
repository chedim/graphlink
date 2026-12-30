//! Google's side: the OAuth2 refresh-token flow and the Meet REST API v2 calls. The three secrets (`google-client-id`, `google-client-secret`, `google-refresh-token`) are read from the vault's store by name when a token is needed; the access token lives in this struct's memory and nowhere else: not on an entity, in a log or in an error.
use graphlink_http::client;
use graphlink_vault::Store;
use serde_json::{json, Value as J};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const API: &str = "https://meet.googleapis.com/v2";
pub const TOKEN: &str = "https://oauth2.googleapis.com/token";
pub const CLIENT_ID: &str = "google-client-id";
pub const CLIENT_SECRET: &str = "google-client-secret";
pub const REFRESH_TOKEN: &str = "google-refresh-token";

/// The two urls the peer talks to; the environment (`GRAPHLINK_MEET_API_URL`, `GRAPHLINK_MEET_TOKEN_URL`) names others (a test server).
#[derive(Clone, Debug)]
pub struct Endpoints { pub api: String, pub token: String }
impl Endpoints {
    pub fn from_env() -> Endpoints {
        let var = |k: &str, d: &str| std::env::var(k).ok().filter(|u| !u.is_empty()).unwrap_or_else(|| d.to_string());
        Endpoints { api: var("GRAPHLINK_MEET_API_URL", API), token: var("GRAPHLINK_MEET_TOKEN_URL", TOKEN) }
    }
}

pub type Props = Vec<(String, J)>;

pub struct Google { ep: Endpoints, store: Arc<dyn Store>, token: Mutex<Option<(String, Instant, Duration)>> }

impl Google {
    pub fn new(ep: Endpoints, store: Arc<dyn Store>) -> Google { Google { ep, store, token: Mutex::new(None) } }

    fn secret(&self, name: &str) -> Result<String, String> {
        let how = format!("write it as vault::Secret:{name} (create it with a value)");
        match self.store.get(name) {
            Ok(Some(v)) if !v.is_empty() => Ok(v),
            Ok(_) => Err(format!("the secret {name} is not in the vault; {how}")),
            Err(e) => Err(format!("the secret {name} is needed and the vault's store failed ({e}); {how} once the machine has a secret store")),
        }
    }

    /// A new access token from the refresh token; kept in memory with its life.
    fn refresh(&self) -> Result<String, String> {
        let form = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "refresh_token")
            .append_pair("client_id", &self.secret(CLIENT_ID)?)
            .append_pair("client_secret", &self.secret(CLIENT_SECRET)?)
            .append_pair("refresh_token", &self.secret(REFRESH_TOKEN)?)
            .finish();
        let req = json!({"url": self.ep.token, "method": "POST", "headers": {"Content-Type": "application/x-www-form-urlencoded"}, "body": form});
        let r = client::request(&req, &mut |_| {}).map_err(|e| format!("no network, or Google's token endpoint cannot be reached: {e}"))?;
        let v: J = serde_json::from_str(r.body.as_deref().unwrap_or("")).unwrap_or(J::Null);
        if !(200..300).contains(&r.http_status) {
            // only Google's two named fields: nothing else of the answer is repeated
            let s = |k: &str| v.get(k).and_then(J::as_str).unwrap_or("");
            return Err(format!("Google refused to refresh the access token ({}): {} {}; the refresh token, the client id and the client secret are the vault secrets {REFRESH_TOKEN}, {CLIENT_ID} and {CLIENT_SECRET}", r.head, s("error"), s("error_description")));
        }
        let tok = v.get("access_token").and_then(J::as_str).filter(|t| !t.is_empty()).ok_or("Google's token endpoint answered without an access token")?.to_string();
        let life = Duration::from_secs(v.get("expires_in").and_then(J::as_u64).unwrap_or(0));
        *self.token.lock().unwrap() = Some((tok.clone(), Instant::now(), life));
        Ok(tok)
    }

    /// The token held, or a new one when none is held or its life is over.
    fn token(&self) -> Result<String, String> {
        if let Some((t, at, life)) = self.token.lock().unwrap().as_ref() { if at.elapsed() < *life { return Ok(t.clone()); } }
        self.refresh()
    }

    /// One call of the API: `path` is `/spaces...`; a 401 refreshes the token and calls once more.
    pub fn call(&self, method: &str, path: &str, body: Option<J>) -> Result<J, String> {
        let mut req = json!({"url": format!("{}{}", self.ep.api, path), "method": method, "headers": {"Content-Type": "application/json"}});
        if let Some(b) = body { req["body"] = json!(b.to_string()); }
        let mut token = self.token()?;
        let mut again = true;
        loop {
            let r = client::request_with(&req, Some(token.clone()), &mut |_| {}).map_err(|e| format!("no network, or Google's Meet API cannot be reached: {e}"))?;
            if r.http_status == 401 && again { again = false; token = self.refresh()?; continue; }
            let text = r.body.unwrap_or_default();
            let v: J = serde_json::from_str(&text).unwrap_or(J::Null);
            if (200..300).contains(&r.http_status) { return Ok(v); }
            let e = &v["error"];
            let (st, msg) = (e["status"].as_str().unwrap_or(""), e["message"].as_str().unwrap_or(""));
            return Err(format!("Google refused the request ({}){}{}", r.head, if st.is_empty() { String::new() } else { format!(" {st}") }, if msg.is_empty() { String::new() } else { format!(": {msg}") }));
        }
    }

    /// Every item of a list call, page after page.
    fn list(&self, path: &str, query: &[(&str, String)], field: &str) -> Result<Vec<J>, String> {
        let mut out = vec![];
        let mut page: Option<String> = None;
        loop {
            let mut q = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in query { q.append_pair(k, v); }
            q.append_pair("pageSize", "100");
            if let Some(p) = &page { q.append_pair("pageToken", p); }
            let v = self.call("GET", &format!("{path}?{}", q.finish().replace('+', "%20")), None)?;
            if let Some(a) = v.get(field).and_then(J::as_array) { out.extend(a.iter().cloned()); }
            match v.get("nextPageToken").and_then(J::as_str).filter(|t| !t.is_empty()) { Some(t) => page = Some(t.to_string()), None => return Ok(out) }
        }
    }
}

fn s(v: &J, k: &str) -> Option<String> { v.get(k).and_then(J::as_str).filter(|t| !t.is_empty()).map(String::from) }
/// the last part of a resource name: `conferenceRecords/c1` -> `c1`
fn last(name: &str) -> &str { name.rsplit('/').next().unwrap_or(name) }
fn put(p: &mut Props, k: &str, v: Option<String>) { if let Some(v) = v { p.push((k.into(), json!(v))); } }

/// `spaces.create`; `access` is passed through as given.
pub fn create_space(g: &Google, access: Option<&str>) -> Result<Props, String> {
    let body = match access { Some(a) => json!({"config": {"accessType": a}}), None => json!({}) };
    let v = g.call("POST", "/spaces", Some(body))?;
    let mut p = Props::new();
    put(&mut p, "name", s(&v, "name"));
    put(&mut p, "meeting_uri", s(&v, "meetingUri"));
    put(&mut p, "meeting_code", s(&v, "meetingCode"));
    put(&mut p, "access", v.get("config").and_then(|c| s(c, "accessType")));
    Ok(p)
}

/// `spaces.endActiveConference` of the space `name` (`spaces/<id>`).
pub fn end_conference(g: &Google, name: &str) -> Result<(), String> { g.call("POST", &format!("/{name}:endActiveConference"), Some(json!({}))).map(|_| ()) }

/// The conference ids of a space given as a resource name, a meeting code or a meeting url.
pub fn search(g: &Google, space: &str) -> Result<Props, String> {
    let filter = if space.starts_with("spaces/") { format!("space.name = \"{space}\"") } else { format!("space.meeting_code = \"{}\"", last(space.trim_end_matches('/'))) };
    let all = g.list("/conferenceRecords", &[("filter", filter)], "conferenceRecords")?;
    let ids: Vec<J> = all.iter().filter_map(|c| s(c, "name")).map(|n| json!(last(&n))).collect();
    Ok(vec![("conferences".into(), J::Array(ids))])
}

/// A conference record with its participants, transcripts and recordings.
pub fn conference(g: &Google, id: &str) -> Result<Props, String> {
    let id = last(id);
    let rec = g.call("GET", &format!("/conferenceRecords/{id}"), None)?;
    let mut p = Props::new();
    put(&mut p, "start", s(&rec, "startTime"));
    put(&mut p, "end", s(&rec, "endTime"));
    put(&mut p, "space", s(&rec, "space"));
    let parts: Vec<J> = g.list(&format!("/conferenceRecords/{id}/participants"), &[], "participants")?.iter().map(|x| {
        let mut o = serde_json::Map::new();
        o.insert("name".into(), json!(display_name(x).unwrap_or_else(|| s(x, "name").unwrap_or_default())));
        if let Some(t) = s(x, "earliestStartTime") { o.insert("start".into(), json!(t)); }
        if let Some(t) = s(x, "latestEndTime") { o.insert("end".into(), json!(t)); }
        J::Object(o)
    }).collect();
    p.push(("participants".into(), J::Array(parts)));
    let items = |field: &str, dest: &str, uri_key: &str, out_key: &str| -> Result<J, String> {
        let list = g.list(&format!("/conferenceRecords/{id}/{field}s"), &[], &format!("{field}s"))?;
        Ok(J::Array(list.iter().map(|x| {
            let mut o = serde_json::Map::new();
            o.insert("id".into(), json!(format!("{id}/{}", last(&s(x, "name").unwrap_or_default()))));
            o.insert("state".into(), json!(s(x, "state").unwrap_or_default()));
            if let Some(u) = x.get(dest).and_then(|d| s(d, uri_key)) { o.insert(out_key.into(), json!(u)); }
            J::Object(o)
        }).collect()))
    };
    p.push(("transcripts".into(), items("transcript", "docsDestination", "exportUri", "docs_uri")?));
    p.push(("recordings".into(), items("recording", "driveDestination", "exportUri", "drive_uri")?));
    Ok(p)
}

fn display_name(participant: &J) -> Option<String> {
    ["signedinUser", "anonymousUser", "phoneUser"].iter().find_map(|k| participant.get(k).and_then(|u| s(u, "displayName")))
}

/// The entries of the transcript `<conference>/<transcript>`, the speaker by display name.
pub fn transcript(g: &Google, id: &str) -> Result<Props, String> {
    let (conf, tr) = id.split_once('/').filter(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('/')).ok_or("a Transcript is named <conference>/<transcript>: the id a Conference lists in its transcripts")?;
    let names: std::collections::HashMap<String, String> = g.list(&format!("/conferenceRecords/{conf}/participants"), &[], "participants")?.iter()
        .filter_map(|x| Some((s(x, "name")?, display_name(x)?))).collect();
    let entries = g.list(&format!("/conferenceRecords/{conf}/transcripts/{tr}/entries"), &[], "transcriptEntries")?;
    let rows: Vec<J> = entries.iter().map(|e| {
        let who = s(e, "participant").unwrap_or_default();
        json!({"participant": names.get(&who).cloned().unwrap_or(who), "text": s(e, "text").unwrap_or_default(), "start": s(e, "startTime").unwrap_or_default()})
    }).collect();
    Ok(vec![("entries".into(), J::Array(rows))])
}

//! A fake Google Meet for the tests: one tiny page that mimics the DOM `src/dom.js` guesses at (a pre-join screen with a name field, a microphone and a camera button and a join button; a lobby; the call with participants, captions, chat and a Leave button; the end), and the server state the test plays the other people with. It mimics OUR GUESSES of Meet's DOM, not Meet's DOM.
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct State {
    pub lobby: bool,
    pub admitted: bool,
    pub ended: bool,
    pub declined: bool,
    pub captions: Vec<(String, String)>,
    pub chat: Vec<(String, String)>,
    pub people: Vec<String>,
    /// what the peer joined with: (name, microphone on, camera on)
    pub joined: Option<(String, bool, bool)>,
    pub left: bool,
    /// the microphone as the page's button has it now (it starts on, like Meet's pre-join; the peer turns it off to join)
    pub mic: bool,
    /// how many times the microphone button was clicked in the call
    pub mic_clicks: u32,
    /// how many times /new was asked for (Meet's way to make an instant meeting)
    pub new_hits: u32,
}

#[derive(Clone)]
pub struct Fake { pub base: String, pub st: Arc<Mutex<State>> }

impl Fake {
    pub fn start() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let st = Arc::new(Mutex::new(State { mic: true, ..State::default() }));
        let s2 = st.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let st = s2.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 8192];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    if target.split('?').next() == Some("/new") {
                        st.lock().unwrap().new_hits += 1;
                        let _ = write!(s, "HTTP/1.1 302 Found\r\nlocation: /mak-emee-tin\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                        return;
                    }
                    let (ctype, body) = route(&st, &target);
                    let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: {ctype}; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body);
                });
            }
        });
        Fake { base, st }
    }
    pub fn url(&self) -> String { format!("{}/abc-defg-hij", self.base) }
    pub fn wall_url(&self) -> String { format!("{}/sig-nwal-lll", self.base) }
    pub fn lobby(&self) { self.st.lock().unwrap().lobby = true; }
    pub fn admit(&self) { self.st.lock().unwrap().admitted = true; }
    pub fn decline(&self) { self.st.lock().unwrap().declined = true; }
    pub fn end(&self) { self.st.lock().unwrap().ended = true; }
    pub fn people(&self, p: &[&str]) { self.st.lock().unwrap().people = p.iter().map(|s| s.to_string()).collect(); }
    /// a caption block as Meet shows it: the same speaker's block grows, a new speaker is a new block
    pub fn caption(&self, who: &str, text: &str) {
        let mut g = self.st.lock().unwrap();
        match g.captions.iter_mut().find(|c| c.0 == who) { Some(c) => c.1 = text.into(), None => g.captions.push((who.into(), text.into())) }
    }
    pub fn chat(&self, who: &str, text: &str) { self.st.lock().unwrap().chat.push((who.into(), text.into())); }
    pub fn joined(&self) -> Option<(String, bool, bool)> { self.st.lock().unwrap().joined.clone() }
    pub fn chat_from(&self, who: &str) -> Vec<String> { self.st.lock().unwrap().chat.iter().filter(|c| c.0 == who).map(|c| c.1.clone()).collect() }
    /// the address /new redirects to
    pub fn made_url(&self) -> String { format!("{}/mak-emee-tin", self.base) }
    pub fn new_hits(&self) -> u32 { self.st.lock().unwrap().new_hits }
    pub fn mic(&self) -> bool { self.st.lock().unwrap().mic }
    pub fn mic_clicks(&self) -> u32 { self.st.lock().unwrap().mic_clicks }
    pub fn left(&self) -> bool { self.st.lock().unwrap().left }
}

fn query(target: &str, key: &str) -> String {
    let q = target.split_once('?').map(|x| x.1).unwrap_or("");
    q.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == key).map(|(_, v)| unpercent(v)).unwrap_or_default()
}
fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => { out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap_or(b'?')); i += 3; }
            b'+' => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn route(st: &Mutex<State>, target: &str) -> (&'static str, String) {
    let path = target.split('?').next().unwrap_or("/");
    match path {
        "/api/state" => {
            let g = st.lock().unwrap();
            ("application/json", json!({"lobby": g.lobby, "admitted": g.admitted, "ended": g.ended, "declined": g.declined, "captions": g.captions, "chat": g.chat, "people": g.people}).to_string())
        }
        "/api/joined" => { st.lock().unwrap().joined = Some((query(target, "name"), query(target, "mic") == "1", query(target, "cam") == "1")); ("application/json", "{}".into()) }
        "/api/mic" => { let mut g = st.lock().unwrap(); g.mic = query(target, "on") == "1"; if query(target, "call") == "1" { g.mic_clicks += 1; } ("application/json", "{}".into()) }
        "/api/left" => { st.lock().unwrap().left = true; ("application/json", "{}".into()) }
        "/api/send" => { st.lock().unwrap().chat.push(("You".into(), query(target, "text"))); ("application/json", "{}".into()) }
        "/sig-nwal-lll" => ("text/html", r#"<html><body><h1>Sign in to join this meeting</h1><a href="/x">Sign in</a></body></html>"#.into()),
        _ => ("text/html", PAGE.replace("JOIN_LABEL", if st.lock().unwrap().lobby { "Ask to join" } else { "Join now" })),
    }
}

const PAGE: &str = r#"<html><head><title>Meet</title></head><body style="font-family:sans-serif">
<div id="pre"><input aria-label="Your name" id="n" style="width:200px"><br>
<button id="mic" aria-label="Turn off microphone" style="width:120px;height:30px">mic</button>
<button id="cam" aria-label="Turn off camera" style="width:120px;height:30px">cam</button><br>
<button id="join" style="width:120px;height:30px">JOIN_LABEL</button></div>
<div id="wait" style="display:none">Asking to be let in...</div>
<div id="denied" style="display:none">The host denied your request to join</div>
<div id="over" style="display:none"></div>
<div id="call" style="display:none">
 <button id="cmic" aria-label="Turn off microphone" style="width:100px;height:30px">mic</button>
 <button id="leave" aria-label="Leave call" style="width:100px;height:30px">Leave</button>
 <button id="cc" aria-label="Turn on captions" style="width:100px;height:30px">CC</button>
 <button id="chatb" aria-label="Chat with everyone" style="width:100px;height:30px">Chat</button>
 <div id="people"></div><div id="caps"></div>
 <div id="chat" style="display:none"><div id="msgs"></div><textarea aria-label="Send a message" id="ta" style="width:200px;height:40px"></textarea></div>
</div>
<script>
var mic=true,cam=true,phase='pre',ccOn=false,chatOn=false,last={};
function $(i){return document.getElementById(i)}
function show(){ ['pre','wait','denied','over','call'].forEach(function(x){$(x).style.display=(x===phase)?'block':'none'}); }
function tog(b,on,w){ b.setAttribute('aria-label',(on?'Turn off ':'Turn on ')+w); }
function setmic(){tog($('mic'),mic,'microphone');tog($('cmic'),mic,'microphone')}
$('mic').onclick=function(){mic=!mic;setmic();fetch('/api/mic?on='+(mic?1:0))};
$('cmic').onclick=function(){mic=!mic;setmic();fetch('/api/mic?call=1&on='+(mic?1:0))};
$('cam').onclick=function(){cam=!cam;tog($('cam'),cam,'camera')};
function enter(){ phase='call'; show(); fetch('/api/joined?name='+encodeURIComponent($('n').value)+'&mic='+(mic?1:0)+'&cam='+(cam?1:0)); }
$('join').onclick=function(){ if(!$('n').value) return; if($('join').textContent==='Ask to join'){phase='wait';show();} else enter(); };
$('cc').onclick=function(){ccOn=true;$('cc').setAttribute('aria-label','Turn off captions')};
$('chatb').onclick=function(){chatOn=true;$('chat').style.display='block'};
$('leave').onclick=function(){phase='over';$('over').textContent='You left the meeting';show();fetch('/api/left')};
$('ta').addEventListener('keydown',function(e){ if(e.key==='Enter'){ e.preventDefault(); fetch('/api/send?text='+encodeURIComponent($('ta').value)); $('ta').value=''; } });
function esc(s){return s.replace(/[&<>]/g,function(c){return {'&':'&amp;','<':'&lt;','>':'&gt;'}[c]})}
function poll(){ fetch('/api/state').then(function(r){return r.json()}).then(function(s){
  if(phase==='wait'&&s.declined){phase='denied';show();}
  if(phase==='wait'&&s.admitted) enter();
  if(phase==='call'&&s.ended){phase='over';$('over').textContent='The meeting has ended';show();}
  $('people').innerHTML=s.people.map(function(p,i){return '<div data-participant-id="'+i+'"><span data-participant-name>'+esc(p)+'</span></div>'}).join('');
  $('caps').innerHTML=ccOn?s.captions.map(function(c){return '<div data-caption-block><span data-caption-speaker>'+esc(c[0])+'</span><span data-caption-text>'+esc(c[1])+'</span></div>'}).join(''):'';
  $('msgs').innerHTML=chatOn?s.chat.map(function(c,i){return '<div data-message-id="'+i+'"><b data-sender-name>'+esc(c[0])+'</b><span data-message-text>'+esc(c[1])+'</span></div>'}).join(''):'';
}).catch(function(){}); }
setInterval(poll,50); show();
</script></body></html>"#;

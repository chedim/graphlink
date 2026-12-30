//! A small web site for the tests: a link, a form with an input and a button, a script that changes the DOM after a moment, a tall page.
use std::io::{Read, Write};
use std::net::TcpListener;

pub fn serve() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                let body = page(&path);
                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body);
            });
        }
    });
    base
}

fn page(path: &str) -> String {
    match path.split('?').next().unwrap_or("/") {
        "/one" => r#"<html><head><title>Page One</title></head><body><h1>First page</h1><p>Hello reader.</p><a href="/two">go to two</a></body></html>"#.into(),
        "/two" => r#"<html><head><title>Page Two</title></head><body><h1>Second page</h1><p style="display:none">hidden words</p></body></html>"#.into(),
        "/form" => r#"<html><head><title>Form</title></head><body><input id="q" type="text" placeholder="your name"><button id="go" onclick="document.getElementById('out').textContent='hello '+document.getElementById('q').value">Greet</button><div id="out"></div><div id="key"></div>
<script>document.getElementById('q').addEventListener('keydown',function(e){document.getElementById('key').textContent='pressed '+e.key});</script></body></html>"#.into(),
        "/late" => r#"<html><head><title>Late</title></head><body><p>early text</p><script>setTimeout(function(){var p=document.createElement('p');p.textContent='late text arrived';document.body.appendChild(p);var b=document.createElement('button');b.textContent='Late button';document.body.appendChild(b)},400)</script></body></html>"#.into(),
        "/tall" => r#"<html><head><title>Tall</title></head><body><div style="height:5000px">top</div><button id="bottom">at the bottom</button><div id="y"></div><script>window.addEventListener('scroll',function(){document.getElementById('y').textContent='scrolled '+(window.scrollY>1000?'far':'little')})</script></body></html>"#.into(),
        _ => "<html><body>nothing</body></html>".into(),
    }
}

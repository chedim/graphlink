//! The wire of LSP: a JSON message after the header `Content-Length: <bytes>` and an empty line (CRLF). `encode` makes one; a `Decoder` takes the bytes as they come and gives the whole messages.
use serde_json::Value as J;

pub fn encode(msg: &J) -> Vec<u8> {
    let body = msg.to_string();
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

#[derive(Default)]
pub struct Decoder { buf: Vec<u8> }

impl Decoder {
    pub fn new() -> Decoder { Decoder::default() }
    pub fn feed(&mut self, bytes: &[u8]) { self.buf.extend_from_slice(bytes); }
    /// The next whole message, `Ok(None)` when more bytes are needed, an error when the stream is not LSP (the caller ends the server: nothing after it can be trusted).
    pub fn next(&mut self) -> Result<Option<J>, String> {
        let Some(end) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") else { return Ok(None) };
        let head = String::from_utf8_lossy(&self.buf[..end]).to_string();
        let len = head.lines().find_map(|l| { let (k, v) = l.split_once(':')?; if k.trim().eq_ignore_ascii_case("content-length") { v.trim().parse::<usize>().ok() } else { None } })
            .ok_or_else(|| format!("a header without Content-Length: {head:?}"))?;
        let start = end + 4;
        if self.buf.len() < start + len { return Ok(None); }
        let body: Vec<u8> = self.buf[start..start + len].to_vec();
        self.buf.drain(..start + len);
        serde_json::from_slice(&body).map(Some).map_err(|e| format!("a message that is not JSON: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_message_goes_through_the_wire_and_back() {
        let m = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"text": "é€"}});
        let mut d = Decoder::new();
        d.feed(&encode(&m));
        assert_eq!(d.next().unwrap(), Some(m), "the length counts bytes, not letters");
        assert_eq!(d.next().unwrap(), None);
    }

    #[test]
    fn a_message_that_arrives_in_pieces_is_whole_only_when_it_is() {
        let bytes = encode(&json!({"a": 1}));
        let mut d = Decoder::new();
        for b in &bytes[..bytes.len() - 1] { d.feed(&[*b]); assert_eq!(d.next().unwrap(), None); }
        d.feed(&bytes[bytes.len() - 1..]);
        assert_eq!(d.next().unwrap(), Some(json!({"a": 1})));
    }

    #[test]
    fn two_messages_in_one_chunk_come_out_one_by_one_and_other_headers_are_ignored() {
        let mut bytes = encode(&json!({"n": 1}));
        let second = "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: 8\r\n\r\n{\"n\": 2}";
        bytes.extend_from_slice(second.as_bytes());
        let mut d = Decoder::new();
        d.feed(&bytes);
        assert_eq!(d.next().unwrap(), Some(json!({"n": 1})));
        assert_eq!(d.next().unwrap(), Some(json!({"n": 2})));
    }

    #[test]
    fn a_stream_that_is_not_lsp_is_an_error() {
        let mut d = Decoder::new();
        d.feed(b"Hello: there\r\n\r\n");
        assert!(d.next().unwrap_err().contains("Content-Length"));
        let mut d = Decoder::new();
        d.feed(b"Content-Length: 3\r\n\r\nabc");
        assert!(d.next().unwrap_err().contains("not JSON"));
    }
}

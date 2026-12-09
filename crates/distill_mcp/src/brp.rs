//! Calls the app's control server: JSON-RPC over HTTP/1.1 on localhost, with a client of a
//! few lines, as the server is always local and answers one request per connection.

use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

use serde_json::{Value, json};

/// Why a call did not give a result.
#[derive(Debug)]
pub enum CallError {
    /// Nothing answers on the port: the app is not running with its control server.
    NotRunning,
    /// The app answered with an error, such as a command it could not carry out.
    App(String),
    /// The answer could not be read.
    Broken(String),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => write!(
                f,
                "The distill app is not running with its control server on port {}. Start it \
                 with `mise run run-remote` or `cargo run --features remote -- <object or mesh>`.",
                port()
            ),
            Self::App(message) => write!(f, "{message}"),
            Self::Broken(message) => write!(f, "The app's answer could not be read: {message}"),
        }
    }
}

fn port() -> u16 {
    std::env::var("BRP_PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(15702)
}

/// Calls `method` with `params` and gives its result.
pub fn call(method: &str, params: Value) -> Result<Value, CallError> {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let mut stream =
        TcpStream::connect(("127.0.0.1", port())).map_err(|_| CallError::NotRunning)?;
    // Exports read the field back from the GPU and write files before answering.
    let broken = |error: std::io::Error| CallError::Broken(error.to_string());
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(broken)?;
    write!(
        stream,
        "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(broken)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).map_err(broken)?;
    let reply: Value = serde_json::from_slice(&http_body(&answer)?)
        .map_err(|error| CallError::Broken(error.to_string()))?;
    if let Some(error) = reply.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or("");
        return Err(CallError::App(message.to_string()));
    }
    reply
        .get("result")
        .cloned()
        .ok_or_else(|| CallError::Broken("no result".into()))
}

/// The body of an HTTP response, whole or sent in chunks.
fn http_body(response: &[u8]) -> Result<Vec<u8>, CallError> {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| CallError::Broken("no end to the headers".into()))?;
    let head = String::from_utf8_lossy(&response[..split]).to_ascii_lowercase();
    let mut body = &response[split + 4..];
    if !head.contains("transfer-encoding: chunked") {
        return Ok(body.to_vec());
    }
    let mut whole = Vec::new();
    loop {
        let line_end = body
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or_else(|| CallError::Broken("a chunk without a size".into()))?;
        let size = std::str::from_utf8(&body[..line_end])
            .ok()
            .and_then(|size| usize::from_str_radix(size.split(';').next()?.trim(), 16).ok())
            .ok_or_else(|| CallError::Broken("a chunk size that is not a number".into()))?;
        body = &body[line_end + 2..];
        if size == 0 {
            return Ok(whole);
        }
        let chunk = body
            .get(..size)
            .ok_or_else(|| CallError::Broken("a chunk cut short".into()))?;
        whole.extend_from_slice(chunk);
        body = body.get(size + 2..).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_whole_body() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(http_body(response).unwrap(), b"{}");
    }

    #[test]
    fn reads_a_body_sent_in_chunks() {
        let response =
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n{\"a\r\n4\r\n\":1}\r\n0\r\n\r\n";
        assert_eq!(http_body(response).unwrap(), b"{\"a\":1}");
    }
}

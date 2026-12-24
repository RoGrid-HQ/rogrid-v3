use std::collections::BTreeMap;
use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde::Serialize;

use crate::companion::crypto;
use crate::constants;

#[derive(Debug)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, Vec<String>>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name_lower: &str) -> Option<&str> {
        self.headers
            .get(name_lower)
            .and_then(|vals| vals.first())
            .map(String::as_str)
    }

    pub fn header_values(&self, name_lower: &str) -> &[String] {
        self.headers
            .get(name_lower)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn is_websocket_upgrade(&self) -> bool {
        let upgrade_ws = self
            .header("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        let conn_upgrade = self.header("connection").is_some_and(|v| {
            v.split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("upgrade"))
        });
        upgrade_ws && conn_upgrade && self.header("sec-websocket-key").is_some()
    }
}

#[derive(Debug)]
pub enum HttpParseError {
    BadRequest(&'static str),
    PayloadTooLarge,
    HeadersTooLarge,
    Io(io::Error),
}

pub fn read_request(
    stream: TcpStream,
) -> Result<(HttpRequest, BufReader<TcpStream>), HttpParseError> {
    let timeout = Duration::from_secs(constants::COMPANION_HTTP_TIMEOUT_SECS);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let mut reader = BufReader::new(stream);
    let mut total_header_bytes = 0usize;

    let request_line = read_bounded_line(&mut reader, &mut total_header_bytes)?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(HttpParseError::BadRequest("missing HTTP method"))?
        .to_string();
    let raw_target = parts
        .next()
        .ok_or(HttpParseError::BadRequest("missing request target"))?;
    let version = parts
        .next()
        .ok_or(HttpParseError::BadRequest("missing HTTP version"))?;
    if !version.starts_with("HTTP/1.") {
        return Err(HttpParseError::BadRequest("unsupported HTTP version"));
    }

    let (path, query) = split_target(raw_target);

    let mut headers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    loop {
        let line = read_bounded_line(&mut reader, &mut total_header_bytes)?;
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(HttpParseError::BadRequest("malformed HTTP header"));
        };
        headers
            .entry(name.trim().to_ascii_lowercase())
            .or_default()
            .push(value.trim().to_string());
    }

    if headers.contains_key("transfer-encoding") {
        return Err(HttpParseError::BadRequest(
            "chunked transfer-encoding is not supported",
        ));
    }

    let content_length = match headers.get("content-length") {
        None => 0usize,
        Some(vals) if vals.len() == 1 => vals[0]
            .parse::<usize>()
            .map_err(|_| HttpParseError::BadRequest("invalid Content-Length"))?,
        Some(_) => return Err(HttpParseError::BadRequest("duplicate Content-Length")),
    };

    if content_length > constants::COMPANION_MAX_BODY_BYTES {
        return Err(HttpParseError::PayloadTooLarge);
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body).map_err(HttpParseError::Io)?;
    }

    Ok((
        HttpRequest {
            method,
            path,
            query,
            headers,
            body,
        },
        reader,
    ))
}

pub fn is_allowed_loopback_host(host: &str, expected_port: u16) -> bool {
    let trimmed = host.trim();
    trimmed.eq_ignore_ascii_case("127.0.0.1")
        || trimmed.eq_ignore_ascii_case(&format!("127.0.0.1:{expected_port}"))
        || trimmed.eq_ignore_ascii_case("localhost")
        || trimmed.eq_ignore_ascii_case(&format!("localhost:{expected_port}"))
        || trimmed.eq_ignore_ascii_case("[::1]")
        || trimmed.eq_ignore_ascii_case(&format!("[::1]:{expected_port}"))
}

pub fn has_disallowed_browser_origin(req: &HttpRequest) -> bool {
    if !req.header_values("origin").is_empty() {
        return true;
    }
    if let Some(site) = req.header("sec-fetch-site")
        && !site.eq_ignore_ascii_case("none")
    {
        return true;
    }
    false
}

pub fn has_valid_bearer_token(req: &HttpRequest, expected_token: &str) -> bool {
    let Some(auth) = req.header("authorization") else {
        return false;
    };
    let Some(token) = auth.strip_prefix("Bearer ") else {
        return false;
    };
    crypto::constant_time_eq(token.as_bytes(), expected_token.as_bytes())
}

pub fn write_json<T: Serialize>(stream: &mut TcpStream, status: u16, reason: &str, body: &T) {
    let payload = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

pub fn write_error(stream: &mut TcpStream, status: u16, reason: &str, message: &str) {
    write_json(
        stream,
        status,
        reason,
        &serde_json::json!({ "error": message }),
    );
}

fn read_bounded_line(
    reader: &mut BufReader<TcpStream>,
    total_bytes: &mut usize,
) -> Result<String, HttpParseError> {
    let mut line = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        let n = reader.read(&mut byte).map_err(HttpParseError::Io)?;
        if n == 0 {
            return Err(HttpParseError::BadRequest(
                "unexpected EOF while reading headers",
            ));
        }
        *total_bytes += 1;
        if *total_bytes > constants::COMPANION_MAX_HEADER_BYTES {
            return Err(HttpParseError::HeadersTooLarge);
        }
        if byte[0] == b'\n' {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            break;
        }
        line.push(byte[0]);
    }

    String::from_utf8(line).map_err(|_| HttpParseError::BadRequest("non-UTF-8 HTTP header"))
}

fn split_target(raw: &str) -> (String, BTreeMap<String, String>) {
    match raw.split_once('?') {
        Some((path, query)) => (path.to_string(), parse_query(query)),
        None => (raw.to_string(), BTreeMap::new()),
    }
}

fn parse_query(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(pair), String::new()),
        };
        map.insert(k, v);
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_loopback_hosts() {
        assert!(is_allowed_loopback_host("127.0.0.1:34873", 34873));
        assert!(is_allowed_loopback_host("localhost:34873", 34873));
        assert!(is_allowed_loopback_host("[::1]:34873", 34873));
        assert!(!is_allowed_loopback_host("evil.com:34873", 34873));
        assert!(!is_allowed_loopback_host("127.0.0.1:9999", 34873));
    }

    #[test]
    fn parses_query_params() {
        let q = parse_query("place=lobby&filter=hello%20world");
        assert_eq!(q.get("place").map(String::as_str), Some("lobby"));
        assert_eq!(q.get("filter").map(String::as_str), Some("hello world"));
    }
}

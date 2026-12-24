use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::companion::lockfile::CompanionLockfile;
use crate::companion::state::{SchemaResponse, StatusResponse};
use crate::constants;

#[derive(Debug)]
pub enum CompanionClientError {
    NotRunning,
    Http(String),
}

pub struct CompanionClient {
    port: u16,
    token: String,
}

impl CompanionClient {
    pub fn from_project(project_root: &Path) -> Result<Self, CompanionClientError> {
        let lock_path = CompanionLockfile::path_for_project(project_root);
        let lock =
            CompanionLockfile::read_from(&lock_path).ok_or(CompanionClientError::NotRunning)?;
        Ok(Self {
            port: lock.port,
            token: lock.token,
        })
    }

    pub fn fetch_status(&self) -> Result<StatusResponse, CompanionClientError> {
        self.get_json("/v1/status")
    }

    pub fn fetch_schema(
        &self,
        place: Option<&str>,
    ) -> Result<SchemaResponse, CompanionClientError> {
        let path = match place {
            Some(p) if !p.is_empty() => format!("/v1/schema?place={}", percent_encode(p)),
            _ => "/v1/schema".to_string(),
        };
        self.get_json(&path)
    }

    fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, CompanionClientError> {
        let timeout = Duration::from_secs(constants::MCP_HTTP_TIMEOUT_SECS);
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|_| CompanionClientError::NotRunning)?;
        let _ = stream.set_read_timeout(Some(timeout));
        let _ = stream.set_write_timeout(Some(timeout));

        let req = format!(
            "GET {path} HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Authorization: Bearer {}\r\n\
             Connection: close\r\n\r\n",
            self.port, self.token
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|err| CompanionClientError::Http(format!("write failed: {err}")))?;
        let _ = stream.flush();

        let max_bytes = constants::COMPANION_MAX_HEADER_BYTES + constants::COMPANION_MAX_BODY_BYTES;
        let mut raw = Vec::new();
        stream
            .take((max_bytes + 1) as u64)
            .read_to_end(&mut raw)
            .map_err(|err| CompanionClientError::Http(format!("read failed: {err}")))?;
        if raw.len() > max_bytes {
            return Err(CompanionClientError::Http(
                "companion response exceeded maximum allowed size".to_string(),
            ));
        }

        let Some(split_pos) = find_header_end(&raw) else {
            return Err(CompanionClientError::Http(
                "malformed HTTP response from companion".to_string(),
            ));
        };

        let header_str = String::from_utf8_lossy(&raw[..split_pos]);
        let status_code = header_str
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap_or(0);
        if status_code != 200 {
            return Err(CompanionClientError::Http(format!(
                "companion returned HTTP {status_code}"
            )));
        }

        let body = &raw[split_pos + 4..];
        serde_json::from_slice(body).map_err(|err| {
            CompanionClientError::Http(format!("invalid JSON from companion: {err}"))
        })
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

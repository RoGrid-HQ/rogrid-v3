use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::companion::lockfile::{CompanionLockfile, canonical_project_root};
use crate::companion::state::{PingResponse, SchemaResponse, StatusResponse};
use crate::constants;

#[derive(Debug)]
pub enum CompanionClientError {
    NotRunning,
    BadRequest(String),
    Http(String),
}

pub struct CompanionClient {
    port: u16,
    expected_project_root: String,
}

impl CompanionClient {
    pub fn from_project(project_root: &Path) -> Result<Self, CompanionClientError> {
        let lock_path = CompanionLockfile::path_for_project(project_root);
        let lock =
            CompanionLockfile::read_from(&lock_path).ok_or(CompanionClientError::NotRunning)?;
        if lock.protocol_version != constants::COMPANION_PROTOCOL_VERSION {
            return Err(CompanionClientError::NotRunning);
        }
        let expected_project_root = canonical_project_root(project_root);
        if lock.project_root != expected_project_root {
            return Err(CompanionClientError::NotRunning);
        }
        Ok(Self {
            port: lock.port,
            expected_project_root,
        })
    }

    pub fn fetch_status(&self) -> Result<StatusResponse, CompanionClientError> {
        let status: StatusResponse = self.get_json("/v1/status")?;
        if status.protocol_version != constants::COMPANION_PROTOCOL_VERSION {
            return Err(CompanionClientError::NotRunning);
        }
        if status.project_root != self.expected_project_root {
            return Err(CompanionClientError::NotRunning);
        }
        Ok(status)
    }

    pub fn fetch_schema(
        &self,
        place: Option<&str>,
    ) -> Result<SchemaResponse, CompanionClientError> {
        let path = match place {
            Some(p) if !p.is_empty() => format!("/v1/schema?place={}", percent_encode(p)),
            _ => "/v1/schema".to_string(),
        };
        let schema: SchemaResponse = match self.get_json(&path) {
            Ok(schema) => schema,
            Err(err @ CompanionClientError::BadRequest(_)) => {
                self.verify_server_identity()?;
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        if schema.project_root != self.expected_project_root {
            return Err(CompanionClientError::NotRunning);
        }
        Ok(schema)
    }

    fn verify_server_identity(&self) -> Result<(), CompanionClientError> {
        let ping: PingResponse = self.get_json("/v1/ping")?;
        if ping.protocol_version != constants::COMPANION_PROTOCOL_VERSION
            || ping.project_root != self.expected_project_root
        {
            return Err(CompanionClientError::NotRunning);
        }
        Ok(())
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
             Connection: close\r\n\r\n",
            self.port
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
        let body = &raw[split_pos + 4..];

        if status_code == 400 {
            let msg = serde_json::from_slice::<Value>(body)
                .ok()
                .and_then(|v| {
                    v.get("error")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                })
                .unwrap_or_else(|| "bad request".to_string());
            return Err(CompanionClientError::BadRequest(msg));
        }
        if status_code != 200 {
            return Err(CompanionClientError::Http(format!(
                "companion returned HTTP {status_code}"
            )));
        }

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

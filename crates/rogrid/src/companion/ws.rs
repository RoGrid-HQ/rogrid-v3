use std::io::{self, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use crate::companion::crypto;
use crate::companion::http::HttpRequest;
use crate::constants;

const OPCODE_CONTINUATION: u8 = 0x0;
const OPCODE_TEXT: u8 = 0x1;
const OPCODE_CLOSE: u8 = 0x8;
const OPCODE_PING: u8 = 0x9;
const OPCODE_PONG: u8 = 0xA;

#[derive(Debug)]
pub enum WsEvent {
    Text(String),
    Closed,
    Timeout,
}

#[derive(Debug)]
pub enum WsError {
    Protocol(&'static str),
    PayloadTooLarge,
    Io(io::Error),
}

pub struct WebSocketConn {
    reader: BufReader<TcpStream>,
    pending_text: Vec<u8>,
    in_fragment: bool,
}

impl WebSocketConn {
    /// Upgrades an already-parsed HTTP request to an RFC 6455 WebSocket connection,
    /// preserving any pipelined bytes already buffered in `reader`.
    pub fn upgrade(mut reader: BufReader<TcpStream>, req: &HttpRequest) -> Result<Self, WsError> {
        let key = req
            .header("sec-websocket-key")
            .ok_or(WsError::Protocol("missing Sec-WebSocket-Key"))?;
        let accept = crypto::ws_accept_key(key);

        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .map_err(WsError::Io)?;
        reader.get_mut().flush().map_err(WsError::Io)?;

        let _ = reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(
                constants::COMPANION_WS_READ_TIMEOUT_MS,
            )));
        let _ = reader.get_ref().set_write_timeout(Some(Duration::from_secs(
            constants::COMPANION_HTTP_TIMEOUT_SECS,
        )));

        Ok(Self {
            reader,
            pending_text: Vec::new(),
            in_fragment: false,
        })
    }

    /// Reads the next text message (handling control frames and fragmentation internally).
    /// Returns `WsEvent::Timeout` when the socket read timeout expires cleanly before any
    /// byte of a frame arrives, so callers can check for shutdown or outgoing push events.
    pub fn read_event(&mut self) -> Result<WsEvent, WsError> {
        loop {
            let mut header = [0u8; 2];
            match self.reader.read(&mut header[..1]) {
                Ok(0) => return Ok(WsEvent::Closed),
                Ok(_) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(WsEvent::Timeout);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(WsError::Io(err)),
            }

            // Once byte 0 of a frame has arrived, tolerate short poll-timeout intervals
            // up to `COMPANION_HTTP_TIMEOUT_SECS` so slow/large frames are never dropped mid-read.
            let frame_deadline =
                Instant::now() + Duration::from_secs(constants::COMPANION_HTTP_TIMEOUT_SECS);
            self.read_exact_until(&mut header[1..2], frame_deadline)?;

            let fin = (header[0] & 0x80) != 0;
            let opcode = header[0] & 0x0f;
            let masked = (header[1] & 0x80) != 0;
            if !masked {
                return Err(WsError::Protocol("client WebSocket frames must be masked"));
            }

            let len_code = header[1] & 0x7f;
            let payload_len: usize = match len_code {
                0..=125 => len_code as usize,
                126 => {
                    let mut ext = [0u8; 2];
                    self.read_exact_until(&mut ext, frame_deadline)?;
                    u16::from_be_bytes(ext) as usize
                }
                127 => {
                    let mut ext = [0u8; 8];
                    self.read_exact_until(&mut ext, frame_deadline)?;
                    let raw = u64::from_be_bytes(ext);
                    usize::try_from(raw).map_err(|_| WsError::PayloadTooLarge)?
                }
                _ => unreachable!(),
            };

            if payload_len > constants::COMPANION_MAX_WS_FRAME_BYTES {
                return Err(WsError::PayloadTooLarge);
            }

            let mut mask = [0u8; 4];
            self.read_exact_until(&mut mask, frame_deadline)?;

            let mut payload = vec![0u8; payload_len];
            if payload_len > 0 {
                self.read_exact_until(&mut payload, frame_deadline)?;
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask[i % 4];
                }
            }

            match opcode {
                OPCODE_CLOSE => {
                    let _ = self.send_frame(OPCODE_CLOSE, &[]);
                    return Ok(WsEvent::Closed);
                }
                OPCODE_PING => {
                    self.send_frame(OPCODE_PONG, &payload)?;
                }
                OPCODE_PONG => {}
                OPCODE_TEXT => {
                    if self.in_fragment {
                        return Err(WsError::Protocol(
                            "unexpected text frame during fragmented message",
                        ));
                    }
                    if fin {
                        let text = String::from_utf8(payload)
                            .map_err(|_| WsError::Protocol("invalid UTF-8 text frame"))?;
                        return Ok(WsEvent::Text(text));
                    }
                    self.pending_text = payload;
                    self.in_fragment = true;
                }
                OPCODE_CONTINUATION => {
                    if !self.in_fragment {
                        return Err(WsError::Protocol("unexpected continuation frame"));
                    }
                    if self.pending_text.len() + payload.len()
                        > constants::COMPANION_MAX_WS_FRAME_BYTES
                    {
                        return Err(WsError::PayloadTooLarge);
                    }
                    self.pending_text.extend_from_slice(&payload);
                    if fin {
                        self.in_fragment = false;
                        let bytes = std::mem::take(&mut self.pending_text);
                        let text = String::from_utf8(bytes)
                            .map_err(|_| WsError::Protocol("invalid UTF-8 fragmented message"))?;
                        return Ok(WsEvent::Text(text));
                    }
                }
                _ => {
                    return Err(WsError::Protocol("unsupported WebSocket opcode"));
                }
            }
        }
    }

    fn read_exact_until(&mut self, mut buf: &mut [u8], deadline: Instant) -> Result<(), WsError> {
        while !buf.is_empty() {
            match self.reader.read(buf) {
                Ok(0) => {
                    return Err(WsError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "unexpected EOF mid-frame",
                    )));
                }
                Ok(n) => {
                    buf = &mut buf[n..];
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    if Instant::now() >= deadline {
                        return Err(WsError::Io(err));
                    }
                }
                Err(err) => return Err(WsError::Io(err)),
            }
        }
        Ok(())
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), WsError> {
        self.send_frame(OPCODE_TEXT, text.as_bytes())
    }

    pub fn send_close(&mut self) {
        let _ = self.send_frame(OPCODE_CLOSE, &[]);
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), WsError> {
        let mut frame = Vec::with_capacity(10 + payload.len());
        frame.push(0x80 | (opcode & 0x0f));
        if payload.len() < 126 {
            frame.push(payload.len() as u8);
        } else if payload.len() <= u16::MAX as usize {
            frame.push(126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(payload);
        self.reader
            .get_mut()
            .write_all(&frame)
            .map_err(WsError::Io)?;
        self.reader.get_mut().flush().map_err(WsError::Io)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::companion::http::read_request;
    use std::net::TcpListener;
    use std::thread;

    fn build_masked_text_frame(text: &str) -> Vec<u8> {
        let payload = text.as_bytes();
        let mask = [0x12, 0x34, 0x56, 0x78];
        let mut frame = vec![0x81];
        assert!(payload.len() < 126);
        frame.push(0x80 | (payload.len() as u8));
        frame.extend_from_slice(&mask);
        for (i, b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        frame
    }

    #[test]
    fn upgrades_and_exchanges_text_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (req, reader) = read_request(stream).unwrap();
            assert!(req.is_websocket_upgrade());
            let mut ws = WebSocketConn::upgrade(reader, &req).unwrap();
            let msg = match ws.read_event().unwrap() {
                WsEvent::Text(t) => t,
                other => panic!("expected text, got {other:?}"),
            };
            ws.send_text(&format!("echo:{msg}")).unwrap();
            ws.send_close();
        });

        let mut client = TcpStream::connect(addr).unwrap();
        let handshake = format!(
            "GET /v1/ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        );
        client.write_all(handshake.as_bytes()).unwrap();

        let mut resp = [0u8; 256];
        let n = client.read(&mut resp).unwrap();
        let resp_str = String::from_utf8_lossy(&resp[..n]);
        assert!(resp_str.contains("101 Switching Protocols"));
        assert!(resp_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        client.write_all(&build_masked_text_frame("hello")).unwrap();

        let mut reply_hdr = [0u8; 2];
        client.read_exact(&mut reply_hdr).unwrap();
        assert_eq!(reply_hdr[0], 0x81);
        let len = (reply_hdr[1] & 0x7f) as usize;
        let mut reply_body = vec![0u8; len];
        client.read_exact(&mut reply_body).unwrap();
        assert_eq!(String::from_utf8(reply_body).unwrap(), "echo:hello");

        server.join().unwrap();
    }

    #[test]
    fn preserves_pipelined_websocket_frame_sent_with_handshake() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (req, reader) = read_request(stream).unwrap();
            let mut ws = WebSocketConn::upgrade(reader, &req).unwrap();
            match ws.read_event().unwrap() {
                WsEvent::Text(t) => assert_eq!(t, "pipelined-hello"),
                other => panic!("expected pipelined text frame, got {other:?}"),
            }
            ws.send_close();
        });

        let mut client = TcpStream::connect(addr).unwrap();
        let mut combined = format!(
            "GET /v1/ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        )
        .into_bytes();
        combined.extend_from_slice(&build_masked_text_frame("pipelined-hello"));
        client.write_all(&combined).unwrap();

        let mut resp = [0u8; 256];
        let n = client.read(&mut resp).unwrap();
        assert!(String::from_utf8_lossy(&resp[..n]).contains("101 Switching Protocols"));

        server.join().unwrap();
    }

    #[test]
    fn tolerates_mid_frame_pause_longer_than_poll_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let (req, reader) = read_request(stream).unwrap();
            let mut ws = WebSocketConn::upgrade(reader, &req).unwrap();
            match ws.read_event().unwrap() {
                WsEvent::Text(t) => assert_eq!(t, "slow-frame"),
                other => panic!("expected slow text frame, got {other:?}"),
            }
            ws.send_close();
        });

        let mut client = TcpStream::connect(addr).unwrap();
        let handshake = format!(
            "GET /v1/ws HTTP/1.1\r\n\
             Host: 127.0.0.1:{}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            addr.port()
        );
        client.write_all(handshake.as_bytes()).unwrap();

        let mut resp = [0u8; 256];
        let n = client.read(&mut resp).unwrap();
        assert!(String::from_utf8_lossy(&resp[..n]).contains("101 Switching Protocols"));

        // Send only byte 0 of the frame, pause longer than `COMPANION_WS_READ_TIMEOUT_MS`,
        // then send the remainder of the frame.
        let frame = build_masked_text_frame("slow-frame");
        client.write_all(&frame[..1]).unwrap();
        client.flush().unwrap();
        thread::sleep(Duration::from_millis(
            constants::COMPANION_WS_READ_TIMEOUT_MS + 100,
        ));
        client.write_all(&frame[1..]).unwrap();
        client.flush().unwrap();

        server.join().unwrap();
    }
}

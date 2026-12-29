use serde_json::Value;
use std::{io::Read, net::TcpStream, time::Duration};
pub fn build_masked_text_frame(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mask = [0x37, 0xfa, 0x21, 0x3d];
    let mut frame = vec![0x81];
    if bytes.len() < 126 {
        frame.push(0x80 | (bytes.len() as u8));
    } else if bytes.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, b) in bytes.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    frame
}

pub fn read_status_frame(stream: &mut TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut header = [0; 2];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(header[0], 0x81);
    let length = match header[1] {
        126 => {
            let mut size = [0; 2];
            stream.read_exact(&mut size).unwrap();
            u16::from_be_bytes(size) as usize
        }
        short @ 0..=125 => short as usize,
        127 => {
            let mut size = [0; 8];
            stream.read_exact(&mut size).unwrap();
            u64::from_be_bytes(size) as usize
        }
        _ => panic!("unexpected status frame size"),
    };
    let mut payload = vec![0; length];
    stream.read_exact(&mut payload).unwrap();
    serde_json::from_slice(&payload).unwrap()
}

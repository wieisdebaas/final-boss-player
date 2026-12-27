//! Cast v2 framing: a big-endian length followed by one protobuf `CastMessage`.
//! Only the fields this player sends and reads are encoded.

use std::io;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastMessage {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    pub payload: String,
}

pub fn encode(message: &CastMessage) -> Vec<u8> {
    let mut body = Vec::new();
    write_varint_field(&mut body, 1, 0);
    write_string_field(&mut body, 2, &message.source);
    write_string_field(&mut body, 3, &message.destination);
    write_string_field(&mut body, 4, &message.namespace);
    write_varint_field(&mut body, 5, 0);
    write_string_field(&mut body, 6, &message.payload);
    body
}

pub fn decode(bytes: &[u8]) -> io::Result<CastMessage> {
    let mut source = String::new();
    let mut destination = String::new();
    let mut namespace = String::new();
    let mut payload = String::new();
    let mut index = 0;
    while index < bytes.len() {
        let (key, next) = read_varint(bytes, index)?;
        index = next;
        let field = key >> 3;
        let wire = key & 7;
        match wire {
            0 => {
                let (_, next) = read_varint(bytes, index)?;
                index = next;
            }
            2 => {
                let (len, next) = read_varint(bytes, index)?;
                index = next;
                let len = usize::try_from(len).unwrap_or(usize::MAX);
                let end = index.saturating_add(len);
                if end > bytes.len() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "cast message field overruns the frame",
                    ));
                }
                let text = String::from_utf8_lossy(&bytes[index..end]).into_owned();
                match field {
                    2 => source = text,
                    3 => destination = text,
                    4 => namespace = text,
                    6 => payload = text,
                    _ => {}
                }
                index = end;
            }
            1 | 5 => {
                let width = if wire == 5 { 4 } else { 8 };
                index = index.saturating_add(width);
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "cast message has an unsupported field",
                ));
            }
        }
    }
    Ok(CastMessage {
        source,
        destination,
        namespace,
        payload,
    })
}

fn write_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    write_varint(out, u64::from(field << 3));
    write_varint(out, value);
}

fn write_string_field(out: &mut Vec<u8>, field: u32, value: &str) {
    write_varint(out, u64::from((field << 3) | 2));
    write_varint(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn read_varint(bytes: &[u8], mut index: usize) -> io::Result<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0;
    loop {
        if index >= bytes.len() || shift > 63 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "cast message varint is truncated",
            ));
        }
        let byte = bytes[index];
        index += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok((value, index));
        }
        shift += 7;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ping_frame_matches_the_cast_protobuf_layout() {
        let message = CastMessage {
            source: "sender-0".into(),
            destination: "receiver-0".into(),
            namespace: "urn:x-cast:com.google.cast.tp.heartbeat".into(),
            payload: r#"{"type":"PING"}"#.into(),
        };
        let bytes = encode(&message);
        assert_eq!(
            bytes,
            [
                0x08, 0x00, 0x12, 0x08, b's', b'e', b'n', b'd', b'e', b'r', b'-', b'0', 0x1a, 0x0a,
                b'r', b'e', b'c', b'e', b'i', b'v', b'e', b'r', b'-', b'0', 0x22, 0x27, b'u', b'r',
                b'n', b':', b'x', b'-', b'c', b'a', b's', b't', b':', b'c', b'o', b'm', b'.', b'g',
                b'o', b'o', b'g', b'l', b'e', b'.', b'c', b'a', b's', b't', b'.', b't', b'p', b'.',
                b'h', b'e', b'a', b'r', b't', b'b', b'e', b'a', b't', 0x28, 0x00, 0x32, 0x0f, b'{',
                b'"', b't', b'y', b'p', b'e', b'"', b':', b'"', b'P', b'I', b'N', b'G', b'"', b'}',
            ]
        );
        assert_eq!(decode(&bytes).unwrap(), message);
    }
}

use super::{END, Error, FRAME, MAX_PAYLOAD, Result};
use std::io::{ErrorKind, Read, Write};

// Reflected CRC-32/ISO-HDLC, including record kind and payload length.
const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb88320 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn checksum(header: &[u8], body: &[u8]) -> [u8; 4] {
    let mut crc = !0u32;
    for &byte in header.iter().chain(body) {
        crc = TABLE[(crc as u8 ^ byte) as usize] ^ (crc >> 8);
    }
    (!crc).to_le_bytes()
}

pub fn write(out: &mut impl Write, kind: u8, body: &[u8]) -> Result<()> {
    let mut header = [kind; 5];
    header[1..].copy_from_slice(&(body.len() as u32).to_le_bytes());
    out.write_all(&header)?;
    out.write_all(body)?;
    out.write_all(&checksum(&header, body))?;
    Ok(())
}

pub fn exact(input: &mut impl Read, bytes: &mut [u8]) -> Result<()> {
    input.read_exact(bytes).map_err(|e| match e.kind() {
        ErrorKind::UnexpectedEof => Error::Incomplete,
        _ => Error::Io(e),
    })
}

fn fields(header: [u8; 5]) -> Result<(u8, usize)> {
    let [kind, a, b, c, d] = header;
    let length = u32::from_le_bytes([a, b, c, d]) as usize;
    if length > MAX_PAYLOAD {
        return Err(Error::Limit);
    }
    if kind != FRAME && !(kind == END && length == 8) {
        return Err(Error::Invalid);
    }
    Ok((kind, length))
}

pub fn after(bytes: &[u8], expected: u8) -> Result<&[u8]> {
    let (header, rest) = bytes.split_first_chunk::<5>().ok_or(Error::Incomplete)?;
    let (kind, length) = fields(*header)?;
    if kind != expected {
        return Err(Error::Invalid);
    }
    rest.get(length..)
        .and_then(|tail| tail.get(4..))
        .ok_or(Error::Incomplete)
}

pub fn read(input: &mut impl Read, body: &mut Vec<u8>) -> Result<u8> {
    let mut header = [0; 5];
    exact(input, &mut header)?;
    let (kind, length) = fields(header)?;
    body.resize(length, 0);
    exact(input, body)?;
    let mut stored = [0; 4];
    exact(input, &mut stored)?;
    if stored != checksum(&header, body) {
        return Err(Error::Invalid);
    }
    Ok(kind)
}

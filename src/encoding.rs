/// Reserve once, including a replacement character for each invalid
/// subsequence. The caller bounds the input (a paste or a journal block).
pub(crate) fn try_lossy(bytes: &[u8]) -> Result<String, std::collections::TryReserveError> {
    let size = bytes
        .utf8_chunks()
        .map(|c| c.valid().len() + if c.invalid().is_empty() { 0 } else { 3 })
        .sum();
    let mut out = String::new();
    out.try_reserve_exact(size)?;
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            out.push(char::REPLACEMENT_CHARACTER);
        }
    }
    Ok(out)
}

pub(crate) fn base64(bytes: &[u8], s: &mut String) {
    const CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    // Two 12-bit lookups per input triple. Keep a single read-only
    // table for all Kitty chunks, including the final padded triple.
    static PAIRS: [[u8; 2]; 4096] = {
        let mut pairs = [[0; 2]; 4096];
        let mut i = 0;
        while i < pairs.len() {
            pairs[i] = [CHARS[i >> 6], CHARS[i & 63]];
            i += 1;
        }
        pairs
    };
    let encode = |a: u8, b: u8, c: u8| {
        let [p, q] = PAIRS[((a as usize) << 4) | ((b as usize) >> 4)];
        let [r, s] = PAIRS[(((b as usize) & 15) << 8) | c as usize];
        [p, q, r, s]
    };
    // Work in bounded blocks, including the 3072-byte Kitty packets. One
    // checked ASCII append per block avoids four String pushes per triple.
    let mut out = [0u8; 4096];
    s.reserve(4 * bytes.len().div_ceil(3));
    for block in bytes.chunks(3072) {
        let (triples, tail) = block.as_chunks::<3>();
        for (src, dest) in triples.iter().zip(out.as_chunks_mut::<4>().0) {
            *dest = encode(src[0], src[1], src[2]);
        }
        let mut len = triples.len() * 4;
        if !tail.is_empty() {
            let mut last = encode(tail[0], tail.get(1).copied().unwrap_or(0), 0);
            last[tail.len() + 1..].fill(b'=');
            out[len..len + 4].copy_from_slice(&last);
            len += 4;
        }
        s.push_str(std::str::from_utf8(&out[..len]).unwrap());
    }
}

pub(crate) fn decode64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    append64(s, &mut out)?;
    Some(out)
}

/// Append one independently padded packet. The caller discards the
/// transfer on error, so no per-packet temporary allocation is needed.
pub(crate) fn append64(s: &str, out: &mut Vec<u8>) -> Option<()> {
    let s = s.trim_end_matches('=');
    if s.len() % 4 == 1 {
        return None;
    }
    out.reserve(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for b in s.bytes() {
        let n = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = acc << 6 | u32::from(n);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8)
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_halves_of_every_base64_pair_round_trip() {
        let mut data = vec![];
        for n in 0..4096u16 {
            data.extend([(n >> 4) as u8, ((n << 4) | (n >> 8)) as u8, n as u8]);
        }
        let mut encoded = String::new();
        base64(&data, &mut encoded);
        assert_eq!(decode64(&encoded), Some(data));
    }

    #[test]
    fn append_padding_and_transport_boundaries() {
        for (bytes, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            let mut target = "prefix".to_string();
            base64(bytes.as_bytes(), &mut target);
            assert_eq!(target, format!("prefix{encoded}"));
        }
        for n in [1, 2, 3, 4, 3071, 3072, 3073, 3074, 6144, 65535, 65536] {
            let input = (0..n).map(|i| (i * 179 + 37) as u8).collect::<Vec<_>>();
            let mut text = String::new();
            base64(&input, &mut text);
            assert_eq!(decode64(&text), Some(input));
        }
    }
}

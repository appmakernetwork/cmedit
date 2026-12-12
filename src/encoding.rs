pub(crate) fn base64(bytes: &[u8], s: &mut String) {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for part in bytes.chunks(3) {
        let mut n = 0u32;
        for i in 0..3 {
            n = (n << 8) | part.get(i).copied().unwrap_or(0) as u32;
        }
        for i in 0..4 {
            s.push(if i > part.len() {
                '='
            } else {
                CHARS[((n >> (18 - 6 * i)) & 63) as usize] as char
            });
        }
    }
}

//! A capped excerpt of a receiver's answer, as the PHP twin's `BodyReader` keeps it.

/// The first `cap` bytes of `bytes` as text, cut on a character boundary, invalid UTF-8 as `?`,
/// NUL as U+FFFD; `None` for an empty body. The flag says whether anything was cut off.
pub(crate) fn excerpt(bytes: &[u8], cap: usize, longer: bool) -> (Option<String>, bool) {
    if bytes.is_empty() {
        return (None, false);
    }
    let truncated = longer || bytes.len() > cap;
    let mut end = cap.min(bytes.len());
    if end < bytes.len() {
        // mb_strcut: back up to the first byte of the character the cut falls into.
        let mut steps = 0;
        while end > 0 && steps < 3 && (bytes[end] & 0xC0) == 0x80 {
            end -= 1;
            steps += 1;
        }
        if steps == 3 && end > 0 && (bytes[end] & 0xC0) == 0x80 {
            end += 3;
        }
    }
    let mut text = String::with_capacity(end);
    for chunk in bytes[..end].utf8_chunks() {
        text.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            text.push('?');
        }
    }
    (Some(text.replace('\0', "\u{FFFD}")), truncated)
}

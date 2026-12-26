//! Server-sent events: bytes in, `data:` payloads out.

/// Splits a byte stream into the `data` of each event. Feed it chunks as they arrive.
#[derive(Default)]
pub struct Decoder {
    /// An unfinished line. Bytes, because a chunk can end inside a character.
    line: Vec<u8>,
    data: Option<String>,
    started: bool,
    /// The last byte was `\r`: a `\n` right after belongs to the same line end.
    after_cr: bool,
}

impl Decoder {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        let mut events = Vec::new();
        for &byte in chunk {
            let after_cr = std::mem::take(&mut self.after_cr);
            match byte {
                b'\n' if after_cr => {}
                b'\n' | b'\r' => {
                    self.after_cr = byte == b'\r';
                    events.extend(self.end_line());
                }
                _ => self.line.push(byte),
            }
        }
        events
    }

    /// The stream ended: an event without its closing blank line still counts (some servers leave it out).
    pub fn finish(&mut self) -> Option<String> {
        self.end_line().or_else(|| self.data.take())
    }

    fn end_line(&mut self) -> Option<String> {
        let line = std::mem::take(&mut self.line);
        let line = String::from_utf8_lossy(&line);
        let line = if self.started {
            &*line
        } else {
            line.trim_start_matches('\u{feff}')
        };
        self.started = true;
        if line.is_empty() {
            return self.data.take();
        }
        if let Some(value) = line.strip_prefix("data:") {
            let value = value.strip_prefix(' ').unwrap_or(value);
            match &mut self.data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(value);
                }
                None => self.data = Some(value.to_owned()),
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_split_gives_the_same_events() {
        let text = "\u{feff}event: a\r\ndata: chào\r\n\r\n: note\ndata: 1\ndata:2\n\ndata: cuối";
        let whole = |size: usize| {
            let mut decoder = Decoder::default();
            let mut out: Vec<String> = text
                .as_bytes()
                .chunks(size)
                .flat_map(|c| decoder.push(c))
                .collect();
            out.extend(decoder.finish());
            out
        };
        for size in 1..text.len() {
            assert_eq!(whole(size), ["chào", "1\n2", "cuối"], "chunks of {size}");
        }
    }
}

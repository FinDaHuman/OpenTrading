//! Server-sent events with their names and ids.

#[derive(Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub name: String,
    pub data: String,
    pub id: Option<String>,
}

/// Bytes in, whole events out.
#[derive(Default)]
pub struct SseReader {
    line: Vec<u8>,
    event: SseEvent,
    has_data: bool,
}

impl SseReader {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut out = Vec::new();
        for &byte in chunk {
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::mem::take(&mut self.line);
            let line = String::from_utf8_lossy(&line);
            let line = line.strip_suffix('\r').unwrap_or(&line);
            if line.is_empty() {
                let event = std::mem::take(&mut self.event);
                if std::mem::take(&mut self.has_data) {
                    out.push(event);
                }
                continue;
            }
            let (field, value) = line.split_once(':').unwrap_or((line, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            match field {
                "data" => {
                    if std::mem::replace(&mut self.has_data, true) {
                        self.event.data.push('\n');
                    }
                    self.event.data.push_str(value);
                }
                "event" => self.event.name = value.into(),
                "id" => self.event.id = Some(value.into()),
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_in_any_pieces() {
        let text = ": hi\r\nevent: endpoint\r\ndata: /messages?a=1\r\n\r\nid: 7\ndata: {\"a\":\ndata: \"đ\"}\n\nevent: x\n\n";
        for size in [1, 3, 1000] {
            let mut reader = SseReader::default();
            let got: Vec<SseEvent> = text
                .as_bytes()
                .chunks(size)
                .flat_map(|c| reader.push(c))
                .collect();
            let event = |name: &str, data: &str, id: Option<&str>| SseEvent {
                name: name.into(),
                data: data.into(),
                id: id.map(str::to_owned),
            };
            assert_eq!(
                got,
                [
                    event("endpoint", "/messages?a=1", None),
                    event("", "{\"a\":\n\"đ\"}", Some("7"))
                ]
            );
        }
    }
}

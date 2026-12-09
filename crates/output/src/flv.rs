//! Minimal FLV tag parser used by the encoded-packet fan-out.
//!
//! The encoder writes one live FLV stream to stdout. This parser splits it into
//! complete tags and marks AVC keyframes/sequence headers so the broadcaster can
//! cache a restart point without decoding anything.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagKind {
    Audio,
    Video,
    Script,
}

#[derive(Debug, Clone)]
pub(crate) struct FlvTag {
    /// Complete bytes: 11-byte header + data + 4-byte previous-tag-size.
    pub bytes: Vec<u8>,
    pub kind: TagKind,
    pub keyframe: bool,
    pub sequence_header: bool,
}

pub(crate) struct FlvParser {
    buffer: Vec<u8>,
    header: Vec<u8>,
}

impl FlvParser {
    pub fn new() -> Self {
        Self {
            buffer: Vec::new(),
            header: Vec::new(),
        }
    }

    pub fn header(&self) -> &[u8] {
        &self.header
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<FlvTag>, String> {
        self.buffer.extend_from_slice(chunk);
        if self.header.is_empty() {
            if self.buffer.len() < 13 {
                return Ok(Vec::new());
            }
            if &self.buffer[..3] != b"FLV" {
                return Err("stream encoder bukan FLV".into());
            }
            self.header.extend_from_slice(&self.buffer[..13]);
            self.buffer.drain(..13);
        }
        let mut tags = Vec::new();
        loop {
            if self.buffer.len() < 11 {
                break;
            }
            let data_size = u32::from(self.buffer[1]) << 16
                | u32::from(self.buffer[2]) << 8
                | u32::from(self.buffer[3]);
            if data_size > 16 * 1024 * 1024 {
                return Err(format!("tag FLV terlalu besar: {data_size}"));
            }
            let total = 11 + data_size as usize + 4;
            if self.buffer.len() < total {
                break;
            }
            let bytes: Vec<u8> = self.buffer[..total].to_vec();
            let kind = match self.buffer[0] {
                8 => TagKind::Audio,
                9 => TagKind::Video,
                _ => TagKind::Script,
            };
            let data = &self.buffer[11..11 + data_size as usize];
            let (keyframe, sequence_header) = match kind {
                TagKind::Video if !data.is_empty() => {
                    let frame_type = data[0] >> 4;
                    let codec = data[0] & 0x0f;
                    if codec == 7 && data.len() >= 2 {
                        let packet_type = data[1];
                        (frame_type == 1 && packet_type == 1, packet_type == 0)
                    } else {
                        (frame_type == 1, false)
                    }
                }
                TagKind::Audio if data.len() >= 2 => {
                    let codec = data[0] >> 4;
                    (false, codec == 10 && data[1] == 0)
                }
                _ => (false, false),
            };
            tags.push(FlvTag {
                bytes,
                kind,
                keyframe,
                sequence_header,
            });
            self.buffer.drain(..total);
        }
        Ok(tags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flv_header() -> Vec<u8> {
        let mut bytes = b"FLV".to_vec();
        bytes.extend([1, 1, 0, 0, 0, 9]);
        bytes.extend([0, 0, 0, 0]);
        bytes
    }

    fn flv_tag(kind: u8, data: &[u8]) -> Vec<u8> {
        let size = data.len() as u32;
        let mut bytes = vec![
            kind,
            (size >> 16) as u8,
            (size >> 8) as u8,
            size as u8,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        bytes.extend_from_slice(data);
        let total = 11 + data.len() as u32;
        bytes.extend(total.to_le_bytes());
        bytes
    }

    #[test]
    fn parses_tags_across_chunks() {
        let mut stream = flv_header();
        stream.extend(flv_tag(9, &[0x17, 0x00, 0x01, 0x02]));
        stream.extend(flv_tag(9, &[0x17, 0x01, 0x03]));
        stream.extend(flv_tag(8, &[0xAF, 0x01, 0x04]));
        let mut parser = FlvParser::new();
        let mut tags = Vec::new();
        for chunk in stream.chunks(7) {
            tags.extend(parser.push(chunk).unwrap());
        }
        assert_eq!(parser.header().len(), 13);
        assert_eq!(tags.len(), 3);
        assert!(tags[0].sequence_header);
        assert!(!tags[0].keyframe);
        assert!(tags[1].keyframe);
        assert_eq!(tags[1].kind, TagKind::Video);
        assert_eq!(tags[2].kind, TagKind::Audio);
    }

    #[test]
    fn rejects_a_non_flv_stream() {
        let mut parser = FlvParser::new();
        assert!(parser.push(b"not an flv stream").is_err());
    }
}

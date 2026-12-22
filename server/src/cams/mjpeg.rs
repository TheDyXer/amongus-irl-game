//! Cuts a `multipart/x-mixed-replace` stream into JPEG frames.

use bytes::{Buf, Bytes, BytesMut};

const MAX_PART: usize = 1 << 20;
const MAX_BUFFER: usize = 2 << 20;
const MAX_HEADERS: usize = 8 << 10;

/// The part of a content type before the parameters.
fn is_type(content_type: &str, expected: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or_default();
    essence.trim().eq_ignore_ascii_case(expected)
}

pub(super) fn is_mjpeg(content_type: &str) -> bool {
    is_type(content_type, "multipart/x-mixed-replace")
}

/// The boundary without quotes and without a leading `--`: DroidCam puts the dashes in the header too.
pub fn parse_boundary(content_type: &str) -> Option<Vec<u8>> {
    if !is_mjpeg(content_type) {
        return None;
    }
    let value = content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.split_once('=')?;
        let is_boundary = name.trim().eq_ignore_ascii_case("boundary");
        is_boundary.then(|| value.trim().trim_matches('"'))
    })?;
    let value = value.strip_prefix("--").unwrap_or(value);
    (!value.is_empty()).then(|| value.into())
}

/// DroidCam says "another client has the video" with an HTML page and status 200.
pub fn is_busy_page(content_type: &str, first_bytes: &[u8]) -> bool {
    is_type(content_type, "text/html") && find(first_bytes, b"droidcam_busy").is_some()
}

pub struct MjpegParser {
    /// Parts that were dropped: too big, or not a JPEG.
    pub errors: u32,
    delimiter: Vec<u8>,
    buffer: BytesMut,
}

impl MjpegParser {
    /// Without a boundary, any `--` starts a part.
    pub fn new(boundary: Option<Vec<u8>>) -> MjpegParser {
        MjpegParser {
            errors: 0,
            delimiter: [b"--", boundary.unwrap_or_default().as_slice()].concat(),
            buffer: BytesMut::new(),
        }
    }

    /// Returns the JPEGs that `chunk` completes.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Bytes> {
        // Between calls the buffer holds at most one unfinished part, so only a giant chunk gets here.
        if self.buffer.len() + chunk.len() > MAX_BUFFER {
            self.buffer.clear();
            self.errors += 1;
            return Vec::new();
        }
        self.buffer.extend_from_slice(chunk);
        let mut frames = Vec::new();
        while let Some(part) = self.next_part() {
            frames.extend(part);
        }
        frames
    }

    /// `None`: more data is needed. `Some(None)`: something was dropped, go on.
    fn next_part(&mut self) -> Option<Option<Bytes>> {
        let delimiter = self.delimiter.len();
        let Some(start) = find(&self.buffer, &self.delimiter) else {
            // The end may be the first half of a delimiter.
            let garbage = self.buffer.len().saturating_sub(delimiter - 1);
            self.buffer.advance(garbage);
            return None;
        };
        self.buffer.advance(start);

        let window = &self.buffer[..self.buffer.len().min(MAX_HEADERS)];
        let end = find(window, b"\r\n\r\n");
        if end.is_none() && window.len() < MAX_HEADERS {
            return None;
        }
        // Only the last delimiter before the header end can start a part; the ones before it were
        // cut off. Jumping there keeps the work linear, whatever the phone sends.
        let head = &window[..end.unwrap_or(window.len())];
        let last = head.get(delimiter..).and_then(|rest| {
            let mut windows = rest.windows(delimiter);
            windows.rposition(|w| w == self.delimiter)
        });
        let skip = delimiter + last.unwrap_or(0);
        let Some(headers) = end else {
            return Some(self.reject(skip));
        };
        if last.is_some() {
            self.buffer.advance(skip);
            return Some(None);
        }

        let start = headers + 4;
        let body = &self.buffer[start..];
        let length = match content_length(&self.buffer[..headers]) {
            Some(length) => length,
            None => match find(body, &self.delimiter) {
                Some(next) => next,
                None if body.len() > MAX_PART => return Some(self.reject(start)),
                None => return None,
            },
        };
        if length > MAX_PART {
            return Some(self.reject(start));
        }
        let jpeg = body.get(..length)?.trim_ascii_end();
        if !(jpeg.starts_with(&[0xFF, 0xD8]) && jpeg.ends_with(&[0xFF, 0xD9])) {
            return Some(self.reject(start));
        }
        let length = jpeg.len();
        self.buffer.advance(start);
        Some(Some(self.buffer.split_to(length).freeze()))
    }

    /// Drops the first `length` bytes. What follows is skipped up to the next delimiter, never by
    /// the announced length, which may be wrong.
    fn reject(&mut self, length: usize) -> Option<Bytes> {
        self.errors += 1;
        self.buffer.advance(length);
        None
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn content_length(headers: &[u8]) -> Option<usize> {
    headers.split(|byte| *byte == b'\n').find_map(|line| {
        let (name, value) = str::from_utf8(line).ok()?.split_once(':')?;
        let is_length = name.trim().eq_ignore_ascii_case("content-length");
        is_length.then(|| value.trim().parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(fill: u8, len: usize) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8];
        bytes.resize(len - 2, fill);
        bytes.extend([0xFF, 0xD9]);
        bytes
    }

    fn part(body: &[u8]) -> Vec<u8> {
        let head = format!(
            "\r\n--dcmjpeg\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        [head.as_bytes(), body].concat()
    }

    fn part_without_length(body: &[u8]) -> Vec<u8> {
        [b"\r\n--dcmjpeg\r\nContent-Type: image/jpeg\r\n\r\n", body].concat()
    }

    fn parser() -> MjpegParser {
        MjpegParser::new(parse_boundary(
            "multipart/x-mixed-replace; boundary=--dcmjpeg",
        ))
    }

    #[test]
    fn any_chunking() {
        // The middle part has no length and its body holds a line break and dashes.
        let mut tricky = jpeg(7, 20);
        tricky[5..10].copy_from_slice(b"\r\n--d");
        let expected = [jpeg(1, 10), tricky, jpeg(3, 30)];
        let stream = [
            part(&expected[0]),
            part_without_length(&expected[1]),
            part(&expected[2]),
        ]
        .concat();

        let mut bytewise = parser();
        let frames: Vec<_> = stream.iter().flat_map(|b| bytewise.feed(&[*b])).collect();
        assert_eq!(frames, expected);
        assert_eq!(bytewise.errors, 0);

        for split in 0..=stream.len() {
            let mut parser = parser();
            let mut frames = parser.feed(&stream[..split]);
            frames.extend(parser.feed(&stream[split..]));
            assert_eq!(frames, expected, "split at {split}");
            assert_eq!(parser.errors, 0, "split at {split}");
        }
    }

    #[test]
    fn no_content_length() {
        let mut parser = parser();
        // Without a length, only the next boundary ends a part.
        assert!(parser.feed(&part_without_length(&jpeg(1, 50))).is_empty());
        let frames = parser.feed(&part_without_length(&jpeg(2, 50)));
        assert_eq!(frames, [jpeg(1, 50)]);
    }

    #[test]
    fn quoted_boundary() {
        for content_type in [
            "multipart/x-mixed-replace; boundary=\"--dcmjpeg\"",
            "multipart/x-mixed-replace;boundary=--dcmjpeg",
            "Multipart/X-Mixed-Replace; charset=x; Boundary = dcmjpeg",
        ] {
            let boundary = parse_boundary(content_type);
            assert_eq!(boundary.as_deref(), Some(&b"dcmjpeg"[..]), "{content_type}");
            let frames = MjpegParser::new(boundary).feed(&part(&jpeg(1, 10)));
            assert_eq!(frames, [jpeg(1, 10)]);
        }
        for content_type in [
            "",
            "text/html; boundary=x",
            "multipart/x-mixed-replace",
            "multipart/x-mixed-replace; boundary=\"\"",
        ] {
            assert_eq!(parse_boundary(content_type), None, "{content_type}");
        }
    }

    #[test]
    fn unknown_boundary() {
        let mut parser = MjpegParser::new(None);
        let stream = [part(&jpeg(1, 10)), part(&jpeg(2, 10))].concat();
        assert_eq!(parser.feed(&stream), [jpeg(1, 10), jpeg(2, 10)]);
    }

    #[test]
    fn garbage_between_parts() {
        let stream = [
            b"noise before".to_vec(),
            part(&jpeg(1, 10)),
            b"noise \r\n\r\n -- between".to_vec(),
            // A boundary without a header end belongs to no part.
            b"\r\n--dcmjpeg\r\nbroken".to_vec(),
            part(&jpeg(2, 10)),
        ]
        .concat();
        assert_eq!(parser().feed(&stream), [jpeg(1, 10), jpeg(2, 10)]);
    }

    #[test]
    fn not_a_jpeg_dropped() {
        // The last one claims a length that swallows the next part.
        let long = b"\r\n--dcmjpeg\r\nContent-Length: 60\r\n\r\nshort".to_vec();
        for bad in [part(b"<html>"), part(&[0xFF, 0xD8, 0, 0]), part(b""), long] {
            let mut parser = parser();
            let stream = [bad, part(&jpeg(1, 10)), part(&jpeg(2, 10))].concat();
            assert_eq!(parser.feed(&stream), [jpeg(1, 10), jpeg(2, 10)]);
            assert_eq!(parser.errors, 1);
        }
    }

    #[test]
    fn oversize_part() {
        let big = jpeg(1, (1 << 20) + 1);
        for stream in [part(&big), part_without_length(&big)] {
            let mut parser = parser();
            let mut frames = Vec::new();
            for chunk in stream.chunks(256 << 10) {
                frames.extend(parser.feed(chunk));
            }
            frames.extend(parser.feed(&part(&jpeg(2, 10))));
            assert_eq!(frames, [jpeg(2, 10)]);
            assert_eq!(parser.errors, 1);
        }
    }

    #[test]
    fn buffer_is_capped() {
        let mut parser = parser();
        assert!(parser.feed(&vec![0; (2 << 20) + 1]).is_empty());
        assert_eq!(parser.errors, 1);
        // Headers that never end are not collected for ever.
        parser.feed(b"--dcmjpeg\r\n");
        parser.feed(&[b'x'; 10 << 10]);
        assert_eq!(parser.errors, 2);
        assert_eq!(parser.feed(&part(&jpeg(1, 10))), [jpeg(1, 10)]);
    }

    /// Without the bound this test does not finish in any useful time.
    #[test]
    fn header_flood_is_bounded() {
        let mut parser = MjpegParser::new(None);
        assert!(parser.feed(&vec![b'-'; 1 << 20]).is_empty());
        assert!(parser.errors > 0);
        assert_eq!(parser.feed(&part(&jpeg(1, 10))), [jpeg(1, 10)]);
        // The same with a blank line now and then.
        let dashes = [&[b'-'; 8000][..], b"\r\n\r\n"].concat();
        assert!(parser.feed(&dashes.repeat(100)).is_empty());
        assert_eq!(parser.feed(&part(&jpeg(2, 10))), [jpeg(2, 10)]);
    }

    #[test]
    fn late_header_end() {
        let headers = format!("--dcmjpeg\r\nX: {}\r\n\r\n", "x".repeat(9 << 10));
        let stream = [headers.as_bytes(), &jpeg(1, 10), &part(&jpeg(2, 10))].concat();
        let mut parser = parser();
        assert_eq!(parser.feed(&stream), [jpeg(2, 10)]);
        assert_eq!(parser.errors, 1);
    }

    #[test]
    fn busy_page() {
        let page = b"<html><body class=\"droidcam_busy\">DroidCam is Busy</body></html>";
        assert!(is_busy_page("text/html", page));
        assert!(is_busy_page("Text/HTML; charset=utf-8", page));
        assert!(!is_busy_page("text/html", b"<html>Not found</html>"));
        assert!(!is_busy_page("image/jpeg", page));
    }
}

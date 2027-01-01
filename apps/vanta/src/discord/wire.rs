//! Discord's frames: an opcode and a length, both little endian, then that
//! much JSON. A pipe hands them over in any pieces.

use serde_json::Value;

/// What a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Handshake = 0,
    Frame = 1,
    Close = 2,
    Ping = 3,
    Pong = 4,
}

impl Op {
    fn of(n: u32) -> Option<Self> {
        [Op::Handshake, Op::Frame, Op::Close, Op::Ping, Op::Pong]
            .into_iter()
            .find(|op| *op as u32 == n)
    }
}

/// The longest frame taken: whoever holds the pipe's name writes the
/// length.
const LONGEST: usize = 4 * 1024 * 1024;

const HEAD: usize = 8;

/// `said` as a frame's bytes.
pub fn frame(op: Op, said: &Value) -> Vec<u8> {
    let text = said.to_string();
    let mut out = Vec::with_capacity(HEAD + text.len());
    out.extend_from_slice(&(op as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    out
}

/// The bytes are no frames of Discord's.
#[derive(Debug, PartialEq, Eq)]
pub struct Garbled;

/// The frames in what the pipe handed over so far.
#[derive(Default)]
pub struct Frames(Vec<u8>);

impl Frames {
    pub fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    /// The next whole frame; none until the rest of it comes.
    pub fn take(&mut self) -> Result<Option<(Op, Value)>, Garbled> {
        let Some((head, rest)) = self.0.split_at_checked(HEAD) else {
            return Ok(None);
        };
        let number = |at: usize| {
            head[at..at + 4]
                .iter()
                .rev()
                .fold(0u32, |n, b| n << 8 | u32::from(*b))
        };
        let length = number(4) as usize;
        if length > LONGEST {
            return Err(Garbled);
        }
        let op = Op::of(number(0)).ok_or(Garbled)?;
        let Some(text) = rest.get(..length) else {
            return Ok(None);
        };
        let said = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(text).map_err(|_| Garbled)?
        };
        self.0.drain(..HEAD + length);
        Ok(Some((op, said)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_frame_is_its_opcode_its_length_and_its_text() {
        let bytes = frame(Op::Frame, &json!({"a": "é"}));
        assert_eq!(&bytes[..4], [1, 0, 0, 0]);
        // In bytes, not in letters.
        assert_eq!(&bytes[4..8], [10, 0, 0, 0]);
        assert_eq!(&bytes[8..], r#"{"a":"é"}"#.as_bytes());
    }

    #[test]
    fn frames_come_whole_from_any_pieces() {
        let (a, b) = (json!({"n": 1}), json!({"n": 2}));
        let mut all = frame(Op::Frame, &a);
        all.extend(frame(Op::Ping, &b));
        // A byte at a time.
        let mut frames = Frames::default();
        let mut got = Vec::new();
        for byte in &all {
            frames.push(&[*byte]);
            while let Some(f) = frames.take().unwrap() {
                got.push(f);
            }
        }
        assert_eq!(got, [(Op::Frame, a.clone()), (Op::Ping, b.clone())]);
        // Both in one piece.
        let mut frames = Frames::default();
        frames.push(&all);
        assert_eq!(frames.take().unwrap(), Some((Op::Frame, a)));
        assert_eq!(frames.take().unwrap(), Some((Op::Ping, b)));
        assert_eq!(frames.take().unwrap(), None);
    }

    #[test]
    fn what_is_no_frame_is_refused() {
        // Longer than any of Discord's: refused before the rest comes.
        let mut frames = Frames::default();
        frames.push(&[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0x7F]);
        assert_eq!(frames.take(), Err(Garbled));
        // No such opcode.
        let mut frames = Frames::default();
        frames.push(&[9, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
        assert_eq!(frames.take(), Err(Garbled));
        // No JSON.
        let mut frames = Frames::default();
        frames.push(&[1, 0, 0, 0, 2, 0, 0, 0, b'{', b'{']);
        assert_eq!(frames.take(), Err(Garbled));
    }
}

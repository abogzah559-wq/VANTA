//! Screenshots (`05` C6): the kind of file one is, what else is made of it,
//! and how it lies on the clipboard.

/// The kind of file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// Exact, and every program opens it.
    #[default]
    Png,
    /// Small.
    Jpeg,
    /// Exact, and smaller than a PNG.
    Webp,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Png, Self::Jpeg, Self::Webp];

    /// Its word in the settings and on the command line, and what its files
    /// end in.
    pub fn word(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// PNG for a word that is none of them.
    pub fn parse(word: &str) -> Self {
        let found = Self::ALL.into_iter().find(|k| k.word() == word);
        found.unwrap_or_default()
    }
}

/// What is made of a screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shots {
    pub kind: Kind,
    /// Of a screen in HDR its light too, in a file beside it ([`LIGHT`]).
    pub hdr: bool,
    /// It goes on the clipboard as well.
    pub copy: bool,
}

/// What the file with an HDR screen's light ends in.
pub const LIGHT: &str = "jxr";

/// Whether `file` is a screenshot's, by its name; the rest are videos.
pub fn is_picture(file: &std::path::Path) -> bool {
    let ext = file.extension().and_then(|e| e.to_str());
    let ext = ext.unwrap_or_default().to_ascii_lowercase();
    ext == LIGHT || Kind::ALL.iter().any(|k| k.word() == ext)
}

impl Shots {
    pub fn word(&self) -> String {
        let (hdr, copy) = (u8::from(self.hdr), u8::from(self.copy));
        format!("{} {hdr} {copy}", self.kind.word())
    }

    pub fn parse(words: &str) -> Self {
        let mut words = words.split(' ');
        let kind = Kind::parse(words.next().unwrap_or_default());
        let mut on = || words.next() == Some("1");
        Self {
            kind,
            hdr: on(),
            copy: on(),
        }
    }
}

/// BGRA rows as Windows has a picture on the clipboard (`CF_DIB`): a head,
/// then the rows from the last to the first.
pub fn dib(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    const HEAD: u32 = 40;
    let mut out = Vec::with_capacity(HEAD as usize + bgra.len());
    for n in [HEAD, w, h] {
        out.extend(n.to_le_bytes());
    }
    out.extend(1u16.to_le_bytes()); // planes
    out.extend(32u16.to_le_bytes()); // bits
    out.extend(0u32.to_le_bytes()); // BI_RGB
    out.extend((bgra.len() as u32).to_le_bytes());
    out.extend([0; 16]);
    for row in bgra.chunks_exact((w as usize * 4).max(1)).rev() {
        out.extend_from_slice(row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_made_of_one_comes_back_from_its_words() {
        for kind in Kind::ALL {
            for (hdr, copy) in [(false, false), (true, false), (false, true), (true, true)] {
                let shots = Shots { kind, hdr, copy };
                assert_eq!(Shots::parse(&shots.word()), shots);
            }
        }
        assert_eq!(Shots::parse(""), Shots::default());
        assert_eq!(Shots::parse("gif 1"), Shots::parse("png 1 0"));
    }

    #[test]
    fn on_the_clipboard_its_last_row_is_first() {
        let px: Vec<u8> = (0..24).collect();
        let got = dib(2, 3, &px);
        assert_eq!(got.len(), 40 + 24);
        assert_eq!(
            got[..16],
            [40, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, 1, 0, 32, 0]
        );
        assert_eq!(got[20..24], [24, 0, 0, 0]);
        assert_eq!(got[40..48], px[16..]);
        assert_eq!(got[56..], px[..8]);
        assert_eq!(dib(0, 0, &[]).len(), 40);
    }
}

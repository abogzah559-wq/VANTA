//! Right-to-left text (Arabic, Hebrew) for [`super::text_layout::layout`].
//!
//! The shaper works on runs of a single direction, laid out left to right.
//! A line that mixes directions ("حرارة CPU 65°C") therefore has to be cut
//! into runs and the runs put in visual order before shaping. This is a
//! compact form of the Unicode Bidirectional Algorithm (UAX #9) — strong
//! types, numbers with their signs and separators, neutrals resolved from
//! their neighbours, and the reordering of runs by level — without explicit
//! embeddings or isolates, which UI text does not use.
//!
//! Wrapped paragraphs are broken into lines in logical order first (each
//! word measured with the real fonts), so the first line holds the start of
//! the sentence, then every line is reordered on its own.

use core::cell::Cell;
use alloc::sync::Arc;

use super::{
    LayoutJob, LayoutSection,
    fonts::FontsImpl,
    index::{ByteIndex, ByteRangeExt as _},
    text_layout::layout,
};

thread_local! {
    /// Set while measuring words, so their layout is not reordered again.
    static MEASURING: Cell<bool> = const { Cell::new(false) };
}

/// True while words of a right-to-left line are being measured.
pub(crate) fn measuring() -> bool {
    MEASURING.with(Cell::get)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    /// Right-to-left letter.
    R,
    /// Left-to-right letter.
    L,
    /// Digit.
    En,
    /// Number sign or unit (`+ - % °`).
    Et,
    /// Number separator (`. , : /`).
    Cs,
    /// Whitespace.
    Ws,
    /// Anything else (punctuation, symbols).
    On,
    /// Combining mark: takes the class of what it combines with.
    Nsm,
}

/// True for letters written right to left.
pub fn is_rtl(c: char) -> bool {
    matches!(
        c as u32,
        0x0590..=0x065F | 0x066A..=0x06EF | 0x06FA..=0x08FF
            | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF
            | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
}

fn class(c: char) -> Class {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    let category = get_general_category(c);
    if matches!(
        category,
        G::NonspacingMark | G::EnclosingMark | G::SpacingMark
    ) {
        return Class::Nsm;
    }
    if is_rtl(c) {
        return Class::R;
    }
    if c.is_ascii_digit() || matches!(c as u32, 0x0660..=0x0669 | 0x06F0..=0x06F9) {
        return Class::En;
    }
    match c {
        '+' | '-' | '\u{2212}' | '#' | '$' | '%' | '\u{066A}' | '\u{00B0}' | '\u{2030}'
        | '\u{20AC}' | '\u{00A3}' | '\u{00A5}' | '\u{00B1}' | '\u{2103}' | '\u{2032}'
        | '\u{2033}' => Class::Et,
        '.' | ',' | ':' | '/' | '\u{060C}' | '\u{00A0}' | '\u{202F}' => Class::Cs,
        _ if c.is_whitespace() => Class::Ws,
        _ if c.is_alphabetic() => Class::L,
        _ => Class::On,
    }
}

/// The width of a space drawn after a letter whose tail reaches
/// `overhang` into it: wider by the tail, so what is seen between the two
/// words is the font's own space. At most twice the space.
pub(crate) fn space_after_tail(space: f32, overhang: f32) -> f32 {
    space + overhang.clamp(0.0, space.max(0.0))
}

/// The direction a paragraph is written in: that of its first strong letter.
fn base_is_rtl(text: &str) -> bool {
    text.chars()
        .find_map(|c| match class(c) {
            Class::R => Some(true),
            Class::L => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// The embedding level of every char of one line (UAX #9 W1–W7, N1–N2,
/// I1–I2, L1), with `base` the paragraph's level (0 or 1).
fn levels(chars: &[char], base: u8) -> Vec<u8> {
    let sos = if base == 1 { Class::R } else { Class::L };
    let mut cls: Vec<Class> = Vec::with_capacity(chars.len());
    // W1: marks take the class before them.
    for &c in chars {
        let k = class(c);
        let k = if k == Class::Nsm {
            cls.last().copied().unwrap_or(sos)
        } else {
            k
        };
        cls.push(k);
    }

    // W2: a number after a right-to-left letter is an Arabic number; it is
    // kept as `En` and marked, since it orders like one but counts as R for
    // the neutrals around it.
    let mut arabic_number = vec![false; cls.len()];
    let mut last_strong = sos;
    for (i, k) in cls.iter().enumerate() {
        match k {
            Class::R | Class::L => last_strong = *k,
            Class::En => arabic_number[i] = last_strong == Class::R,
            _ => {}
        }
    }

    // W4: one separator between two numbers joins them.
    for i in 1..cls.len().saturating_sub(1) {
        if matches!(cls[i], Class::Cs | Class::Et)
            && cls[i - 1] == Class::En
            && cls[i + 1] == Class::En
        {
            cls[i] = Class::En;
            arabic_number[i] = arabic_number[i - 1];
        }
    }
    // W5: signs and units next to a number belong to it.
    let mut i = 0;
    while i < cls.len() {
        if cls[i] == Class::Et {
            let start = i;
            while i < cls.len() && cls[i] == Class::Et {
                i += 1;
            }
            let before = start.checked_sub(1).filter(|&b| cls[b] == Class::En);
            let after = (i < cls.len() && cls[i] == Class::En).then_some(i);
            if let Some(n) = before.or(after) {
                let arabic = arabic_number[n];
                for j in start..i {
                    cls[j] = Class::En;
                    arabic_number[j] = arabic;
                }
            }
        } else {
            i += 1;
        }
    }
    // W6: what is left of them is neutral.
    for k in &mut cls {
        if matches!(k, Class::Et | Class::Cs) {
            *k = Class::On;
        }
    }

    // W7: a European number after a left-to-right letter is left to right.
    // Numbers otherwise stay numbers (levels below).
    let mut last_strong = sos;
    let mut is_l = vec![false; cls.len()];
    for (i, k) in cls.iter().enumerate() {
        match k {
            Class::R | Class::L => last_strong = *k,
            Class::En => is_l[i] = last_strong == Class::L && !arabic_number[i],
            _ => {}
        }
    }

    // The direction each char acts with for the neutrals: R or L.
    let mut dirs: Vec<Option<bool>> = (0..cls.len())
        .map(|i| match cls[i] {
            Class::R => Some(true),
            Class::L => Some(false),
            Class::En => Some(!is_l[i]),
            _ => None,
        })
        .collect();

    // N0: a pair of brackets takes one direction as a whole, so the closing
    // one never ends up on the other side of what it closes.
    resolve_brackets(chars, &mut dirs, base == 1);
    let strong_dir = |i: usize| -> Option<bool> { dirs[i] };

    // N1/N2: a run of neutrals between two of the same direction takes it,
    // otherwise the paragraph's.
    let mut rtl: Vec<bool> = (0..cls.len())
        .map(|i| strong_dir(i).unwrap_or(base == 1))
        .collect();
    let mut i = 0;
    while i < cls.len() {
        if strong_dir(i).is_none() {
            let start = i;
            while i < cls.len() && strong_dir(i).is_none() {
                i += 1;
            }
            let before = (0..start)
                .rev()
                .find_map(strong_dir)
                .unwrap_or(base == 1);
            let after = (i..cls.len()).find_map(strong_dir).unwrap_or(base == 1);
            let dir = if before == after { before } else { base == 1 };
            for r in &mut rtl[start..i] {
                *r = dir;
            }
        } else {
            i += 1;
        }
    }

    // I1/I2.
    let mut lv: Vec<u8> = (0..cls.len())
        .map(|i| {
            let number = cls[i] == Class::En && !is_l[i];
            match (base, number, rtl[i]) {
                (0, true, _) => 2,
                (0, false, true) => 1,
                (0, false, false) => 0,
                (_, true, _) => 2,
                (_, false, true) => 1,
                (_, false, false) => 2,
            }
        })
        .collect();

    // L1: whitespace at the end of the line goes to the paragraph's level.
    for (i, c) in chars.iter().enumerate().rev() {
        if c.is_whitespace() {
            lv[i] = base;
        } else {
            break;
        }
    }
    lv
}

/// The bracket that closes `open`, for the pairs UI text uses.
fn closing_of(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

/// UAX #9 N0: each pair of brackets (still neutral in `dirs`) takes the
/// paragraph's direction when it holds a letter of that direction; when it
/// holds only letters of the other one, it takes theirs if the text before
/// the pair runs that way too ("SysMain (Superfetch)" in an Arabic line),
/// and the paragraph's otherwise. A pair with no letters is left to its
/// neighbours.
fn resolve_brackets(chars: &[char], dirs: &mut [Option<bool>], base_rtl: bool) {
    // Pairs, by the place of their opening bracket.
    let mut open: Vec<(usize, char)> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (i, &c) in chars.iter().enumerate() {
        if dirs[i].is_some() {
            continue;
        }
        if let Some(close) = closing_of(c) {
            open.push((i, close));
        } else if let Some(at) = open.iter().rposition(|&(_, close)| close == c) {
            pairs.push((open[at].0, i));
            // What was opened inside and never closed is no pair.
            open.truncate(at);
        }
    }
    pairs.sort_unstable();

    for (start, end) in pairs {
        let inside = &dirs[start + 1..end];
        let dir = if inside.contains(&Some(base_rtl)) {
            base_rtl
        } else if inside.contains(&Some(!base_rtl)) {
            let before = dirs[..start].iter().rev().find_map(|d| *d).unwrap_or(base_rtl);
            if before == base_rtl { base_rtl } else { !base_rtl }
        } else {
            continue;
        };
        dirs[start] = Some(dir);
        dirs[end] = Some(dir);
    }
}

/// Brackets swap in right-to-left runs the shaper does not mirror itself.
fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

/// One run of a line: a byte range of the original text at one level.
struct Run {
    start: usize,
    end: usize,
    level: u8,
}

/// The runs of `line` (a byte range of `text`) in visual order.
fn visual_runs(text: &str, line: core::ops::Range<usize>, base: u8) -> Vec<Run> {
    let slice = &text[line.clone()];
    let chars: Vec<(usize, char)> = slice.char_indices().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let only: Vec<char> = chars.iter().map(|&(_, c)| c).collect();
    let lv = levels(&only, base);

    let mut runs: Vec<Run> = Vec::new();
    for (k, &(off, c)) in chars.iter().enumerate() {
        let start = line.start + off;
        let end = start + c.len_utf8();
        match runs.last_mut() {
            Some(r) if r.level == lv[k] => r.end = end,
            _ => runs.push(Run {
                start,
                end,
                level: lv[k],
            }),
        }
    }

    // L2: from the highest level down to the lowest odd one, reverse every
    // sequence of runs at that level or higher.
    let max = runs.iter().map(|r| r.level).max().unwrap_or(0);
    let min_odd = runs
        .iter()
        .map(|r| r.level)
        .filter(|l| l % 2 == 1)
        .min()
        .unwrap_or(max + 1);
    let mut level = max;
    while level >= min_odd && level > 0 {
        let mut i = 0;
        while i < runs.len() {
            if runs[i].level >= level {
                let start = i;
                while i < runs.len() && runs[i].level >= level {
                    i += 1;
                }
                runs[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    runs
}

/// Appends `range` of the original job to `out`, split where the original
/// sections change, with their formats. Right-to-left runs without a
/// right-to-left letter are reversed here, since the shaper would lay them
/// out left to right.
fn push_range(
    job: &LayoutJob,
    range: core::ops::Range<usize>,
    reverse: bool,
    out: &mut LayoutJob,
    leading_space: &mut f32,
) {
    let text = &job.text[range.clone()];
    let flip = reverse && !text.chars().any(is_rtl);
    for section in &job.sections {
        let s = section.byte_range.as_usize();
        let from = s.start.max(range.start);
        let to = s.end.min(range.end);
        if from >= to {
            continue;
        }
        let piece = &job.text[from..to];
        let start = out.text.len();
        if flip {
            out.text.extend(piece.chars().rev().map(mirrored));
        } else {
            out.text.push_str(piece);
        }
        out.sections.push(LayoutSection {
            leading_space: core::mem::take(leading_space),
            byte_range: ByteIndex(start)..ByteIndex(out.text.len()),
            format: section.format.clone(),
        });
    }
    if flip {
        // The pieces of a flipped run go right to left too.
        let n = job
            .sections
            .iter()
            .filter(|s| {
                let s = s.byte_range.as_usize();
                s.start.max(range.start) < s.end.min(range.end)
            })
            .count();
        if n > 1 {
            reorder_last_sections(out, n);
        }
    }
}

/// Reverses the order of the last `n` sections of `out` (rewriting the text
/// so the byte ranges stay in order).
fn reorder_last_sections(out: &mut LayoutJob, n: usize) {
    let first = out.sections.len() - n;
    let base = out.sections[first].byte_range.start.0;
    let pieces: Vec<(String, LayoutSection)> = out.sections[first..]
        .iter()
        .rev()
        .map(|s| (out.text[s.byte_range.as_usize()].to_owned(), s.clone()))
        .collect();
    out.text.truncate(base);
    out.sections.truncate(first);
    for (piece, mut section) in pieces {
        let start = out.text.len();
        out.text.push_str(&piece);
        section.byte_range = ByteIndex(start)..ByteIndex(out.text.len());
        out.sections.push(section);
    }
}

/// The width `range` of the job's text takes on one line.
fn measure(
    fonts: &mut FontsImpl,
    pixels_per_point: f32,
    job: &LayoutJob,
    range: core::ops::Range<usize>,
) -> f32 {
    let mut word = LayoutJob {
        wrap: Default::default(),
        halign: emath::Align::LEFT,
        justify: false,
        ..job.clone()
    };
    word.text.clear();
    word.sections.clear();
    let mut none = 0.0;
    push_range(job, range, false, &mut word, &mut none);
    if word.text.is_empty() {
        return 0.0;
    }
    MEASURING.with(|m| m.set(true));
    let galley = layout(fonts, pixels_per_point, Arc::new(word));
    MEASURING.with(|m| m.set(false));
    galley.rect.width()
}

/// Lines of one paragraph (`para`, a byte range of the text), broken at
/// spaces to fit `max_width`. Each line is a byte range; the space a line
/// is broken at stays at its end.
fn break_lines(
    fonts: &mut FontsImpl,
    pixels_per_point: f32,
    job: &LayoutJob,
    para: core::ops::Range<usize>,
    max_width: f32,
) -> Vec<core::ops::Range<usize>> {
    // Words, each with the whitespace after it.
    let text = &job.text[para.clone()];
    let mut words: Vec<core::ops::Range<usize>> = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (i, c) in text.char_indices() {
        if c == ' ' || c == '\t' {
            in_space = true;
        } else if in_space {
            words.push(para.start + start..para.start + i);
            start = i;
            in_space = false;
        }
    }
    words.push(para.start + start..para.end);

    let mut lines = Vec::new();
    let mut line_start = para.start;
    let mut width = 0.0;
    for w in words {
        let trimmed_end = w.start + job.text[w.clone()].trim_end_matches([' ', '\t']).len();
        let ink = measure(fonts, pixels_per_point, job, w.start..trimmed_end);
        let full = measure(fonts, pixels_per_point, job, w.clone());
        if width > 0.0 && width + ink > max_width {
            lines.push(line_start..w.start);
            line_start = w.start;
            width = 0.0;
        }
        width += full;
    }
    lines.push(line_start..para.end);
    lines
}

/// `job` with every line containing right-to-left text in visual order, or
/// `None` when there is none (or while measuring words).
pub(crate) fn visual_job(
    fonts: &mut FontsImpl,
    pixels_per_point: f32,
    job: &LayoutJob,
) -> Option<LayoutJob> {
    if MEASURING.with(Cell::get) || !job.text.chars().any(is_rtl) {
        return None;
    }
    let wrap = job.break_on_newline
        && job.wrap.max_width.is_finite()
        && job.wrap.max_width > 0.0;
    // A little slack: the reordered line is laid out again as a whole.
    let max_width = job.wrap.max_width - 1.0;

    let mut out = LayoutJob {
        text: String::with_capacity(job.text.len() + 8),
        sections: Vec::with_capacity(job.sections.len() * 2),
        ..job.clone()
    };
    let mut leading_space = job.sections.first().map_or(0.0, |s| s.leading_space);

    let mut para_start = 0;
    let text = &job.text;
    let mut paragraphs: Vec<(core::ops::Range<usize>, bool)> = Vec::new();
    for (i, c) in text.char_indices() {
        if c == '\n' {
            paragraphs.push((para_start..i, true));
            para_start = i + 1;
        }
    }
    paragraphs.push((para_start..text.len(), false));

    for (para, newline_after) in paragraphs {
        let base = u8::from(base_is_rtl(&text[para.clone()]));
        let lines = if wrap && para.start < para.end {
            break_lines(fonts, pixels_per_point, job, para.clone(), max_width)
        } else {
            vec![para.clone()]
        };
        let count = lines.len();
        for (n, line) in lines.into_iter().enumerate() {
            let last = n + 1 == count;
            // The space a line was broken at becomes the line break.
            let mut body = line;
            if !last && job.text[body.clone()].ends_with(' ') {
                body.end -= 1;
            }
            for run in visual_runs(text, body.clone(), base) {
                push_range(
                    job,
                    run.start..run.end,
                    run.level % 2 == 1,
                    &mut out,
                    &mut leading_space,
                );
            }
            if !last {
                push_newline(job, body.end, &mut out);
            }
        }
        if newline_after {
            push_newline(job, para.end, &mut out);
        }
    }
    if out.sections.is_empty() {
        return None;
    }
    Some(out)
}

/// Adds a line break with the format of the section at `at`.
fn push_newline(job: &LayoutJob, at: usize, out: &mut LayoutJob) {
    let format = job
        .sections
        .iter()
        .find(|s| {
            let r = s.byte_range.as_usize();
            r.start <= at && at < r.end.max(r.start + 1)
        })
        .or(job.sections.last())
        .map(|s| s.format.clone())
        .unwrap_or_default();
    let start = out.text.len();
    out.text.push('\n');
    out.sections.push(LayoutSection {
        leading_space: 0.0,
        byte_range: ByteIndex(start)..ByteIndex(out.text.len()),
        format,
    });
}

/// The runs of one line of `text` as they are drawn, left to right, with
/// `|` between them: what the layout does, as text, for tests. A
/// right-to-left run with a right-to-left letter is given in logical order
/// (the shaper turns it).
pub fn visual_order(text: &str) -> String {
    let base = u8::from(base_is_rtl(text));
    visual_runs(text, 0..text.len(), base)
        .iter()
        .map(|r| {
            let s = &text[r.start..r.end];
            if r.level % 2 == 1 && !s.chars().any(is_rtl) {
                s.chars().rev().map(mirrored).collect()
            } else {
                s.to_owned()
            }
        })
        .collect::<Vec<String>>()
        .join("|")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(text: &str) -> String {
        visual_order(text)
    }

    #[test]
    fn plain_left_to_right_text_is_one_run() {
        assert_eq!(order("CPU 65°C"), "CPU 65°C");
    }

    #[test]
    fn arabic_with_a_latin_word_puts_the_latin_word_left() {
        // Visual, left to right: "CPU", then the Arabic run (shaped right to left).
        assert_eq!(order("حرارة CPU"), "CPU|حرارة ");
    }

    #[test]
    fn a_number_with_its_unit_stays_together() {
        assert_eq!(order("الحرارة 65°C"), "65°C|الحرارة ");
        assert_eq!(order("الحمل 45%"), "45%|الحمل ");
    }

    #[test]
    fn arabic_inside_english_keeps_the_english_order() {
        assert_eq!(order("Hello عالم world"), "Hello |عالم| world");
    }

    #[test]
    fn punctuation_at_the_end_of_arabic_goes_left() {
        assert_eq!(order("مرحبا!"), "مرحبا!");
        // ")" comes first and is mirrored; the shaper mirrors the "(" in the
        // Arabic run itself.
        assert_eq!(order("نص (GPU)"), "(|GPU|نص (");
    }

    #[test]
    fn a_closing_bracket_stays_with_the_latin_words_it_closes() {
        // Was "(SysMain (Superfetch": the ")" went to the far left, mirrored.
        assert_eq!(order("تعطيل SysMain (Superfetch)"), "SysMain (Superfetch)|تعطيل ");
        assert_eq!(order("خدمة Windows Search [WSearch] متوقفة"), " متوقفة|Windows Search [WSearch]|خدمة ");
        // Nested, and with a number inside.
        assert_eq!(order("ملف Report (v2 (final))"), "Report (v2 (final))|ملف ");
    }

    #[test]
    fn brackets_around_arabic_or_after_arabic_follow_the_arabic() {
        // After Arabic the pair is the line's own: as before.
        assert_eq!(order("نص (GPU)"), "(|GPU|نص (");
        // Arabic inside: one right-to-left run, mirrored by the shaper.
        assert_eq!(order("نص (عربي)"), "نص (عربي)");
        // A bracket never closed, and one never opened, change nothing.
        assert_eq!(order("نص GPU)"), "(|GPU|نص ");
        assert_eq!(order("CPU (65°C)"), "CPU (65°C)");
    }

    #[test]
    fn brackets_in_an_english_line_with_arabic_inside_stay_english() {
        assert_eq!(order("Name (اسم) here"), "Name (|اسم|) here");
    }

    #[test]
    fn a_space_after_a_tail_keeps_its_own_width_in_view() {
        // "زر ابدأ": the reh's tail takes 2 px of a 3.5 px space.
        assert_eq!(space_after_tail(3.5, 2.0), 5.5);
        // No tail, no change; a tail never more than doubles the space.
        assert_eq!(space_after_tail(3.5, 0.0), 3.5);
        assert_eq!(space_after_tail(3.5, -1.0), 3.5);
        assert_eq!(space_after_tail(3.5, 9.0), 7.0);
    }

    #[test]
    fn the_base_direction_follows_the_first_letter() {
        assert!(base_is_rtl("123 مرحبا"));
        assert!(!base_is_rtl("GPU مرحبا"));
    }
}

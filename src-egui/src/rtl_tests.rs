//! How a line that mixes Arabic and Latin is put in order for drawing
//! (the layout in `third_party/epaint`, which the workspace's tests do not
//! reach on their own). Each case reads left to right as it is drawn, `|`
//! between runs; an Arabic run is given as typed (the shaper turns it).

use egui::epaint::text::visual_order as order;

#[test]
fn plain_left_to_right_text_is_one_run() {
    assert_eq!(order("CPU 65°C"), "CPU 65°C");
}

#[test]
fn arabic_with_a_latin_word_puts_the_latin_word_left() {
    assert_eq!(order("حرارة CPU"), "CPU|حرارة ");
}

#[test]
fn a_number_with_its_unit_stays_together() {
    assert_eq!(order("الحرارة 65°C"), "65°C|الحرارة ");
    assert_eq!(order("الحمل 45%"), "45%|الحمل ");
    assert_eq!(order("حرارة المعالج 86°"), "86°|حرارة المعالج ");
}

#[test]
fn arabic_inside_english_keeps_the_english_order() {
    assert_eq!(order("Hello عالم world"), "Hello |عالم| world");
}

#[test]
fn a_closing_bracket_stays_with_the_latin_words_it_closes() {
    // Was "(SysMain (Superfetch": the ")" went to the far left, mirrored.
    assert_eq!(
        order("تعطيل SysMain (Superfetch)"),
        "SysMain (Superfetch)|تعطيل "
    );
    assert_eq!(
        order("خدمة Windows Search [WSearch] متوقفة"),
        " متوقفة|Windows Search [WSearch]|خدمة "
    );
    // Nested.
    assert_eq!(order("ملف Report (v2 (final))"), "Report (v2 (final))|ملف ");
}

#[test]
fn brackets_around_arabic_or_after_arabic_follow_the_arabic() {
    // After Arabic the pair is the line's own: ")" is drawn first, turned.
    assert_eq!(order("نص (GPU)"), "(|GPU|نص (");
    // Arabic inside: one right-to-left run, mirrored by the shaper.
    assert_eq!(order("نص (عربي)"), "نص (عربي)");
    // A bracket never opened changes nothing.
    assert_eq!(order("نص GPU)"), "(|GPU|نص ");
    assert_eq!(order("CPU (65°C)"), "CPU (65°C)");
}

#[test]
fn brackets_in_an_english_line_with_arabic_inside_stay_english() {
    assert_eq!(order("Name (اسم) here"), "Name (|اسم|) here");
}

#[test]
fn punctuation_at_the_end_of_arabic_goes_left() {
    assert_eq!(order("مرحبا!"), "مرحبا!");
}

fn letters(text: &str) -> Vec<char> {
    // A bracket may be drawn turned: both ways count as the same letter.
    let mut all: Vec<char> = text
        .chars()
        .filter(|c| *c != '|')
        .map(|c| match c {
            ')' => '(',
            ']' => '[',
            c => c,
        })
        .collect();
    all.sort_unstable();
    all
}

proptest::proptest! {
    /// Putting a line in order never loses, adds or changes a letter.
    #[test]
    fn ordering_a_line_keeps_every_letter(text in "[ا-ي a-zA-Z0-9()\\[\\].,:%°-]{0,40}") {
        proptest::prop_assert_eq!(letters(&order(&text)), letters(&text));
    }

    /// A line with no right-to-left letter is left exactly as typed.
    #[test]
    fn a_line_without_arabic_is_untouched(text in "[a-zA-Z0-9 ()\\[\\].,:%°-]{0,40}") {
        proptest::prop_assert_eq!(order(&text), text);
    }

    /// Latin words with a bracketed Latin word after them stay whole, in
    /// their own order, wherever they stand after Arabic.
    #[test]
    fn a_bracketed_latin_word_stays_with_the_latin_before_it(
        arabic in "[ا-ي]{1,8}",
        name in "[A-Za-z]{1,10}",
        inside in "[A-Za-z]{1,10}",
    ) {
        let line = format!("{arabic} {name} ({inside})");
        let expected = format!("{name} ({inside})|{arabic} ");
        proptest::prop_assert_eq!(order(&line), expected);
    }
}

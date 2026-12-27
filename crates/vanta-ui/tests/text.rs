//! Text with the bundled fonts: the specimen of `03` F1.3, and the parts of
//! the text system (fallback, cache, tabular figures, ellipsis, line
//! heights, hit-testing, selection, measuring, drawing).
#![cfg(windows)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta_ui::layout::{Direction, Kind, Props, Size, Stack, Tree};
use vanta_ui::text::{
    self, content_direction, draw_width, label_direction, label_para, Digits, GlyphRun, Hit, Para,
    Style, Text, UiFont,
};
use vanta_ui::tokens::{typography, Theme, TEXT_PRIMARY};
use vanta_ui::{Ui, Window, WindowOptions};
use windows_numerics::Vector2;

const INF: f32 = f32::INFINITY;
const LTR: Direction = Direction::Ltr;
const RTL: Direction = Direction::Rtl;

/// Arabic, English, digits, brackets, and a space between two short
/// Arabic words (`لا بد`): the brackets and the space are what 0.1.0 drew
/// wrong.
const SPECIMEN: &str = "لا بد من VANTA (2026) [نسخة 2]";

/// The specimen at `body` (14 DIP), right to left, with the bundled fonts
/// only: each run in drawing order with its text, font, bidi level, glyph
/// count and advance (DIP). Checked against a rendering by eye
/// (`examples/text-specimen.rs`).
const SPECIMEN_RUNS: [(&str, &str, u32, usize, f32); 12] = [
    ("لا", text::ARABIC, 1, 1, 7.2520),
    (" ", text::LATIN, 1, 1, 3.9375),
    ("بد", text::ARABIC, 1, 2, 10.9760),
    (" ", text::LATIN, 1, 1, 3.9375),
    ("من", text::ARABIC, 1, 2, 16.7580),
    (" ", text::LATIN, 1, 1, 3.9375),
    ("VANTA (2026)", text::LATIN, 2, 12, 95.1562),
    (" [", text::LATIN, 1, 2, 9.0439),
    ("نسخة", text::ARABIC, 1, 4, 31.0660),
    (" ", text::LATIN, 1, 1, 3.9375),
    ("2", text::LATIN, 2, 1, 8.5381),
    ("]", text::LATIN, 1, 1, 5.1064),
];

fn run_of<'a>(runs: &'a [GlyphRun], source: &str, text: &str) -> &'a GlyphRun {
    runs.iter()
        .find(|r| &source[r.text.clone()] == text)
        .unwrap_or_else(|| panic!("no run {text:?}"))
}

#[test]
fn the_specimen_renders_with_the_stored_glyphs_and_advances() {
    let text = Text::new().unwrap();
    let layout = text
        .layout(SPECIMEN, Style::BODY, Para::new(RTL), INF)
        .unwrap();
    let runs = layout.runs().unwrap();
    let got: Vec<_> = runs
        .iter()
        .map(|r| {
            (
                &SPECIMEN[r.text.clone()],
                r.family.as_str(),
                r.level,
                r.glyphs.len(),
                r.advance(),
            )
        })
        .collect();
    assert_eq!(got.len(), SPECIMEN_RUNS.len(), "{got:#?}");
    for (g, want) in got.iter().zip(SPECIMEN_RUNS) {
        assert_eq!(
            (g.0, g.1, g.2, g.3),
            (want.0, want.1, want.2, want.3),
            "{got:#?}"
        );
        assert!((g.4 - want.4).abs() < 0.01, "{g:?} is not {want:?}");
    }
    assert!(runs.iter().all(|r| r.bundled), "only the bundled fonts");
    assert!(
        runs.iter().all(|r| r.glyphs.iter().all(|&g| g != 0)),
        "no glyph missing"
    );
    assert_eq!(
        runs.iter().map(|r| r.glyphs.len()).sum::<usize>(),
        29,
        "30 characters, لا one glyph"
    );
    assert!(
        (layout.size().w - 199.6467).abs() < 0.05,
        "{:?}",
        layout.size()
    );
    assert_eq!(
        layout.size().h,
        typography::BODY.line * typography::ARABIC_LINE
    );

    // The space between the two short words: a space glyph, as wide as
    // one, with the words that far apart.
    let (la, space, bd) = (&runs[0], &runs[1], &runs[2]);
    assert_eq!(space.glyphs, vec![space.glyph_for(' ')]);
    assert!(space.advance() > 3.0);
    assert!((la.span().0 - bd.span().1 - space.advance()).abs() < 0.001);

    // Brackets: mirrored where right to left, as written where left to
    // right.
    let open = run_of(&runs, SPECIMEN, " [");
    assert_eq!(open.glyphs[1], open.glyph_for(']'));
    let close = run_of(&runs, SPECIMEN, "]");
    assert_eq!(close.glyphs[0], close.glyph_for('['));
    // The left-to-right part is drawn as in an English line (Inter
    // raises brackets around figures: contextual forms).
    let latin = run_of(&runs, SPECIMEN, "VANTA (2026)");
    let english = text
        .layout("VANTA (2026)", Style::BODY, Para::new(LTR), INF)
        .unwrap()
        .runs()
        .unwrap();
    assert_eq!(english.len(), 1);
    assert_eq!(latin.glyphs, english[0].glyphs);
    assert_ne!(latin.glyphs[6], latin.glyph_for(')'));

    // Digits: Latin, left to right.
    let digits: Vec<u16> = "2026".chars().map(|c| latin.glyph_for(c)).collect();
    assert_eq!(latin.glyphs[7..11], digits[..]);
    let two = run_of(&runs, SPECIMEN, "2");
    assert_eq!(two.glyphs[0], two.glyph_for('2'));

    // Read from the right: لا بد من, VANTA (2026), then [نسخة 2].
    let rights: Vec<f32> = ["لا", "بد", "من", "VANTA (2026)", "نسخة"]
        .iter()
        .map(|t| run_of(&runs, SPECIMEN, t).span().1)
        .collect();
    assert!(rights.windows(2).all(|w| w[0] > w[1]), "{rights:?}");
    let word = run_of(&runs, SPECIMEN, "نسخة");
    assert!(two.span().1 <= word.span().0 && close.span().1 <= two.span().0 + 0.001);
}

#[test]
fn the_bundled_fonts_load_from_memory() {
    let text = Text::new().unwrap();
    let mut families = text.fonts().families();
    families.sort();
    let mut bundled = vec![text::LATIN, text::ARABIC, text::NUMBERS];
    bundled.sort();
    assert_eq!(families, bundled);
}

#[test]
fn what_the_bundled_fonts_lack_falls_back_to_installed_fonts() {
    let text = Text::new().unwrap();
    let s = "Hi שלום ไทย 你好 😀";
    let runs = text
        .layout(s, Style::BODY, Para::new(LTR), INF)
        .unwrap()
        .runs()
        .unwrap();
    assert!(
        runs.iter().all(|r| r.glyphs.iter().all(|&g| g != 0)),
        "no glyph missing"
    );
    assert!(run_of(&runs, s, "Hi ").bundled);
    for chain in ["שלום", "ไทย"] {
        let run = run_of(&runs, s, chain);
        assert!(
            text::FALLBACK.contains(&run.family.as_str()),
            "{chain}: {}",
            run.family
        );
    }
    for system in ["你好", "😀"] {
        assert!(!run_of(&runs, s, system).bundled, "{system}");
    }
}

#[test]
fn layouts_are_cached_per_string_style_and_width() {
    let text = Text::new().unwrap();
    let ltr = Para::new(LTR);
    let a = text.layout("Cache", Style::BODY, ltr, 100.0).unwrap();
    let made = text.layouts_made();
    let b = text.layout("Cache", Style::BODY, ltr, 100.0).unwrap();
    assert!(Rc::ptr_eq(&a, &b));
    assert_eq!(text.layouts_made(), made);
    text.layout("Cache", Style::BODY, ltr, 120.0).unwrap();
    text.layout("Cache", Style::CAPTION, ltr, 100.0).unwrap();
    text.layout("Cache!", Style::BODY, ltr, 100.0).unwrap();
    text.layout("Cache", Style::BODY, Para::new(RTL), 100.0)
        .unwrap();
    assert_eq!(text.layouts_made(), made + 4);

    // Text that fits is measured once, whatever width it is offered.
    text.measure("Fits", Style::BODY, ltr, 300.0).unwrap();
    let made = text.layouts_made();
    for width in [200.0, 250.0, 280.0] {
        text.measure("Fits", Style::BODY, ltr, width).unwrap();
    }
    assert_eq!(text.layouts_made(), made);

    // The cache is bounded: old layouts are made again.
    for i in 0..600 {
        text.layout(&i.to_string(), Style::BODY, ltr, INF).unwrap();
    }
    let made = text.layouts_made();
    text.layout("599", Style::BODY, ltr, INF).unwrap();
    assert_eq!(text.layouts_made(), made, "a recent one is kept");
    text.layout("0", Style::BODY, ltr, INF).unwrap();
    assert_eq!(text.layouts_made(), made + 1, "an old one was let go");
}

#[test]
fn numbers_have_tabular_figures() {
    let text = Text::new().unwrap();
    let width =
        |s: &str, style: Style, para: Para| text.layout(s, style, para, INF).unwrap().size().w;
    for digits in [Digits::Latin, Digits::ArabicIndic] {
        for direction in [LTR, RTL] {
            let para = Para::new(direction).digits(digits);
            let ones = width("1111", Style::BODY.number(), para);
            let eights = width("8888", Style::BODY.number(), para);
            assert!(
                (ones - eights).abs() < 0.01,
                "{digits:?} {direction:?}: {ones} vs {eights}"
            );
        }
    }
    let runs = text
        .layout("1234", Style::BODY.number(), Para::new(LTR), INF)
        .unwrap()
        .runs()
        .unwrap();
    assert!(runs.iter().all(|r| r.family == text::NUMBERS));
    // Body text keeps Inter's proportional figures.
    let ltr = Para::new(LTR);
    assert!(width("1111", Style::BODY, ltr) + 1.0 < width("8888", Style::BODY, ltr));
}

#[test]
fn digits_follow_the_setting_not_the_region() {
    let text = Text::new().unwrap();
    let digit = |run: &GlyphRun, set: &str| {
        run.glyphs
            .iter()
            .any(|&g| set.chars().any(|c| run.glyph_for(c) == g))
    };
    for direction in [LTR, RTL] {
        for s in ["نسخة 2026", "2026", "من 1 إلى 9"] {
            let latin = text
                .layout(s, Style::BODY, Para::new(direction), INF)
                .unwrap()
                .runs()
                .unwrap();
            assert!(
                latin.iter().any(|r| digit(r, "0123456789")),
                "{direction:?} {s:?}"
            );
            assert!(
                !latin.iter().any(|r| digit(r, "٠١٢٣٤٥٦٧٨٩")),
                "{direction:?} {s:?}"
            );
            let para = Para::new(direction).digits(Digits::ArabicIndic);
            let indic = text
                .layout(s, Style::BODY, para, INF)
                .unwrap()
                .runs()
                .unwrap();
            // No letter before it in a left-to-right paragraph: Latin, as
            // Windows' "Context" native digits are.
            let native = !(direction == LTR && s == "2026");
            assert_eq!(
                indic.iter().any(|r| digit(r, "٠١٢٣٤٥٦٧٨٩")),
                native,
                "{direction:?} {s:?}"
            );
            assert_eq!(
                indic.iter().any(|r| digit(r, "0123456789")),
                !native,
                "{direction:?} {s:?}"
            );
        }
    }
}

/// `03` F3.3: the specimen is set again in the UI's typography as it
/// changes, in the same text system: an installed family (Segoe UI, which
/// every Windows has, Arabic included) with Arabic-Indic digits, then the
/// bundled fonts and Latin digits again, glyph for glyph as stored.
#[test]
fn the_specimen_follows_the_typography_while_it_runs() {
    let text = Text::new().unwrap();
    let runs = |text: &Text| {
        text.layout(SPECIMEN, Style::BODY, Para::new(RTL), INF)
            .unwrap()
            .runs()
            .unwrap()
    };
    let stored = |runs: &[GlyphRun]| -> Vec<(String, String, usize)> {
        runs.iter()
            .map(|r| {
                (
                    SPECIMEN[r.text.clone()].to_owned(),
                    r.family.clone(),
                    r.glyphs.len(),
                )
            })
            .collect()
    };
    let first = stored(&runs(&text));
    assert!(first
        .iter()
        .all(|(_, f, _)| f == text::LATIN || f == text::ARABIC));

    let segoe = text.fonts().find_installed("segoe ui").expect("Segoe UI");
    assert!(text
        .set_typography(&UiFont::Installed(segoe.clone()), Digits::ArabicIndic)
        .unwrap());
    assert_eq!(text.font(), UiFont::Installed(segoe.clone()));
    let made = text.layouts_made();
    let changed = runs(&text);
    assert_eq!(text.layouts_made(), made + 1, "laid out again, not kept");
    assert!(
        changed.iter().all(|r| r.family == segoe),
        "{:?}",
        stored(&changed)
    );
    let indic = |r: &GlyphRun| {
        r.glyphs
            .iter()
            .any(|&g| "٢٠٦".chars().any(|c| r.glyph_for(c) == g))
    };
    assert!(changed.iter().any(indic), "Arabic-Indic digits");
    // A number keeps its own font.
    let number = text
        .layout(
            "1234",
            Style::BODY.number(),
            Para::new(LTR).digits(Digits::Latin),
            INF,
        )
        .unwrap()
        .runs()
        .unwrap();
    assert!(number.iter().all(|r| r.family == text::NUMBERS));
    // A paragraph that asks for Latin digits keeps them.
    let latin = text
        .layout(
            "2026",
            Style::BODY,
            Para::new(LTR).digits(Digits::Latin),
            INF,
        )
        .unwrap()
        .runs()
        .unwrap();
    assert!(!latin.iter().any(indic));

    // Not installed: refused, nothing changes.
    assert!(text
        .set_typography(
            &UiFont::Installed("No Such Family 3.3".into()),
            Digits::Latin
        )
        .is_err());
    assert_eq!(text.font(), UiFont::Installed(segoe));
    assert_eq!(text.digits(), Digits::ArabicIndic);

    assert!(text
        .set_typography(&UiFont::Bundled, Digits::Latin)
        .unwrap());
    assert!(
        !text.set_typography(&UiFont::Bundled, Digits::Ui).unwrap(),
        "no change"
    );
    assert_eq!(stored(&runs(&text)), first);
}

/// With Arabic-Indic digits, digits in or after Latin text stay Latin:
/// a product name, a version of Windows, an English line.
#[test]
fn arabic_indic_digits_leave_latin_names_alone() {
    let text = Text::new().unwrap();
    let digits_in = |s: &str, direction: Direction| {
        let para = Para::new(direction).digits(Digits::ArabicIndic);
        let layout = text.layout(s, Style::BODY, para, INF).unwrap();
        let runs = layout.runs().unwrap();
        let has = |set: &str| {
            runs.iter().any(|r| {
                r.glyphs
                    .iter()
                    .any(|&g| set.chars().any(|c| r.glyph_for(c) == g))
            })
        };
        (has("0123456789"), has("٠١٢٣٤٥٦٧٨٩"))
    };
    for s in [
        "NVIDIA GeForce MX250",
        "Windows 11 Home",
        "Intel(R) Core(TM) i7-10510U",
    ] {
        assert_eq!(digits_in(s, RTL), (true, false), "{s}");
    }
    assert_eq!(digits_in("Display 28/34", LTR), (true, false));
    assert_eq!(digits_in("18.5 غيغابايت متاحة من 120", RTL), (false, true));
    assert_eq!(
        digits_in("نسخة VANTA 2", RTL),
        (true, false),
        "after a Latin word"
    );
}

#[test]
fn a_single_line_stays_one_whatever_breaks_are_in_it() {
    let text = Text::new().unwrap();
    let one = |s: &str| {
        let line = Para::new(LTR).single_line();
        text.measure(s, Style::BODY, line, INF).unwrap()
    };
    let plain = one("One two");
    for broken in ["One\ntwo", "One\u{2028}two", "One\u{85}two"] {
        let size = one(broken);
        assert_eq!((size.w, size.h), (plain.w, plain.h), "{broken:?}");
    }
}

#[test]
fn a_line_too_long_ends_in_an_ellipsis_on_its_end_side() {
    let text = Text::new().unwrap();
    let en = "The quick brown fox jumps over the lazy dog";
    let ar = "يُقص السطر الواحد بثلاث نقاط حين لا يتسع للعرض";
    for (s, direction) in [(en, LTR), (ar, RTL)] {
        let layout = text
            .layout(s, Style::BODY, Para::new(direction).single_line(), 120.0)
            .unwrap();
        assert!(layout.size().w <= 120.0 + 0.01, "{s}");
        assert_eq!(layout.lines(), 1);
        let runs = layout.runs().unwrap();
        let ellipsis = runs.iter().find(|r| r.ellipsis).expect("an ellipsis");
        assert_eq!(ellipsis.glyphs, vec![ellipsis.glyph_for('…')]);
        let (left, right) = ellipsis.span();
        let mut others = runs.iter().filter(|r| !r.ellipsis);
        match direction {
            LTR => assert!(others.all(|r| r.span().1 <= left + 0.01)),
            RTL => assert!(others.all(|r| r.span().0 >= right - 0.01)),
        }
    }
    let ltr = Para::new(LTR).single_line();
    let fits = text.layout("Short", Style::BODY, ltr, 120.0).unwrap();
    assert!(
        fits.runs().unwrap().iter().all(|r| !r.ellipsis),
        "what fits is not cut"
    );
    let natural = text.layout(en, Style::BODY, ltr, INF).unwrap();
    assert!(
        natural.runs().unwrap().iter().all(|r| !r.ellipsis),
        "nor at its own width"
    );
    let spaced = text.layout("Trailing ", Style::BODY, ltr, INF).unwrap();
    assert!(
        spaced.runs().unwrap().iter().all(|r| !r.ellipsis),
        "nor for a trailing space"
    );
}

#[test]
fn wrapped_text_stops_at_its_last_line_with_an_ellipsis() {
    let text = Text::new().unwrap();
    let long = "The quick brown fox jumps over the lazy dog again and again";
    let all = text
        .layout(long, Style::BODY, Para::new(LTR), 120.0)
        .unwrap();
    assert_eq!(all.lines(), 4);
    let two = text
        .layout(long, Style::BODY, Para::new(LTR).max_lines(2), 120.0)
        .unwrap();
    assert_eq!(two.lines(), 2);
    assert_eq!(two.size().h, 2.0 * typography::BODY.line);
    let runs = two.runs().unwrap();
    let ellipsis = runs.iter().find(|r| r.ellipsis).expect("an ellipsis");
    assert!(ellipsis.y > typography::BODY.line, "on the second line");
}

#[test]
fn arabic_lines_are_taller_and_never_letter_spaced() {
    let text = Text::new().unwrap();
    for (style, step) in [
        (Style::DISPLAY, typography::DISPLAY),
        (Style::BODY, typography::BODY),
        (Style::MICRO, typography::MICRO),
    ] {
        let latin = text.layout("Badge", style, Para::new(LTR), INF).unwrap();
        let arabic = text.layout("شارة", style, Para::new(RTL), INF).unwrap();
        assert_eq!(latin.line_height(), step.line);
        assert!((arabic.line_height() - step.line * typography::ARABIC_LINE).abs() < 0.001);
    }
    // `micro` spaces Latin letters by 4 % of its size, Arabic not at all,
    // in the same string too.
    let tracking = typography::MICRO.tracking * typography::MICRO.size;
    let s = "IIII شارة";
    let runs = text
        .layout(s, Style::MICRO, Para::new(RTL), INF)
        .unwrap()
        .runs()
        .unwrap();
    let latin = run_of(&runs, s, "IIII");
    for (advance, design) in latin.advances.iter().zip(latin.design_advances()) {
        assert!(
            (advance - design - tracking).abs() < 0.01,
            "{advance} {design}"
        );
    }
    let arabic = run_of(&runs, s, "شارة");
    // `body.strong` has `micro`'s weight and no spacing.
    let plain = text
        .layout("شارة", Style::BODY_STRONG, Para::new(RTL), INF)
        .unwrap()
        .runs()
        .unwrap();
    let scale = typography::MICRO.size / typography::BODY_STRONG.size;
    for (a, b) in arabic.advances.iter().zip(&plain[0].advances) {
        assert!((a - b * scale).abs() < 0.01, "{a} vs {}", b * scale);
    }
}

#[test]
fn hit_testing_finds_characters_and_carets_in_both_directions() {
    let text = Text::new().unwrap();
    let hello = text
        .layout("Hello", Style::BODY, Para::new(LTR), INF)
        .unwrap();
    let w = hello.size().w;
    assert_eq!(
        hello.hit(0.5, 10.0),
        Hit {
            index: 0,
            trailing: false,
            inside: true
        }
    );
    assert_eq!(
        hello.hit(w - 0.5, 10.0),
        Hit {
            index: 4,
            trailing: true,
            inside: true
        }
    );
    assert!(!hello.hit(w + 20.0, 10.0).inside);
    assert_eq!(hello.caret(0, false).x, 0.0);
    assert!((hello.caret(4, true).x - w).abs() < 0.01);
    assert_eq!(hello.caret(0, false).h, typography::BODY.line);

    // Right to left the first character is at the right edge.
    let arabic = text
        .layout("مرحبا", Style::BODY, Para::new(RTL), INF)
        .unwrap();
    let w = arabic.size().w;
    assert!((arabic.caret(0, false).x - w).abs() < 0.01);
    assert!(arabic.caret(arabic.text().len(), false).x.abs() < 0.01);
    assert_eq!(arabic.hit(w - 0.5, 10.0).index, 0);

    // Positions are byte offsets: past a four-byte emoji.
    let mixed = text
        .layout("a😀b", Style::BODY, Para::new(LTR), INF)
        .unwrap();
    let b = mixed.caret(5, false).x;
    assert!(b > mixed.caret(1, false).x);
    assert_eq!(mixed.hit(b + 0.5, 10.0).index, 5);

    // And past the marks that keep digits Latin.
    let number = text
        .layout("نسخة 25 هنا", Style::BODY, Para::new(RTL), INF)
        .unwrap();
    let two = "نسخة ".len();
    let x = number.caret(two, false).x;
    assert_eq!(number.hit(x + 0.5, 10.0).index, two);
}

#[test]
fn a_selection_across_directions_has_a_rectangle_per_piece() {
    let text = Text::new().unwrap();
    let s = "abc مرحبا def";
    let layout = text.layout(s, Style::BODY, Para::new(LTR), INF).unwrap();
    assert_eq!(layout.selection(0..3).len(), 1, "one Latin word");
    assert!(layout.selection(0..0).is_empty());
    let pieces = layout.selection(2.."abc مر".len());
    assert!(pieces.len() >= 2, "{pieces:?}");
    let total: f32 = pieces.iter().map(|r| r.w).sum();
    assert!(
        total > 0.0
            && pieces
                .iter()
                .all(|r| r.h == typography::BODY.line * typography::ARABIC_LINE)
    );
}

#[test]
fn text_measures_to_the_width_it_is_offered() {
    let text = Text::new().unwrap();
    let long = "The quick brown fox jumps over the lazy dog";
    let ltr = Para::new(LTR);
    let natural = text.measure(long, Style::BODY, ltr, INF).unwrap();
    assert_eq!(natural.h, typography::BODY.line);
    assert_eq!(
        text.measure(long, Style::BODY, ltr, natural.w + 10.0)
            .unwrap(),
        natural
    );
    let wrapped = text.measure(long, Style::BODY, ltr, 120.0).unwrap();
    assert!(
        wrapped.w <= 120.0 && wrapped.h >= 2.0 * typography::BODY.line,
        "{wrapped:?}"
    );
    let cut = text
        .measure(long, Style::BODY, ltr.single_line(), 120.0)
        .unwrap();
    assert!(cut.w <= 120.0 && cut.h == typography::BODY.line, "{cut:?}");

    // As a leaf of the layout tree, in a column 120 DIP wide.
    let mut tree = Tree::new();
    let column = tree.add(Kind::Stack(Stack::column()), Props::fixed(120.0, 400.0));
    let leaf = tree.add(
        Kind::Leaf(text.leaf(long, Style::BODY, ltr)),
        Props::default(),
    );
    tree.append(column, leaf);
    tree.set_root(column);
    tree.layout(Size::new(120.0, 400.0), 1.0, LTR);
    let frame = tree.frame(leaf);
    assert_eq!(frame.h, wrapped.h);
}

#[test]
fn laying_out_again_at_the_measured_width_keeps_the_lines() {
    let text = Text::new().unwrap();
    let strings = [
        "The quick brown fox jumps over the lazy dog again and again",
        "يُقص السطر الواحد بثلاث نقاط حين لا يتسع للعرض المتاح له في الصف",
        SPECIMEN,
    ];
    for s in strings {
        for direction in [LTR, RTL] {
            for width in [60.0, 97.5, 120.0, 201.25, 333.0] {
                let para = Para::new(direction);
                let a = text.layout(s, Style::BODY, para, width).unwrap();
                let b = text.layout(s, Style::BODY, para, a.size().w).unwrap();
                assert_eq!(a.lines(), b.lines(), "{s} at {width}");
                assert!((a.size().w - b.size().w).abs() < 0.001, "{s} at {width}");
            }
        }
    }
}

#[test]
fn text_is_drawn_at_its_measured_width_unless_its_frame_is_a_pixel_narrower() {
    assert_eq!(
        draw_width(100.4, 100.0, 1.0),
        100.4,
        "snapped under a pixel narrower"
    );
    assert_eq!(
        draw_width(100.4, 120.0, 1.0),
        120.0,
        "a wider frame: aligned in it"
    );
    assert_eq!(
        draw_width(100.4, 80.0, 1.0),
        80.0,
        "much narrower: laid out again"
    );
    assert_eq!(
        draw_width(100.4, 99.8, 2.0),
        99.8,
        "at 200 % a pixel is half a DIP"
    );
}

#[test]
fn content_takes_the_direction_of_its_first_letter() {
    assert_eq!(content_direction("Steam (64-bit)", RTL), LTR);
    assert_eq!(content_direction("ستيم", LTR), RTL);
    assert_eq!(
        content_direction("2026 مرحبا", LTR),
        RTL,
        "digits are not letters"
    );
    assert_eq!(content_direction("שלום", LTR), RTL);
    assert_eq!(content_direction("123 !", RTL), RTL, "no letter: the UI's");
    assert_eq!(content_direction("", LTR), LTR);
}

#[test]
fn a_label_keeps_the_order_it_is_written_in() {
    // A name in the other script than the UI's.
    assert_eq!(label_direction("Speakers (Realtek(R) Audio)", RTL), LTR);
    assert_eq!(label_direction("أداة تشخيص Microsoft DirectX", LTR), RTL);
    // The UI's own words, also when a Latin name comes first.
    assert_eq!(label_direction("VANTA على كل شاشة", RTL), RTL);
    assert_eq!(label_direction("إيقاف", RTL), RTL);
    assert_eq!(label_direction("Hidden", LTR), LTR);
    assert_eq!(label_direction("60", RTL), RTL, "no letter: the UI's");

    // It starts where the UI's lines start, whichever way it runs: in a box
    // of 300, from the left of a left-to-right UI and to the right edge of
    // a right-to-left one.
    let text = Text::new().unwrap();
    let ends = |s: &str, ui| {
        let line = text.layout(s, Style::BODY, label_para(s, ui), 300.0);
        let line = line.unwrap();
        let at = |i, trailing| line.caret(i, trailing).x;
        let last = s.char_indices().last().unwrap().0;
        let (a, b) = (at(0, false), at(last, true));
        (a.min(b), a.max(b))
    };
    let (left, right) = ends("مفكرة", LTR);
    assert!(left < 1.0 && right < 100.0, "{left} {right}");
    let (left, right) = ends("Notepad", RTL);
    assert!(left > 200.0 && right > 299.0, "{left} {right}");
    let (left, _) = ends("Notepad", LTR);
    assert!(left < 1.0, "{left}");
    let (_, right) = ends("مفكرة", RTL);
    assert!(right > 299.0, "{right}");
}

#[test]
fn text_draws_in_its_colour_inside_its_box_only() {
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "text",
            size: (320.0, 120.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let text = ui.text().unwrap();
    let layout = text
        .layout("VANTA نص", Style::TITLE, Para::new(LTR), INF)
        .unwrap();
    let (x, y) = (24.0, 30.0);
    let size = windows::Foundation::Size {
        Width: 320.0,
        Height: 120.0,
    };
    let drawn = Rc::clone(&layout);
    let surface = ui
        .surfaces()
        .create(
            size,
            window.scale(),
            Box::new(move |ctx, _| drawn.draw(ctx, x, y, TEXT_PRIMARY.get(Theme::Dark))),
        )
        .unwrap();
    let sprite = ui.compositor().CreateSpriteVisual().unwrap();
    sprite.SetBrush(surface.brush()).unwrap();
    sprite.SetSize(Vector2 { X: 320.0, Y: 120.0 }).unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&sprite)
        .unwrap();
    ui.run_until(|| false, Duration::from_millis(400)).unwrap();

    let image = common::capture(window.hwnd().unwrap(), true).unwrap();
    let scale = window.scale();
    let (w, h) = (layout.size().w, layout.size().h);
    let (mut inside, mut outside) = (0, 0);
    for py in 0..image.height {
        for px in 0..image.width {
            let [r, g, b] = image.rgb(px, py);
            if r.min(g).min(b) < 200 {
                continue;
            }
            let (dx, dy) = (px as f32 / scale, py as f32 / scale);
            if dx >= x - 2.0 && dx <= x + w + 2.0 && dy >= y - 4.0 && dy <= y + h + 4.0 {
                inside += 1;
            } else {
                outside += 1;
            }
        }
    }
    assert!(inside > 100, "{inside} bright pixels in the text's box");
    assert_eq!(outside, 0, "none outside it");
}

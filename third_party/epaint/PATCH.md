# epaint 0.37.0 — patch

Unmodified copy of `epaint` 0.37.0 from crates.io with these additions, wired in
through `[patch.crates-io]` in the workspace `Cargo.toml`.

**Changes:** `src/text/bidi.rs` and `src/text/translate.rs` (new), a few
lines at the top of `layout()` and in `layout_shaped_run()` in
`src/text/text_layout.rs`, and `left_overhang_unscaled()` in
`src/text/font_face.rs`.

`translate.rs` lets the app register a function UI text is translated with
(`set_text_translator`); every section of a job is passed through it, so the
app's labels are shown in its language wherever they are drawn.

`bidi.rs`: A job whose text contains Arabic or
Hebrew is broken into lines in logical order (words measured with the real
fonts) and each line's runs are put in visual order (a compact UAX #9:
strong types, numbers with their signs, neutrals, reordering by level) before
shaping. Text without right-to-left letters takes the unchanged path.

A space after a right-to-left letter whose tail hangs past its advance (reh,
zain, waw in tight display fonts) is widened by what the tail takes, so
"زر ابدأ" does not read as one word. Windows' own text layout draws such a
space just as tight; the font's space is kept, measured from the ink.

**Why:** epaint 0.37 shapes with harfrust but has no bidirectional layout: a
run that mixes Arabic with Latin letters or numbers is shaped in one
direction, so "حرارة CPU" or a wrapped Arabic sentence come out in the wrong
order. The app is Arabic first.

**Remove when** epaint lays out bidirectional text itself (it notes "once
RTL/bidi support is added" in `segment_into_runs`). To drop the patch: delete
`third_party/epaint` and its `[patch.crates-io]` line, then check the Arabic
UI and the `bidi` tests' cases by eye.

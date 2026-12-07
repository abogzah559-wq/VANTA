# UI design system

Every window, page and panel is built from two files:

- `src-egui/src/windows/theme.rs`: the tokens (colours, spacing, radii,
  type sizes) and the buttons.
- `src-egui/src/windows/ui_kit.rs`: every other control and layout piece.

No stock egui widget is shown as it comes. If a page needs something the
kit does not have, it is added to the kit, not drawn in the page.

## Tokens

`theme::tokens` is the one place sizes live.

- **Spacing** is on a 4 / 8 grid.
- **Corners** use one radius per kind of surface (control, card, window).
- **Type** uses a fixed scale; a page never sets a font size of its own.
- **Colour**: one accent colour, chosen by the user. `DialogColors` (`dc`
  in the code) carries the surface, text and state colours for the light or
  dark appearance; pages take colours from it and never hard-code one.
- **Motion**: every transition (hover, open, select) eases over
  150 to 220 ms. Nothing jumps.

The interface scale (85% to 130%) is applied to the whole window, so pages
work in logical points and never multiply by it.

## Controls: pick by the choice

| The choice | Control |
| --- | --- |
| On or off | `ui_kit::toggle` |
| One of two to four, all worth seeing | `ui_kit::segmented` |
| One of many | `ui_kit::combo` or `ui_kit::dropdown` (fixed width, long text ends in an ellipsis) |
| A percentage | `ui_kit::slider_pct` |
| A number in a range, or in steps | `ui_kit::slider_range`, `ui_kit::slider_steps` |
| A colour | `ui_kit::swatches` |
| A picture to choose | `ui_kit::picture_choice` |
| Text | `ui_kit::field` |
| An action | `theme::button(ui, dc, label, ButtonKind, enabled)` |

Buttons come in four kinds: primary (one per view), secondary, danger and
text. In a dialog's foot the primary button is on the trailing side.

## Layout

- A page starts with `ui_kit::page_header`, then groups
  (`ui_kit::group`) of rows (`ui_kit::row`). A row is a title, an optional
  one-line subtitle, and one control on the trailing side.
- `ui_kit::section_header` separates groups; `ui_kit::footnote` explains a
  group.
- An empty list or pane uses `ui_kit::empty_state`: a quiet drawn mark,
  what is missing and what to do.
- Problems use `ui_kit::notice` for a page or group and
  `ui_kit::row_problem` inside a row.
- Options that need VANTA running to keep working carry
  `ui_kit::needs_vanta_badge`.
- The scrolling area keeps a gutter for its scrollbar, so content does not
  move when the bar appears.

## Right to left

Arabic is laid out right to left by the kit: use `ui_kit::rtl`,
`row_layout` and `end_layout` instead of egui's own layouts, and "leading"
and "trailing" instead of left and right. `rtl_tests.rs` checks the order
of mixed Arabic, Latin and number runs.

## Words

Plain sentence case. A title says what the option is; the subtitle says
what it does in one sentence. Error messages say what happened and what to
do. Every string has its Arabic line in `src-egui/i18n/ar.txt`, written as
Arabic and not as a word-for-word translation.

## Behaviour

- A change applies and is saved at once. A control never changes a value
  just by being drawn.
- Anything significant can be undone, and the page says how.
- Every option does something real. An option that cannot work on this PC
  (Windows 10, an untested build, missing hardware) is hidden or says why
  it is disabled.

## Preview pictures

Pictures that show what an option does are drawn in code
(`preview_draw.rs`), so they are sharp at any scale and follow the accent
colour. Screenshots are not used.

## Seeing a page

Debug builds open a page at start with `TZT_RIG_OPEN=control:<page>`,
`settings:<page>`, `about`, `status`, `updates` or `history`.
`TZT_RIG_GALLERY=1` shows every component on one page.

# UI design system

Every window, page and panel is built from one toolkit, `crates/vanta-ui`:

- `src/tokens.rs`: the tokens (colours, spacing, radii, the type scale,
  the springs). What only VANTA's own windows need is in
  `apps/vanta/src/home/tokens.rs`.
- `src/widgets/`: every control, with its states, its keyboard and its name
  for assistive technology.

If a page needs something the toolkit does not have, it is added to the
toolkit, not drawn in the page. `cargo xtask ui-lint` fails on a colour, a
radius, a spacing or a font size written outside the tokens.

## Tokens

- **Colour**: a dark and a light value for each surface, line and text
  colour, one accent chosen by the user, and four status colours. Text on
  any of them keeps a contrast of at least 4.5:1.
- **Spacing** is on one scale (2, 4, 8, 12, 16, 20, 24, 32, 40, 56).
- **Corners** come from five radii, one per kind of surface.
- **Type** is a fixed scale (display, title, body, caption, micro) in the
  bundled fonts; Arabic gets a taller line.
- **Motion** is a small set of springs, run by the compositor. An animation
  that is interrupted keeps its speed, and Windows' "Animation effects"
  switch is followed.

Sizes are in DIPs; each window follows its monitor's scale, and the
interface size the user chose, by itself.

## Controls: pick by the choice

| The choice | Control |
| --- | --- |
| On or off | `Toggle` |
| One of two to five, all worth seeing | `Segmented` |
| One of many | `Select`, or `ComboBox` when it is searched |
| A number in a range | `Slider`; `RangeSlider` for a low and a high |
| A number in small steps | `Stepper` |
| A colour | `ColorSwatchRow`, `ColorPicker` |
| A shortcut | `HotkeyField` |
| Text | `TextField` |
| The order of a list | `OrderGroup` |
| An action | `Button`, `IconButton` |

A view has one primary button. What cannot be undone, or changes much at
once, is confirmed by a slide (`slide.rs`) or a hold, not by a second
question.

## Layout

- A page of the settings window is a `Frame` (`apps/vanta/src/home/page.rs`):
  its title and one line under it, then groups (`SettingGroup`) of rows
  (`SettingRow`). A row is a title, an optional line under it, and one
  control on the trailing side.
- A page about how something looks shows it live, in a `PreviewStage` above
  the groups.
- An empty list uses `EmptyState`: what is missing and what to do. A problem
  is a `Banner`, on the page or group it is about.
- What just happened is said in a toast, with Undo when it can be undone.

## Right to left

Arabic mirrors the whole tree: a page says "leading" and "trailing", never
left and right, and is laid out once for both. Pictures, and controls that
stand for a real place on the screen, are not mirrored.

## Words

Plain sentence case. A title says what the option is; the line under it says
what it does in one sentence. Error messages say what happened and what to
do. Every string is in `locales/en.ftl` and, under the same key, in
`locales/ar.ftl`, written as Arabic and not as a word-for-word translation,
with the terms in `locales/glossary.md`.

## Behaviour

- One home for each setting: it is edited in one place, and another page
  links to it.
- A change applies and is saved at once. A control never changes a value
  just by being drawn.
- Anything significant can be undone, and the page says how.
- Every option does something real. An option that cannot work on this PC
  (Windows 10, an untested build, missing hardware) is hidden or says why
  it is off.

## Preview pictures

Pictures that show what an option does are drawn in code, so they are sharp
at any scale and follow the accent colour. Screenshots are not used.

## Seeing the controls

A development build shows every control and token in the Gallery:

```powershell
cargo run -p vanta -- --gallery              # in English, dark
cargo run -p vanta -- --gallery --lang ar --light
```

The Gallery is also what the render tests draw
(`apps/vanta/tests/ui_render.rs`): each page is compared with its picture in
`apps/vanta/tests/golden/`, in both languages, light and dark.

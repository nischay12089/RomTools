# RomTools: Design System (MASTER)

> Generated 2026-12-19 by design_system.py, then reconciled with dealt direction D1 and the brief.
> Tokens: `theme.slint` (Slint `global Theme`, light + dark, desktop + touch). Full spec: `design/directions/D1.md`.
> The brief wins over this file; record further overrides here.

## Decision summary

- **Kind:** internal · **Surface mode:** operate
- **Dials:** variance 2/10 · motion 1/10 · density 7/10
- **Style:** Workbench Ledger (from dealt Accessible High Contrast s29): flat panes, 1px rules, data first, no effects
- **Scheme:** follow OS; desktop fallback dark (long log-reading sessions beside terminal/IDE); both themes shipped and measured
- **Palette:** Civic Navy (p09) identity, own status set; red accent dropped (red = error only)
- **Type:** IBM Plex Sans (UI) + JetBrains Mono (data, logs only)
- **Signature:** the extent bar (partition map that becomes the progress bar)
- **Icons:** Lucide, 1.5px stroke, 16px desktop / 20dp Android

### Overrides of the generator output (and why)

| Generator said | Now | Why |
|---|---|---|
| kind software, style Dark Terminal, typewriter + cursor blink | internal, no effects | It is an operated tool; effects banned for internal |
| JetBrains Mono for heading/body/mono | Plex Sans + JetBrains Mono | Mono everywhere is a tell; mono only for data |
| Ops Console palette, light = dark (both dark) | Measured light + dark sets in `theme.slint` | The "light" column was dark; real light theme required |
| Motion: hover lift, image zoom, shimmer, spring toggle | Color change 80ms, dialog fade 120/80ms, sheet 160ms, all 0 on reduced motion | Zero decorative motion for internal kind |
| Web rules (alt text, srcset, CSS) | Dropped | Native Slint app, no web |

## Contrast (measured, WCAG 2.x)

- All text roles and status colors >= 4.5:1 on bg, panel, sunken and selection, both themes (lowest: text-faint on dark selection 4.58).
- border-strong, segment, focus, running fills >= 3:1 against `bg` (lowest: segment on dark bg 3.04). The extent bar sits on `bg` only; unfilled parts are outline-only, never `segment` next to `running`.
- on-primary on primary: 12.1 (light) / 9.0 (dark). Focus ring on selection: 4.5 / 5.7.

## Non-negotiables (P0)

- Text >= 4.5:1; meaningful graphics, control borders and focus ring >= 3:1.
- Status never by color alone: icon + word.
- Visible 2px focus ring; full keyboard path (Tab, arrows, Enter, Space, Escape).
- Android touch targets >= 48dp (`Theme.touch`).
- Every press shows a state change within 100ms.
- Disabled features stay visible with a one-line reason and remain focusable.
- Destructive actions confirm in a dialog naming the object and its size.
- Custom controls get accessible-role / accessible-label in Slint.

## Pre-delivery checklist

- [ ] Both themes on real content (partition lists, logs, dialogs) match `theme.slint`
- [ ] Desktop 1280 and 1920 wide; Android 360 and 412dp: nothing overlaps or clips
- [ ] Every component has hover, focus, pressed, disabled(+reason), running, error, empty states
- [ ] Reduced motion collapses all durations to 0
- [ ] Copy uses feature-tree verbs and nouns; no placeholder residue

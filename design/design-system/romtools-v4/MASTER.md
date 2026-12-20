# RomTools Design System v4 (MASTER): Studio

> Base generated on 2026-12-20 by `design_system.py "developer desktop utility for unpacking and repacking Android firmware images" --scheme dark --density 5 --motion 6 --brand "#127A82"`. The decision summary was then overridden to match the D4 card (`design/directions/D4.md`).
> The law is `theme.slint` in this folder, a drop-in for `rust/gui/ui/theme.slint`. The look is shown in `preview.html`.

## Decision summary (overridden)

- **Kind:** internal. The app opens straight into the working view. The generator said "software / persuade" and that was overridden.
- **Dials:** variance 5, motion 6, density 5. The density and motion values come from the taste profile.
- **Style:** calm desktop studio. It has a quiet sidebar, roomy content, and one soft raised card for the detail pane. The generated style was "Dark Terminal" and was dropped (it brings typewriter effects, a blinking cursor and mono everywhere).
- **Scheme:** dark first (warm graphite), light shipped. Follow the OS; with no OS signal, use dark.
- **Palette:** generated from the brand `#127A82`. The accent was kept, tuned to `#0F7178` light and `#62B8BF` dark. The teal-tinted neutrals and the rose `accent` were replaced by warm graphite and near-neutral whites.
- **Type:** Newsreader (serif, titles only) + Hanken Grotesk (UI) + Geist Mono (sizes, log). The generated Geist-only set was replaced; the generator flagged it as high overuse risk.

## Color tokens

| token | dark | light | role |
|---|---|---|---|
| bg | `#1F1E1C` | `#FFFFFF` | work area |
| panel | `#191817` | `#F6F6F4` | sidebar, status bar |
| sunken | `#151413` | `#F0F0ED` | log, inputs |
| surface | `#262523` | `#FFFFFF` | detail card, menus, dialogs |
| hover | `#292825` | `#F2F2EF` | hover fill |
| selection | `#302E2B` | `#EBEBE7` | selected row or nav item (neutral) |
| text / muted / faint | `#ECE9E4` / `#B5B0A8` / `#9E9991` | `#1C1B19` / `#57544F` / `#65615C` | ink |
| border / border-strong | `#302E2B` / `#7A756D` | `#E4E3DF` / `#8A867F` | hairline / input outline |
| primary / hover / on-primary | `#62B8BF` / `#80C9CF` / `#0E1414` | `#0F7178` / `#0B5C62` / `#FFFFFF` | the one accent |
| running / success / warning / error | `#72C2C8` / `#7CCB8A` / `#E3B458` / `#F2877E` | `#0F6E75` / `#1A7339` / `#875800` / `#B3261E` | status text, always with an icon and a word |

**Accent discipline.** The accent appears in three places only:
1. the primary button
2. the focus ring (2px, with a 2px gap)
3. the progress line and the running verb

Selection, hover and the active nav item are neutral.

**Contrast (WCAG 2.x, measured with colorlib).** Pairs were measured on bg, panel, sunken, surface, selection and hover.

| Check | Dark | Light |
|---|---|---|
| Every text token, minimum across those surfaces | 4.78:1 | 4.71:1 |
| Label on primary | 8.1:1 | 5.75:1 |
| Label on primary hover | 9.9:1 | 7.7:1 |
| border-strong | 3.35:1 | 3.17:1 |
| Progress on track | 5.5:1 | 4.5:1 |
| Focus ring on bg | 6.7:1 | 5.3:1 |

## Type

| Use | Font | Size desktop / touch | Weight |
|---|---|---|---|
| Page title (Files, Tools, Settings) | Newsreader 16pt | 28 / 26 | 500, -0.01em |
| Selected file name in the detail card | Newsreader 16pt | 19-22 / 20 | 500 |
| Empty states, first run | Newsreader 16pt | 34 / 30 | 400 |
| UI, rows, buttons | Hanken Grotesk | 14 / 16 body, 13 labels | 400 / 500 / 600 |
| Sizes column, log | Geist Mono | 12 / 13 | 400 |

- **Where the serif goes.** The serif is never used on rows, buttons, data or anything under 19px.
- **Sizes are set in mono.** Slint cannot switch on `tnum`, so the size column uses mono and does not jitter.
- **Bundled files** (static TTF, OFL):

| Family | Files | Slint family name |
|---|---|---|
| Newsreader | `Newsreader16pt-Regular.ttf`, `Newsreader16pt-Medium.ttf` | "Newsreader 16pt" (name ID 16, verified) |
| Hanken Grotesk | `HankenGrotesk-Regular/Medium/SemiBold.ttf` | "Hanken Grotesk" |
| Geist Mono | `GeistMono-Regular.ttf` (vercel/geist-font release zip) | "Geist Mono" |

## Space, radius, elevation

- **Space:** 2 / 4 / 8 / 12 / 16 / 24 / 32 / 48.
- **Row height:** 38 desktop, 60dp touch.
- **Widths:**
  - sidebar 252
  - detail card 360-384 (inset 14px from the window edges)
  - file list at most 880
- **Radius:**
  - 6 for rows, nav items and text buttons
  - 9 for buttons and menu items
  - 12 for the detail card and menus
  - 16 for dialogs and sheets
- **Elevation:** one raised level only, the `surface` card with a 1px `border` and a 1px soft shadow. Popovers (menus) add a soft blurred shadow, `0 12px 32px shadow`. Nothing is nested inside a card except a popover, which floats.

## Motion (dial 6: smooth, short, purposeful)

The house curve is `cubic-bezier(0.2, 0, 0, 1)` (ease-out, decelerate) for everything that enters. Exits use `cubic-bezier(0.3, 0, 0.8, 0.15)`. In Slint, set it per animation: `animate opacity { duration: Theme.t-in; easing: cubic-bezier(0.2, 0, 0, 1); }`.

| Moment | Token | What moves |
|---|---|---|
| Hover on rows, nav, text buttons | t-hover 120ms | background colour only |
| Press | t-press 90ms | button scale 0.98, colour |
| Selecting a file | t-in 180ms | the detail card content cross-fades and rises `rise` 6px; the row tint fades in |
| More actions open / close | t-in 180ms / t-out 120ms | popover opacity, plus a 4px drop and scale from 0.98, anchored top-left |
| Page switch (Files, Tools, Settings) | t-page 220ms | content cross-fade + 6px rise; the sidebar never moves |
| Progress | t-progress 400ms | width glides between updates, never jumps; the running verb colour fades |
| Status bar appear / done | t-sheet 260ms | slides up 8px + fade; on done, the line fades out and the success text fades in |
| Sheets and dialogs (Android, dialogs) | t-sheet 260ms | sheet slides up; the scrim fades |

- **Reduced motion.** With `reduce-motion`, every duration is 0 and `rise` is 0. Only colour state remains, and it changes instantly.
- **Never:** staggered list entrances, bounce, parallax, shimmer loaders or infinite loops. The one exception is an indeterminate progress line, which sweeps at most once every 1.6s.

## Non-negotiables (P0, kept from the generator)

- Text contrast: at least 4.5:1. Non-text (focus, input borders, meaningful icons): at least 3:1.
- Icon-only buttons have accessible labels.
- Visible focus on every control.
- Everything works by keyboard.
- Touch targets are at least 48dp.
- Every press gives feedback within 100ms.
- No dark patterns.

## Avoid

- Violet or blue gradients, glass, glow halos, gradient text, emoji icons.
- Mono on names.
- Coloured side bars on rows.
- An accent-tinted selection.
- Cream or beige light grounds.
- Navy or slate dark grounds.
- Terracotta or orange.
- Any Anthropic or Claude marks, names or proprietary fonts.

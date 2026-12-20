# romtools-v2: Design System (MASTER)

> Generated 2026-12-20 by `design_system.py --brand #A2401F --density 5`, then reconciled by the art director.
> The generator read "workspace" as a coworking business (kind place, persuade). That was overridden below.
> `theme.slint` in this folder is the law; this file is the prose. Card: `design/directions/D2.md`.

## Decision summary

- **Kind:** internal · **Surface mode:** operate · **Dials:** variance 4 · motion 2 · density 5
- **Style:** Calm Workspace (s28): quiet chrome that disappears behind the user's files
- **Scheme:** follow OS; fallback **light** (paper). Both themes shipped, both measured AA.
- **Palette:** Paper & Kiln, derived from dealt Terracotta Hearth (p05); one accent only
- **Type:** Figtree (UI, all text) + Fira Code (sizes, hashes, log only, 11-12px)

## What matters for this product

- Pick a file, see in plain words what it is, press one obvious button.
- Long jobs: honest progress (stage in words + bytes), Cancel always in the same place.
- Every feature reachable, but advanced choices sit behind "More options" / "Details", not on the surface.

## Color tokens

| token (Slint) | light | dark | use |
|---|---|---|---|
| bg | `#FBF7F1` | `#1C1A18` | main area |
| panel | `#F3EDE4` | `#24211E` | sidebar, action bar |
| sunken | `#F0E9DF` | `#161412` | log, inputs |
| selection | `#F4E2D6` | `#3A2B23` | selected row (+ 600 weight + 3px primary marker) |
| text | `#1F1A16` | `#EEE8E0` | ink |
| text-muted | `#5F564E` | `#B5ACA2` | secondary |
| text-faint | `#6B6056` | `#A69C92` | sizes, timestamps, disabled |
| border | `#E6DED3` | `#34302B` | rare dividers (decorative) |
| border-strong | `#8A7E72` | `#7A7066` | input outlines |
| primary / focus | `#A2401F` | `#E8946C` | the one filled button, selection marker, focus ring |
| primary-hover | `#8A3418` | `#F0A988` | |
| on-primary | `#FFFFFF` | `#1C1A18` | |
| track | `#E3D9CC` | `#3A3530` | progress channel |
| running | `#1F1A16` | `#EEE8E0` | progress fill (ink) |
| success | `#2E6B3A` | `#82C690` | |
| warning | `#875700` | `#E2B24E` | |
| error | `#A3203F` | `#F28B9C` | text/outline only, never a fill |

Contrast (measured, WCAG 2.x): text >= 13.7, muted >= 5.7, faint >= 4.86, status >= 4.9 on every surface incl. selection;
on-primary 6.4 / 7.3; primary-hover 8.1 / 8.9; border-strong >= 3.3; running vs track 12.4 / 10.0.
Error vs primary is only 1.2:1, so they are separated by shape: primary is always a fill, error is always text or outline with an icon and a word, and error never touches the progress bar.

## Typography

- **Figtree** (SIL OFL 1.1, static TTFs: github.com/erikdkennedy/figtree) 400/500/600/700. Skill type data rows t10/t20.
- **Fira Code** (SIL OFL 1.1) 400 only. Sizes in list columns, SHA/hashes in Details, log lines.
- Scale (desktop / touch): caption 12/13 · label 13/14 · body 14/16 · title 16/18 · view 22/24 (700) · mono 11/12 · mono-data 12/13.
- Sentence case everywhere. No caps labels, no letter-spacing, nothing under 400.

## Space, radius, elevation

- Spacing 2 4 8 12 16 24 32 48. Rows 36px desktop / 56dp touch. Controls 34 / 48.
- Radius 4 (badges, inputs, bar) · 8 (buttons, row highlight) · 12 (dialogs, sheets).
- No borders between list rows: 36px rhythm + group headings carry the structure. One shadow, dialogs only: 0 8px 24px rgb(0 0 0 / .14).

## Motion

- State changes only: press 90ms, dialog in 140 / out 90ms, Android sheet 180ms. No hover lift, no shimmer, no spinners.
- Reduced motion: all 0ms.

## Files

- `theme.slint`: `export global Theme` (drop-in for `design/design-system/romtools/theme.slint`, D1 names kept).
- `preview.html`: static preview of the desktop workspace screen (web fonts in preview only).

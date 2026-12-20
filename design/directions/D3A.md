# Direction D3A: Signal

- **Kind:** internal (opens straight into the working view; no hero, no marketing chrome)
- **Concept:** a precise instrument. Neutral white face, graphite ink, hairline rules, and one international-orange signal that means "this is the next step" or "this is running".
- **Mood:** crisp, exact, calm. It reads like a good measuring tool: quiet until it has something to tell you.
- **Tokens:** `design/design-system/romtools-v3/theme-A.slint` (law, drop-in for `rust/gui/ui/theme.slint`) · look `romtools-v3/A.html`.
- **Layout:** fixed by `design/simplify.md`; strings from `design/copy.md`. This card only sets the look.

## Why it is not D1 or D2

| | D1 Workbench Ledger (rejected) | D2 Paper & Kiln (rejected) | D3A Signal |
|---|---|---|---|
| Ground | dark navy/slate | warm cream paper `#FBF7F1` | neutral white `#FFFFFF` / neutral graphite `#131313` (no blue, no warm cast) |
| Accent | pale blue | brick terracotta, white label | international orange `#FF4F00`, **black** label, used in 3 places only |
| Type | IBM Plex Sans + JetBrains Mono everywhere | Figtree + Fira Code | **Archivo** (grotesk with an engineered, slightly condensed rhythm) + Red Hat Mono for the log only |
| Structure | bordered boxes and badges | soft tints, no lines, left marker bars | 1px hairline rules between rows, tabular figures, no side bars |

## Reconciliation with the deal

Dealt (`deal.py --kind internal`, 3 cards, light): s12 Swiss Data / p02 Ledger Green / Sora + Manrope; **s19 Corporate Trust / p10 Graphite Pro / Public Sans**; s29 Accessible High Contrast / p27 Enterprise Teal / Instrument Sans + IBM Plex Mono. Card 2 is the base because its white plus graphite ground is the instrument face the user picked.

| Dealt | Kept / changed | Why |
|---|---|---|
| p10 ground `#FFFFFF`, ink `#18181B` | **Kept**, ink tuned to `#141518` | Neutral, exact, nothing like cream or navy |
| p10 accent `#2563EB` | **Replaced** with international orange `#FF4F00` | That blue is the stock framework default, an AI-slop tell. Orange is the colour of instrument signals and test gear, and it is not violet or blue |
| s19 solid + outline button pair | **Changed** to one solid primary + text buttons | simplify.md rule 1: one obvious next step |
| Public Sans | **Swapped** for Archivo | Public Sans is close to the neutral grotesks the user already rejected. Archivo (OFL, static TTFs) is tighter and more technical, with clear `1 l I` and tabular figures |
| Source Code Pro | **Swapped** for Red Hat Mono, log only | Mono only for data, never on names |
| s12 Swiss Data | **Borrowed** strict alignment and tabular numerals | Sizes right-aligned in tabular figures, no mono needed |
| Orange vs D2 terracotta | **Checked** | D2 used muted brick with a white label on cream. D3A uses a saturated orange with a black label on cool white and keeps it to 3 places. The user rejected the warm-paper system as a whole, not orange as a hue. |

## Signal discipline (the one rule that makes it work)
Orange appears in exactly three places:
1. The **primary button** fill (one per screen, black 600 label).
2. The **progress line** (3px desktop / 4dp touch) at the top edge of the status bar.
3. The **active nav dot** (6px) and the faint orange tint on the selected row and nav item (`selection`).

Everything else is ink, grey or hairline. Errors are crimson text plus an icon plus a word, never a fill, so they never read as the signal.

## Theme choice
Follow the OS. With no OS signal, fall back to **light**. Light is the instrument face the user chose. Dark is the same instrument at night: neutral graphite `#131313` / `#1A1A1A`, no navy, the same orange (`#FF5A14`), with a black label. Settings › Appearance has a manual toggle.

## Contrast (measured, WCAG 2.x)
- Light: every text token (text, muted, faint, running, success, warning, error) is **≥ 4.98:1** on bg, panel, sunken and selection. Black on orange is 6.37 (6.37 on the button, 5.24 on hover). Input outline 3.1 to 3.4. Orange as a non-text mark is 3.3 on white.
- Dark: every text token is **≥ 5.02:1** on all four surfaces. Black on orange is 6.72 (8.0 on hover). Orange on bg is 5.95. Input outline 3.6 to 3.9.
- Focus: 2px ink ring with a 2px offset (15.6:1 light, 12.9:1 dark), never orange. This keeps it visible on the orange button.

## Components
- **Primary button:** `primary` fill, black 600 label, 6px radius, 34px desktop (40px full-width in the detail pane) / 48dp touch. Hover `primary-hover`. One per context.
- **Text button:** no fill, no border. Ink 500 for the next-best action ("Show in folder", "Stop job"), `text-muted` for quieter ones. Hover fill `sunken`.
- **File row:** 36px / 64dp (two lines on phone: name, then type + size), 1px `border` hairline below. Hover `panel`. Selected rows get the `selection` tint and 600 weight, with no side bar. Sizes are right-aligned in tabular figures.
- **Section heading:** 13px 600 ink name + faint "· 5 files", hairline underneath. No caps, no eyebrow.
- **Detail pane:** `panel`, 340px. It shows the name (16/600), the long type (muted), facts "4 GB · in Input", quiet links "Show full path · Show file info", the primary button, then "More actions ▾ · Show in folder".
- **More actions menu:** `bg` card, 10px radius, soft shadow, 34px items with descriptions as tooltips. Last item: hairline, then "Not available on Windows (3) ›" (focusable, with an accessible label).
- **Status bar:** `panel`, 44px, appears after the first job. While running, the orange progress line sits on its top edge. The text reads "**Extracting vendor** · 1.2 of 4 GB · 96 MB/s · 2 min left" (verb in `running`), with Show log and Stop job. When done, a green check and "Done in 13 s", then "vendor_bin.img.zst saved to Output (50 MB)" and Show in folder.
- **Phone:** the app bar title is the project switcher (Project / miui_alioth ▾), with + and ⋯ icon buttons at 48dp. Rows are two lines. The status strip sits above the bottom bar. The bottom bar is Files · Tools · Settings, and the active item gets a `selection` pill.
- **Icons:** Lucide at a 1.75 stroke, 18px desktop / 22dp touch, in the text colour. No emoji.
- **Motion:** state changes only, 70 to 160ms. Everything goes to 0 with reduce-motion.

## Fonts to bundle (SIL OFL 1.1)
- Archivo 400 / 500 / 600 / 700 static TTF (github.com/Omnibus-Type/Archivo)
- Red Hat Mono 400 static TTF (github.com/RedHatOfficial/RedHatFont)

## Tells check (`uiux-direction/references/tells.md`)
The card is clean on all of these: no gradients, glass or glow; no coloured side bars on cards; mono only in the log; no emoji icons; no eyebrows or section numbers; one containment level (the menu is the only card); the dark theme is chosen by the OS, not because the product is "tech"; no default kit look (own radius, type, colour and density).

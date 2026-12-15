# Settings design (iOS first, web next)

The design for the native-style Settings rework and the Supporter unlock. The boards live on the
design canvas (https://claude.ai/artifact/1MGcSNnpoSG3hDs1jxJpC4, page "Settings system"); this
file is the part code needs. Status: built on iOS (`SettingsKit.swift` is the schema and its one
renderer, `SettingsView.swift` the panes, docs/dev/ios-app.md "Supporter") and on the web
(`web/settings.js` is the map and its one renderer; `index.js` binds each control by its id and
owns the pane on screen and its URL; styles.css "Settings surface").

## One schema, two renderers

Every pane is data: a list of sections, each with an optional header and footer and a list of
typed rows. SwiftUI and the web each have ONE renderer for these; a pane never lays out rows by
hand. Adding a setting is one entry per platform, and the platforms stay in step because the
entries match.

```
Pane     { id, title, back?, sections: [Section] }
Section  { header?, footer?, rows: [Row] }
Row      = nav      { label, value?, tile?, image?, badge?, locked?, to }
         | toggle   { label, binding, badge?, disabled?, locked? }
         | segmented{ label, options: [label], binding }          // 2-4 short options
         | menu     { label, options: [{label, locked?}], binding } // 5+, or long names
         | check    { label, sub?, swatch?, selected, locked? }     // one of a list, with descriptions
         | file     { label, value }                               // menu: Choose File…, Remove
         | button   { label, role: normal | destructive }
         | info     { label, value, keycap? }
         | banner | themeGallery | colorWells                      // the three one-offs
```

`locked` rows render the Supporter lock and open the Supporter sheet on that item's card instead
of acting. A row's visibility (`when`) is part of its entry, e.g. Joystick behavior only while
Direction is Joystick.

## Rules

- Words: no footers or hints in panes. A name explains itself ("Reproduce motion blur", "Separate
  light-mode theme", "DS beta", "Where you left off"); empty file slots read "None". A setting
  that only applies on the next game load says so in a brief notice when changed mid-game, and
  reassurance ("Games and saves are kept") belongs in the confirmation dialog, not under the row.
- A check row always reserves its trailing slot (check, lock or empty) so swatches and values line
  up down the list.
- Choices: 2-4 short options → segmented; 5+ or long names → menu showing the value; options that
  need a description → check list.
- Paid things are shown in place, locked: the lock takes the place of the switch or the arrow. Never hidden, never a banner inside a pane. The only
  upsell surfaces are the banner at the top of Settings and the locked item itself.
- Free baseline: Night theme and the Night Flyer icon. Save webhook is
  Supporter too, a locked row in General. DS beta is free and never sold: the first time a
  non-Supporter turns it on it goes on, and an alert says what it is and offers the Supporter
  sheet. The Nintendo DS row appears only once DS beta is on. No light theme or appearance matching for
  free users.
- Switches and checks use the theme accent. Icon tiles have fixed hues on every theme.
- Navigation: Settings has a large title and Close; panes an inline title and Back. From 700 pt
  wide (iPad, web desktop) it is a sidebar plus detail; on an iPad Settings opens as a large card
  (iOS 18+), so the sidebar shows. The sidebar's selected row is the raised neutral with a light
  accent wash, never the solid accent (the label must keep its contrast). A deep link selects its
  sidebar pane and pushes a sub-pane over it.
- Controller: a 2 pt accent ring on the focused row; A acts, B goes back. Only the pane on screen
  is in reach; opening a pane focuses its first row, and B returns to the row that opened it (beside
  the sidebar, to the pane's sidebar row first). The Supporter sheet starts on the buy button (Done
  once bought), and left/right page its cards.
- Destructive actions ask first, not arm-then-tap: the system confirmation on iOS (action sheet /
  dialog), the app's own two-button dialog on the web (`askConfirm`; the web opens no native
  `alert()` or `confirm()`), red answer, focus on Cancel.
- A row that only matters for one choice appears with it; a row whose dependency is directly above
  it stays visible but disabled.
- One warning badge: "Highly experimental" (amber) on General › DS beta, "Experimental" on the
  Nintendo DS row. Nothing else carries a badge. Being a Supporter shows as a crown on the bat, not
  a pill: the banner, the sheet, the Supporter app icon, and the link cable's transfer scene (yours,
  and your friend's when their hello says they support).

## Decided (2026-11-19)

- No grandfathering: paid extras lock on the update (one user today).
- The web is fully free: no locks, no banner, and no Support link until it has a destination.
- Holiday icons default off.
- Prices $2.99 / $4.99 / $9.99, all three non-consumable and unlocking the same thing, $4.99
  preselected.
- The banner shows the crowned bat to everyone ("Support dingbat", or "dingbat · Supporter since").
- Theme previews in the gallery are the app in miniature with a d-pad and A/B.
- App icons: the Supporter icon is the Night Flyer with the crown (light and dark); a standout
  supporter icon was tried and dropped.
- The sheet names no counts ("Themes", not "12 themes").

## The web

Same schema, map and words; the renderer takes a platform and swaps the skin, not the structure:

- Density: 44 px rows, 15 px body, 12.5 px footers, 12 px radius groups with a hairline border,
  sentence-case section headers, 24 px icon tiles.
- Desktop: a dialog (about 940 × 640) with a sidebar of sections; Esc closes; each pane has a URL
  (`#settings/audio`) so Back and links work.
- Phone browsers: one pane at a time under a plain page header ("‹ Settings"), no glass buttons.
- Real controls: `<button>`, `<select>` for menus, `role="switch"` checkboxes, radio groups for
  segmented; hover states and `:focus-visible` rings; the controller ring stays for gamepads.
- Tokens: the same roles, mapped onto the web's existing `:root[data-theme]` custom properties.

What the web has that the map does not, and where it sits:

- Controls › Keyboard is the web's from the start: Preset, the game keys (press a row, then its
  key) and the shortcuts, with Fullscreen and Zoom. It shows where there is a keyboard.
- General › Advanced: Force Update and Show Diagnostic Log, as button rows after DS beta.
  The log opens beside the stage or under it (a phone held upright: between the picture and the
  touch controls), never over the game; the row reads Hide Diagnostic Log while it is open.
- General › About: Version (a press copies the build), Privacy ›, Acknowledgements as a link, and Source.
  `web/privacy.md` is the policy's one text, drawn as a pane here and in the app;
  `dingbat.gg/privacy` opens the web on it (`#settings/privacy`).
- Nintendo DS: a last section, Console (the firmware's name, birthday, language and color, with
  Edit); what draws the 3D is a footer under 3D graphics, only when there is something to say.
- Google Drive signed out is one row, Sign in with Google.

What the web leaves out: the Supporter banner and every lock, App Icon, the light-mode theme
rows, Haptic feedback and Picture held upright. Play in Silent Mode shows on iOS browsers only.

## Map

| Pane | Sections → rows |
|---|---|
| Settings | Supporter banner · Display & Appearance, Controls, Audio · Play, Game Boy, Game Boy Advance, Nintendo DS (once DS beta is on) · Google Drive, General · version |
| Display & Appearance | Theme: gallery, (Supporter: Separate light-mode theme, Light-mode theme), App Icon · Game screen: Color correction, Filter (menu; hq4x/xBR locked), Integer scaling, Reproduce motion blur, Ambient glow, (Duo: Picture held upright) |
| Controls | Touch: Large controls, Direction (seg), Joystick behavior (seg, when Joystick), Buttons in landscape (seg, phone), Hide with a controller · Feedback: Rumble, Haptic feedback, Show inputs on screen · Controller and keyboard: Controller buttons ›, Keyboard › (while connected) |
| Controller buttons | info rows with keycaps: game buttons, while playing, in menus |
| Audio | Playback: Pitch-correct fast-forward, Play in Silent Mode · GBA sound: Interpolation, Analog filter, Enhanced music synthesis · Channels › |
| Channels | Tone: Square 1, Square 2, Wave, Noise · GBA samples: Sample A, Sample B · Turn All Channels On |
| Play | Opening a game: Where you left off / From the game's save (check) · Rewind, Run-ahead (seg Off 1 2 3) |
| Game Boy | Palette: Default / App theme / Custom (check with swatches; Custom locked) + color wells when Custom · Super Game Boy: mode, Show border · Boot ROM: file |
| Game Boy Advance | BIOS: file, Play BIOS intro · BIOS calls: Built-in / Your BIOS / Your BIOS for startup only (check) |
| Nintendo DS | Screens: Layout (menu), Bottom screen first, Gap (menu), Turn (menu), Hide the top bar (phone) · 3D: Resolution (seg), Drawn by (menu) · BIOS and firmware: three files |
| Google Drive | account (email, last sync), Sync Now · Sign Out, Sign Out Everywhere (destructive) |
| General | Advanced: Save webhook › (Supporter), DS beta (Highly experimental) · About: Version, Privacy ›, Acknowledgements › · Reset All Settings (destructive) |

## Tokens

Rows name roles, never colors. Each theme supplies: `bg, group, separator, pressed, label,
secondary, value, chevron, accent, accentInk, trackOn, trackOff, destructive, segTrack, segOn,
glass, glassEdge, lockGlyph, badgeBg`. iOS: fields on `Palette` (Theme.swift); web: `--settings-*`
custom properties per `:root[data-theme]`.

| Measure | Value |
|---|---|
| Row min height | 52 (grows with Dynamic Type) |
| Row padding | 16 each side |
| Group radius | 26 |
| Page margin | 16 |
| Icon tile | 30, radius 8, white glyph |
| Separator inset | 16, or 60 past a tile/image |
| Header→group, group→footer | 7 |
| Between sections | 26 (22 without a header) |
| Switch | 51 × 31 |
| Segmented | 34 high, capsule |
| Touch target | ≥ 44 |

Type: Large title 34 bold, Headline 17 semibold, Body 17, Subhead 15, Footnote 13, Caption 12;
the system font (Dynamic Type styles on iOS, `system-ui` on the web).

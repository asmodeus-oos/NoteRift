# Renote icon set

**Concept:** a folded note/page on a dark rounded square — simple enough to read
at 16px, distinctive enough to hold up as a dock/app icon. One accent color
(the folded corner) carries the brand; everything else is flat, no gradients.

**Palette**
| Role            | Hex       |
|-----------------|-----------|
| Badge (background) | `#15161A` |
| Page (paper)        | `#F7F3EA` |
| Folded corner (accent) | `#F28C38` |
| Text lines (detail icon only) | `#D9D2C2` |

## Files

- `renote-icon.svg` — full-detail master, square, 256×256 viewBox. Use this
  for anything rendered 64px or larger (app icon, dock, store/about listing).
- `renote-icon-small.svg` — same mark without the inner text lines, which
  turn to mush below ~48px. Use this for titlebar/taskbar-size raster exports.
- `renote-symbolic.svg` — single-color outline version (`stroke="currentColor"`,
  transparent background), 24×24 viewBox, in the same linear style as the
  Solar icons you're already using in Click. This is what GNOME/Ubuntu call a
  "symbolic" icon — it's meant for header bars and system UI that tint icons
  to match the current theme (light/dark, accent color), not for the dock.
- `png/renote-{16,20,24,32,48,64,128,256,512}.png` — pre-rendered raster set
  (freedesktop hicolor + Windows standard sizes), generated from the tw
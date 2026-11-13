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
  (freedesktop hicolor + Windows standard sizes), generated from the two SVGs
  above with `rsvg-convert`.
- `renote.ico` — multi-resolution Windows icon (16/24/32/48/256) bundled from
  the PNGs above, ready to embed.

## Windows (titlebar + taskbar + .exe icon)

1. **Exe/taskbar icon at build time** — point `winres` at `renote.ico` in
   `build.rs`:
   ```rust
   // build.rs
   fn main() {
       #[cfg(windows)]
       {
           let mut res = winres::WindowsResource::new();
           res.set_icon("assets/renote.ico");
           res.compile().unwrap();
       }
   }
   ```
   This is what shows in the taskbar, Alt-Tab, and File Explorer.

2. **Runtime window icon** (titlebar, if you're setting it via `winit` rather
   than relying on the exe resource) — decode a PNG into RGBA and hand it to
   `winit`:
   ```rust
   let img = image::open("assets/renote-32.png")?.into_rgba8();
   let (w, h) = img.dimensions();
   let icon = winit::window::Icon::from_rgba(img.into_raw(), w, h)?;
   window.set_window_icon(Some(icon));
   ```

## Ubuntu / Linux

Two separate things need the icon, and they're wired differently:

1. **Dock / app launcher icon** — on Wayland (the Ubuntu default), this is
   *not* set by an in-app API call. GNOME looks up the icon via your app's
   `.desktop` file, matched by app-id/`WM_CLASS`. Install the icon into the
   standard theme path and reference it by name:
   ```
   /usr/share/icons/hicolor/256x256/apps/renote.png   (and the other sizes)
   /usr/share/applications/renote.desktop:
       Icon=renote
       StartupWMClass=renote   # must match the app-id your window sets
   ```
   Pick the biggest size you ship (`512` or `256`) for the hicolor install —
   GNOME downsamples for the dock itself.

2. **In-window titlebar icon** — only relevant if you're on X11 or using a
   GTK-based window (client-side decorations on GNOME Wayland generally don't
   show a per-window icon at all, so don't spend time chasing this on stock
   Ubuntu). If you do want it: `winit`'s `set_window_icon` works on X11 the
   same way as the Windows snippet above; with `gtk-rs` it's
   `window.set_icon_from_file("assets/renote-32.png")`.

3. **Header-bar / in-app button icon** — this is where `renote-symbolic.svg`
   belongs (e.g. a "new note" or "toggle sidebar" button next to the title).
   Either load it directly by path in your UI code, or install it as
   `/usr/share/icons/hicolor/scalable/apps/renote-symbolic.svg` so GTK's icon
   theme lookup (`Gtk::IconTheme::lookup_icon("renote-symbolic", ...)`) finds
   it and recolors it to match the theme automatically.

## Regenerating at other sizes

```bash
rsvg-convert -w 44 -h 44 renote-icon-small.svg -o renote-44.png
```
Swap in `renote-icon.svg` for anything 64px+.

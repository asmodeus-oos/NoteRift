# NoteRift — technical and UX audit

Scope: every source file in the workspace (`core/src/*.rs`, `app/src/*.rs`, `app/build.rs`, `installer/*`), 2026-11-13.
Baseline: `cargo test --workspace` → 30 passed / 0 failed. `noterift` (the Win32 layer) has no tests.

## 0. What this is

| | |
|---|---|
| Language | Rust 2021, one cargo workspace |
| Crates | `nrcore` 1.0.0 (model: `Doc`, piece table, Markdown, PDF, TTF, theme) and `noterift` 1.0.2 (Win32 shell) |
| UI toolkit | No framework. Raw Win32 + Direct2D/DirectWrite + DirectComposition + Direct3D 11 |
| Rendering | `WS_EX_NOREDIRECTIONBITMAP` popup window, DComp premultiplied swapchain, custom titlebar/tabs/toolbar/status |
| Text engine | Per-paragraph piece table, DirectWrite `IDWriteTextLayout` per paragraph, custom selection hit-testing |
| Undo | Whole-`Doc` snapshots with 200-entry cap (`app/src/app.rs:860`) |
| Export | CommonMark writer (`core/src/md.rs`), hand-rolled PDF writer with TrueType embedding/subsetting (`core/src/pdf.rs`, `ttf.rs`) |
| Storage | One JSON file per note in `%USERPROFILE%\Documents\NoteRift`, `FILE_EXT = "noterift"`, legacy `.micanote` migrated on first run |
| Installer | WiX 3 MSI (`installer/NoteRift.wxs`), per-machine, Start-menu shortcut |
| Dependencies | `serde`/`serde_json` 1, `windows` 0.58, `embed-resource` 3.0.12 — all current, no known advisories |

The architecture is reasonable: the model crate is UI-free and tested, the app layer is a single-threaded immediate-mode-ish shell over the model. The main structural weakness is that `app/src/app.rs` (2467 lines) and `app/src/popups.rs` (1345 lines) mix state, commands, layout and painting, and the app layer is untested.

---

## 1. Bugs

Sorted by severity. Each item lists location, root cause and the fix applied/needed.

### B1 — Undo history duplicates the whole document, unbounded by size (High)
`app/src/app.rs:860-872` pushes `(t.doc.clone(), t.sel)` on every non-coalesced edit and trims only by **count** (`> 200`). A `Doc` clone deep-copies every `Para`'s piece table including the immutable `orig` buffer, so a 10 MB note with 200 snapshots pins ~2 GB. Because `orig` retains deleted text, snapshot size grows monotonically with editing even if the document shrinks.
**Fix:** size-aware budget — track the estimated bytes of each snapshot and evict oldest until under a fixed cap (keep ≥1 snapshot).

### B2 — `clipboard_get` reads past the end of the global block (High)
`app/src/win.rs:684-703`. The scan is `while len < 8_000_000 && *p.add(len) != 0` with no `GlobalSize` bound. A clipboard owner can publish a `CF_UNICODETEXT` handle whose allocation is smaller than the first NUL, or omit the terminator entirely; the loop then reads up to 16 MB past the block — an access violation with no handler (`panic = "abort"` in release).
**Fix:** bound the scan with `GlobalSize(hg) / 2` and stop at the allocation end.

### B3 — Find re-scans the document on every keystroke after the find bar is closed (High)
`app/src/app.rs:1061` (`refresh_find`) only requires a non-empty query. Edit paths (`insert_text` at 1470, backspace, delete, paste, undo) call it unconditionally; the query survives closing the bar, so typing in a 5 MB document performs a full `plain_text()` allocation + scan per keystroke for an invisible search.
**Fix:** return early when `!find.open`; recompute when `Ctrl+F` opens the bar (it currently sets `open = true` without refreshing).

### B4 — `Ctrl+C` with no selection silently copies the entire note (High)
`app/src/app.rs:1140-1152`. `copy_plain` falls back to `doc.plain_text()` when the selection is collapsed. User intent for a bare `Ctrl+C` is "copy nothing" (or the current line); instead the clipboard receives a multi-megabyte note, and the status toast claims success.
**Fix:** copy the current paragraph only (classic line-copy), and refuse with a toast when the paragraph is empty.

### B5 — Notes 13+ are unreachable; there is no Open command (High)
`app/src/app.rs:507` loads `entries.into_iter().take(12)`. Any note beyond the 12 newest is invisible in the UI, and no `Ctrl+O`, menu item, or file-open path exists (`app/src/app.rs:2199` key map has no `0x4F`). Combined with save-as writing into the same folder, the 13th note is effectively lost.
**Fix:** raise the cap to 200, add `Ctrl+O` backed by `GetOpenFileNameW`, and de-duplicate against already-open paths.

### B6 — Recovery copies are left behind after Save / Save As / Delete (Medium)
`flush_tab` (`app/src/app.rs:818`) writes `myself.noterift.recovery` for unsaved tabs. `save_as` (`1281`) sets `t.path` but never removes the previous recovery file; `delete_note` (`1220`) recycles the note but not its recovery copy. On next launch `load_notes` restores the recovery as an extra tab, so the user sees a resurrected duplicate of a note they deleted or saved.
**Fix:** delete and clear the recovery file whenever the tab gains a durable path, is deleted, or is closed cleanly.

### B7 — Note loading trusts the file completely (Medium)
`core/src/json.rs:97` (`from_file_doc`) and `133` (`from_json`) accept any `default_size`, any number of paragraphs, and any total text length; `load_notes` (`app/src/app.rs:490`) reads whole files without a size check. A corrupt or hostile `.noterift` (or a runaway autosave) can allocate gigabytes, set `default_size` to 1e30 (NaN layout math downstream), or carry a 1 MB title into the tab strip.
**Fix:** cap file size (64 MB), paragraph count (200k) and total text bytes; clamp `default_size` to 6–400 and truncate title/font names.

### B8 — No WARP fallback when D3D11 hardware device creation fails (Medium)
`app/src/gfx.rs:143` calls `D3D11CreateDevice` with `D3D_DRIVER_TYPE_HARDWARE` only. In VMs, RDP sessions, and machines with a broken/blacklisted driver this returns an error and the process exits at startup instead of using the software rasterizer that Direct2D supports.
**Fix:** try `HARDWARE`, then `WARP`.

### B9 — Selecting an empty paragraph paints a 3 px sliver (Low)
`app/src/editor.rs:400-406`. When a paragraph has no layout (empty text, so no DirectWrite layout is created), `range_rects` emits a 3 px caret-width rect. A multi-paragraph selection that crosses blank lines therefore looks broken — the highlight jumps to a hairline on every empty line. The same 3 px fallback at `411-417` also hits zero-width ranges.
**Fix:** for empty paragraphs emit a full-column-width rect at line height; keep the caret-width rect only for genuinely zero-length ranges inside non-empty text.

### B10 — Print preview relays out the whole document every frame (Medium)
`app/src/popups.rs:935` calls `app.tab().doc.plain_text()` inside `print_sheet`, which is called from the paint path at 60 Hz while the preview is open. A 1 MB note allocates and shapes a megabyte of text per frame — visible jank when scrolling the preview or moving the window.
**Fix:** preview a bounded prefix (3,000 chars, char-boundary safe); the actual print path still uses the full document.

### Other confirmed defects (not in the top 10)
- `sync_title` (`core/src/doc.rs`) only writes the title when the first paragraph is non-empty, so clearing the first line leaves a stale tab title.
- Context-menu rows are built with `let disabled = false` (`app/src/popups.rs:1249`), so "Cut/Copy/Delete" stay enabled with a collapsed selection and "Undo/Redo" with empty stacks.
- Delete dialog says "This cannot be undone" (`app/src/popups.rs:846`) but deletion goes to the Recycle Bin (`win.rs` `recycle_file`).
- `F6` focus cycling starts on Minimize because chrome hits are painted in reverse hit order (`app/src/app.rs:2199` + `chrome.rs`).
- `WM_TIMER` (`win.rs:526`) invalidates at 16 ms forever, even when nothing animates.
- Status bar places the word count at a fixed `x = 110` while `Ln n, Col n` is right-aligned in a fixed 150 px box (`chrome.rs:530-545`); with large line numbers the two collide.
- No `WM_DROPFILES` and no `WM_IME_COMPOSITION` handling, so drag-and-drop open and IME (CJK) composition are unsupported.

---

## 2. Security

| # | Finding | Locatio
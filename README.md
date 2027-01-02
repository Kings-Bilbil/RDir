<p align="center">
  <img src="docs/media/rdir-logo.png" alt="RDir Logo" width="128" />
</p>

<h1 align="center">RDir v2.1</h1>

**RDir** is an ultra-fast, lightweight, open-source file explorer **built exclusively for Windows (Windows 10 / 11 64-bit)** in **pure Rust** using native **Win32, Direct2D & DirectWrite** — no WebView, no Electron, no DirectX 12 GPU bloat, and no background bloat — featuring a **Windows 11 File Explorer (Fluent)** interface designed for daily use.

> **Platform support:** RDir is **Windows-only** (Windows 10/11 64-bit). Linux and macOS are not supported.

Created by **[Kings-Bilbil](https://github.com/Kings-Bilbil)** and released under the **[MIT License](LICENSE)** — free to use, modify, and distribute with attribution.

> **Zero UI freeze:** Every disk read, thumbnail decode, shell icon fetch, sidebar tree expand, recursive search, ZIP operation, folder-size calculation, preview load, and file transfer runs off the UI thread.

---

## Key Highlights

- **Tiny & Native:** Single **~3.2 MB** executable (`rdir.exe`) using **~11 MB Private Working Set RAM** at idle/Home (measured on Windows 11, lighter than stock File Explorer), zero WebView2/Chromium, zero DirectX 12 GPU driver bloat — available as both a **per-user Windows Installer** (`setup.exe`, no admin required) and a **portable** `.zip` / `.exe`.
- **100% Offline & Private:** Zero telemetry, zero analytics, zero updater pings, zero background network calls.
- **Safe by Default:** Deletes go to the OS Recycle Bin/Trash; overwrites write atomically to a temp sibling file with `sync_data()`; permanent deletion requires explicit confirmation.
- **Security Hardened:** Built-in protections against DLL hijacking (`SetDefaultDllDirectories` + `SetDllDirectoryW("")`, `/DEPENDENTLOADFLAG:0x800`, CFG, `/CETCOMPAT`, `overflow-checks = true`, verified post-build with `dumpbin` in CI & Release), zero-click SMB/NTLM leaks, unconfirmed UNC/device paths, CWD binary hijacking in the Address Bar, zip-slip, multi-entry zip bombs, destination NTFS junction traversal, and BiDi/invisible filename spoofing.

---

## Screenshots & Demos

| Dark Mode (Home) | Light Mode (Home) |
| :---: | :---: |
| ![RDir Dark Mode](docs/media/rdir-dark-home.png) | ![RDir Light Mode](docs/media/rdir-light-home.png) |

### Dual-Pane Drag & Drop (`F3`)
![RDir Dual-Pane Demo](docs/media/rdir-dual-pane.gif)

### Command Palette (`Ctrl+K`)
![RDir Command Palette Demo](docs/media/rdir-command-palette.gif)

### Preview Pane (`Alt+P`)
![RDir Preview Pane](docs/media/rdir-preview-pane.png)

---

## Download & Install (Windows x64)

### 1. Download the Latest Release
Open the **[RDir Releases page](https://github.com/Kings-Bilbil/RDir/releases/latest)** and pick the option you prefer (plus `SHA256SUMS.txt` to verify integrity):

- **Option A — Windows Installer (Recommended for most users):** `RDir-vX.Y.Z-windows-x64-setup.exe`
  - Installs per-user to `%LOCALAPPDATA%\Programs\RDir\` (**no Administrator privileges required**).
  - Creates a Start Menu shortcut, with optional checkboxes for a **Desktop shortcut** and a per-user **"Open in RDir"** folder right-click menu.
  - Upgrading is seamless: run the newer `setup.exe` and it automatically closes any running RDir instance, replaces `rdir.exe`, and keeps all your preferences & bookmarks in `%APPDATA%\RDir\`.
- **Option B — Portable (Zero registry changes):** `RDir-vX.Y.Z-windows-x64.zip` (contains `rdir.exe`, `README.md`, `LICENSE`, `SECURITY.md`, and `THREAT-MODEL.md`) or `rdir.exe` directly.

### 2. Verify Integrity (Recommended)
Open **PowerShell** in your download folder and run:

```powershell
Get-FileHash .\RDir-vX.Y.Z-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\rdir.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

Confirm the printed SHA-256 hash matches the corresponding line in `SHA256SUMS.txt`.

- **Integrity Verification:** Every official release includes `SHA256SUMS.txt` and GitHub build-provenance attestations (`actions/attest-build-provenance`). Always compare the printed SHA-256 hash against the matching line in the release's `SHA256SUMS.txt`.

### 3. Install or Extract
- **Installer:** Double-click `RDir-vX.Y.Z-windows-x64-setup.exe` and follow the wizard.
- **Portable:** Do **not** launch `rdir.exe` directly from your `Downloads` folder or removable USB media. Move or extract it to a permanent folder such as:

```text
%LOCALAPPDATA%\Programs\RDir\rdir.exe
```

*(Example: `C:\Users\<YourUsername>\AppData\Local\Programs\RDir\rdir.exe`)*

### 4. Create a Shortcut & Pin to Taskbar
*(If you used the Installer, the Start Menu shortcut is already created.)*
1. Right-click `rdir.exe` → **Show more options** → **Send to** → **Desktop (create shortcut)**.
2. Right-click `rdir.exe` (or the shortcut) → **Pin to taskbar** or **Pin to Start**.
3. You can also launch RDir directly in any folder from PowerShell/CMD:
   ```powershell
   & "$env:LOCALAPPDATA\Programs\RDir\rdir.exe" "C:\Path\To\Folder"
   ```

> **Note about Windows SmartScreen:** Because RDir is a free open-source binary without a paid EV code-signing certificate, Windows SmartScreen may show *"Windows protected your PC"* on first launch (for either `setup.exe` or `rdir.exe`). If you downloaded it from the official GitHub Releases page and verified `SHA256SUMS.txt`, click **More info** → **Run anyway** (or build it yourself from source below).

### 5. Upgrading
- **Installer:** Download and run the newer `RDir-vX.Y.Z-windows-x64-setup.exe` without uninstalling first — it automatically closes any running RDir instance, upgrades in place, and keeps all preferences & bookmarks in `%APPDATA%\RDir\`.
- **Portable:** Close RDir, download the newer `rdir.exe` (or extract from `RDir-vX.Y.Z-windows-x64.zip`), and overwrite the existing `rdir.exe` in `%LOCALAPPDATA%\Programs\RDir\`.

### 6. Uninstall
- **Installer:** Open **Windows Settings → Apps → Installed apps → RDir → Uninstall** (also removes any optional *"Open in RDir"* right-click menu entry added by the installer).
- **Portable:** Delete the folder `%LOCALAPPDATA%\Programs\RDir\`.
- *(Optional, both options)* Delete your saved preferences folder: `%APPDATA%\RDir\`.

### System Requirements
- **OS:** **Windows 10 (64-bit) or Windows 11 (64-bit) only** (Linux and macOS are not supported).
- **No extra runtimes or DirectX 12 GPU required** (uses native Win32, Direct2D, DirectWrite, and your installed Segoe UI / Segoe UI Variable font).

---

## Features & Usage Guide

### Windows 11 Fluent Interface
- **Integrated Tab Strip:** Drag tabs to reorder, middle-click folders/sidebar items to open in a new tab, right-click tabs for *New / Duplicate / Reopen closed / Close others*, `Ctrl+1..9`, `Ctrl+Shift+T`, borderless caption controls, and smooth edge resizing.
- **Navigation Bar:** `Back`, `Forward`, `Up`, `Refresh`, mouse side buttons (`Back`/`Forward`), editable **File Explorer-style Address Bar (`Ctrl+L`)**, and live top-right **Search** box (`Ctrl+F`).
- **Command Bar:** `+ New`, `Cut`, `Copy`, `Paste`, `Rename`, `Copy path`, `Delete`, `Sort`, `View`, `•••` (*Undo / Redo*), plus quick toggles for **Dual-Pane (`F3`)**, **Preview Pane (`Alt+P`)**, **Command Palette (`Ctrl+K`)**, and **Dark / Light Theme**.
- **Home & This PC:** Always opens cleanly to **Home** on normal startup — with **no Preview Pane and no Dual-Pane** open — displaying Quick Access cards, custom pinned bookmarks (`Ctrl+D`), and Windows 11 drive capacity bars. Passing a folder path on the command line opens that folder directly.
- **Left Navigation Pane:** Active accent pill, Quick Access shortcuts, user bookmarks, and lazy-expandable `This PC` folder tree.
- **Status Bar:** Item count, selection summary, active drive free space, load time (ms), and quick Details / Large Icons toggle.

### 3-Element Live Recursive Search
Type directly into the top-right Search box in any folder, **Home**, or **This PC** — results stream live as you type (without pressing Enter) across deep subfolders using a 3-pass parallel BFS engine:
1. **Filename match** (Pass 1 — fast pure `FindFirstFileExW`, zero file opens).
2. **Metadata / Properties match** — supports structured operators:
   - `ext:rs` or `ext:pdf` — filter by file extension
   - `type:image` or `kind:document` — filter by category
   - `date:2026-12` — filter by modified date
   - `size:>10mb`, `size:<=500kb`, `size:>1g` — filter by file size
3. **Text Content match** (Pass 2 — searches inside indexed text files on fixed drives up to 256 KB; skips `.env` files unless explicitly queried with `content:`).
   - `content:todo` — explicitly match file contents
   - Removable, network, optical, and heavy OS/build folders (`Windows`, `Program Files`, `WinSxS`, `target`, `node_modules`, `.git`, `AppData`) are searched by **filename & metadata only** to keep performance snappy.

*(Results cap at 2,000 items. The spinner stays visible until all passes finish, and folder/file counts appear once complete.)*

### Power Features

RDir goes beyond the stock Windows File Explorer with three integrated productivity tools:

- **Dual-Pane (`F3`):** Split the workspace into two independent, hard-clipped file panes with a draggable divider and active pane indicator. Each pane has its own **Up** and **Sync** buttons (mirror the other pane to the current folder). Drag files directly across panes — same-volume defaults to *Move*, cross-volume defaults to *Copy*, or hold `Ctrl` (force Copy) / `Shift` (force Move).
- **Preview Pane (`Alt+P`):** Inspect files right inside the window without launching external apps. Supports capped **64 KB text preview**, dimension-limited **image preview**, Windows Shell **thumbnail previews for videos, extended images (HEIC/AVIF/SVG/TIFF/RAW), and PDFs**, and on-demand **folder size** calculation — safely skipping symlinks, non-regular files, network drives, and cloud-only placeholders.
- **Command Palette (`Ctrl+K`):** Instant keyboard-driven launcher for switching views, toggling Dual-Pane / Preview / Theme / Hidden items, creating files or folders, jumping to Home or This PC, compressing to ZIP, opening a terminal here, and running Undo/Redo — navigate with `↑` / `↓`, execute with `Enter`, close with `Esc`.

### Daily-Driver File Operations
- **Native Windows Clipboard (`CF_HDROP`) & Outbound Drag & Drop:** `Ctrl+C` / `Ctrl+X` / `Ctrl+V` works seamlessly between RDir, Windows File Explorer, Desktop, and other apps, and you can drag files directly from RDir into external apps (such as WhatsApp, browsers, Desktop, or Windows File Explorer) via native Windows Shell `SHDoDragDrop`.
- **Undo / Redo (`Ctrl+Z` / `Ctrl+Y`):** Supports Rename, Move, Create/Copy, and Recycle Bin Delete/Restore (up to 50 steps) without overwriting newly created files.
- **Built-in Pure-Rust ZIP:** *Compress to ZIP file* and *Extract All...* with progress bar, cancellation, zip-slip protection, entry-count limit, and single/cumulative zip-bomb guards.
- **Conflict Resolution Dialog:** *Replace*, *Keep both (auto-rename)*, or *Skip* for duplicate names (including intra-batch duplicates from Search results).
- **Natural Sorting:** Orders numbered filenames logically (`img2.jpg` before `img10.jpg`).
- **Smart Inline Rename (`F2`):** Selects only the filename stem, warns before changing file extensions, and blocks Windows reserved names (`CON`, `NUL`, `COM1..9`, `LPT1..9`).
- **File Explorer-Style Address Bar (`Ctrl+L`):** Type paths, environment variables (`%APPDATA%`, `%TEMP%`, `~`), `shell:` folder aliases (`shell:startup`, `shell:downloads`, `shell:appdata`, `shell:temp`), terminals (`cmd`, `powershell`, `pwsh`, `wt` — opening directly in the active folder), apps with optional arguments (`notepad`, `calc`, `regedit`, `services.msc`, `code .`, and any `PATH` or Registry `App Paths` app), filenames in the current folder, `ms-settings:`, or `http(s)://` URLs — strictly resolving bare commands from trusted locations (`System32`, `%SystemRoot%`, absolute non-UNC `PATH`, `App Paths`) and never from the current folder to block CWD binary planting.
- **Native Shell Icons, Video/Media Thumbnails & "Open with...":** Renders authentic Windows 11 icons via `IShellItemImageFactory(SIIGBF_ICONONLY)` for `.exe`, `.lnk`, `.msi`/`.msix`/`.appx`, `.ico`, safe local `.url` shortcuts, Windows 11 App Execution Aliases, and verified-local custom `desktop.ini` folders (`Desktop`, `Downloads`, `Documents`, `Pictures`, `Videos`, etc.), plus authentic thumbnails for videos, extended image/design/3D formats, Office docs (when a handler is installed), PDFs, and audio cover art (`SIIGBF_THUMBNAILONLY`) — shown consistently across Details, Compact, Grid, Search, and Preview Pane. Safe offline guards remain enforced for remote/UNC paths, symlinks, cloud-only placeholders, and shortcuts/`desktop.ini` referencing remote hosts or unknown env-vars. Invokes native `SHOpenWithDialog` off the UI thread.
- **Virtualized Views:** `Details`, `Compact`, `Medium icons`, `Large icons`, and `Extra large icons` with lazy LRU-cached image and media thumbnails, resizable columns, marquee/lasso selection, and **type-ahead quick jump**.

### Limitations vs. Built-in Windows Explorer
Windows does not offer an official "Default File Explorer" setting like browsers do, so Windows Explorer (`explorer.exe`) remains responsible for the Desktop, Taskbar, Recycle Bin management UI, Control Panel, MTP phone connections, third-party right-click shell extensions, and app *Open / Save As* dialogs. RDir runs cleanly alongside it as your primary file manager.

---

## Keyboard & Mouse Shortcuts

| Input | Action |
| :--- | :--- |
| `Arrow Up / Down`, `PgUp / PgDn`, `Home / End` | Navigate & select items |
| `Shift + Arrow / Home / End / PgUp / PgDn` | Extend selection range |
| `Ctrl + Arrow` / `Space` | Move focus / toggle selection |
| Type letters (e.g. `re`) | Type-ahead quick jump to matching item |
| `Enter` / Double-click | Open selected folder or file |
| Middle-click folder / sidebar item | Open in new tab |
| Mouse Back / Forward buttons | History Back / Forward |
| `Backspace` / `Alt+Left` / `Alt+Right` | Parent / Back / Forward |
| `Alt+Enter` | Properties |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Ctrl+L` | Focus editable address bar |
| `Ctrl+F` / `Ctrl+Shift+F` | Focus live recursive Search box |
| `Ctrl+K` | Command Palette |
| `Ctrl+T` / `Ctrl+W` / `Ctrl+Shift+T` / `Ctrl+1..9` | New / Close / Reopen / Jump tab |
| `F3` / `Alt+P` / `F2` / `F5` | Dual-Pane / Preview / Inline Rename (stem) / Refresh |
| `Ctrl+Shift+N` | Create new folder |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / Cut / Paste (synced with Windows Explorer) |
| `Ctrl+A` / `Ctrl+H` / `Ctrl+D` | Select all / Toggle hidden / Pin folder |
| `Delete` / `Shift+Delete` | Recycle Bin / Permanent delete (with confirmation) |

---

## Configuration

Settings (window size, dual-pane split ratio, column widths, theme, view mode, sort order, and bookmarks) are saved atomically as JSON at:

```text
%APPDATA%\RDir\RDir\config.json
```

Malformed or out-of-range values are automatically sanitized on load. RDir always opens cleanly to **Home** on normal startup without Preview Pane or Dual-Pane open unless launched with a folder path argument (and UNC network paths require confirmation and are never auto-opened).

---

## Architecture

```text
RDir/
├── .cargo/
│   └── config.toml     # Enables MSVC Control Flow Guard (-C control-flow-guard)
├── .github/workflows/
│   ├── ci.yml          # Format, clippy, tests, release build (CFG), installer & cargo audit
│   └── release.yml     # Automated Windows x64 installer, portable zip + SHA256SUMS.txt Release
├── installer/
│   └── rdir.iss        # Per-user Inno Setup 6 Windows x64 installer script
├── crates/
│   ├── rdir-core/      # Pure filesystem & OS engine (zero GUI dependencies)
│   │   ├── archive.rs    # Pure-Rust ZIP compress & extract (zip-slip/zip-bomb safe)
│   │   ├── cache.rs      # Bounded LRU directory cache
│   │   ├── clipboard.rs  # Native Windows CF_HDROP + Preferred DropEffect
│   │   ├── config.rs     # Atomic, sanitized JSON settings
│   │   ├── drag_drop.rs  # Native Windows OLE outbound drag-and-drop (SHDoDragDrop)
│   │   ├── drives.rs     # Native Win32 & cross-platform drive enumeration
│   │   ├── entry.rs      # Entry model, BiDi sanitization, natural_cmp, parallel sort
│   │   ├── listing.rs    # Fast directory & lazy subdirectory listing
│   │   ├── ops.rs        # Safe copy/move/rename/create/conflicts/junction-safe ops
│   │   ├── platform.rs   # DLL hardening, strict UNC check, MotW, shell launch
│   │   ├── preview.rs    # Capped text, bounded image preview & media thumbnail loader
│   │   ├── search.rs     # 3-pass parallel BFS recursive search
│   │   ├── shell_icon.rs # Safe native Windows Shell icon & media thumbnail extractor
│   │   ├── sizes.rs      # Cancellable on-demand recursive folder size calculator
│   │   ├── undo.rs       # Bounded Undo/Redo stack + safe Recycle Bin restore
│   │   └── watcher.rs    # Debounced real-time directory watcher (notify 9)
│   └── rdir-app/       # Pure Rust native Windows GUI (Win32 + Direct2D/DirectWrite)
│       ├── build.rs      # Embeds manifest (/DEPENDENTLOADFLAG on MSVC, clean specs on GNU)
│       ├── rdir.ico      # Multi-size Windows application icon (16–256px)
│       ├── rdir.manifest # asInvoker, longPathAware, PerMonitorV2
│       ├── rdir.rc       # Embedded manifest, icon & VERSIONINFO (MinGW GNU)
│       ├── rdir_msvc.rc  # Embedded icon & VERSIONINFO (MSVC)
│       └── src/
│           ├── main.rs       # Startup DLL hardening & Win32 entry point
│           ├── win32.rs      # Borderless Win11 window, DWM, DPI, OLE IDropTarget
│           ├── d2d.rs        # Direct2D/DirectWrite ClearType renderer & DIB backbuffer
│           ├── geom.rs       # Geometry, color, modifier & text style primitives
│           ├── theme.rs      # Windows 11 24H2 Dark/Light color palettes
│           ├── icons.rs      # Fluent layered folder, location, video & UI icons
│           ├── text_input.rs # Native DirectWrite editable text input with IME/Emoji & undo/redo
│           ├── menu.rs       # Fluent rounded popup & context menus
│           ├── state.rs      # TabLocation, dialogs, LRU bitmap caches, selection
│           ├── worker.rs     # Bounded thread pools & PostMessageW wakeup queue
│           ├── ui_chrome.rs  # Tab strip, address/search, command & status bars
│           ├── ui_sidebar.rs # Left navigation pane with lazy folder tree
│           ├── ui_views.rs   # Dual-Pane, Home, This PC, Details, Grid, Search, Preview
│           └── app.rs        # Event handling, clipboard, undo/redo, shortcuts
├── SECURITY.md         # Security policy & vulnerability reporting
├── THREAT-MODEL.md     # Formal principals, trust boundaries & invariants
├── CONTRIBUTING.md     # Design principles & pull request guide
└── LICENSE             # MIT License (Copyright (c) 2026 Kings-Bilbil)
```

---

## Security & Crash Safety

- See **[SECURITY.md](SECURITY.md)** for the offline security posture, Mark-of-the-Web preservation, DLL search-order hardening, archive/image limits, and private vulnerability reporting.
- See **[THREAT-MODEL.md](THREAT-MODEL.md)** for the formal threat model (principals, trust boundaries, enforced invariants, and non-goals).

---

## Building from Source

Requires **Rust 1.95+** (stable). Both **MSVC** (recommended for official releases) and **MinGW GNU** toolchains are supported on Windows.

```powershell
git clone https://github.com/Kings-Bilbil/RDir.git
cd RDir

# Verify formatting, lints, and tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked

# Build optimized release binary (MSVC automatically enables CFG via .cargo/config.toml)
cargo build --release -p rdir-app --locked
```

Output binary: `target\release\rdir.exe`.

*(Optional)* Build the per-user Windows installer locally with **[Inno Setup 6](https://jrsoftware.org/isinfo.php)**:

```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "installer\rdir.iss"
```

Output installer: `dist\RDir-vX.Y.Z-windows-x64-setup.exe`.

---

## Author & Contributing

- **Creator & Maintainer:** [Kings-Bilbil](https://github.com/Kings-Bilbil)
- Contributions, bug reports, and feature ideas are welcome! Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.

## License

This project is licensed under the **MIT License** — see the [LICENSE](LICENSE) file for details. You are free to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of this software, provided you keep the original copyright notice (`Copyright (c) 2026 Kings-Bilbil`).

# RDir Threat Model

This document defines the principals, trust boundaries, protected assets, enforced security invariants, and non-goals for **RDir** (`v2.1.0`, **Windows 10/11 64-bit only**, native Win32 + Direct2D/DirectWrite architecture).

## Principals

1. **Local User (Trusted):** Launches RDir as a standard non-elevated user (`asInvoker`), navigates folders, manages files, and explicitly confirms destructive or network actions.
2. **Untrusted Files & Archives (Lower-Trust Data):** Downloaded files, `.zip` archives, images, `.lnk`/`.url` shortcuts, filenames containing Unicode BiDi overrides or control characters, and contents of removable/external media.
3. **Other Local Processes / Clipboard (Lower-Trust IPC):** Applications publishing `CF_HDROP` or `Preferred DropEffect` payloads to the Windows clipboard or supplying command-line arguments.
4. **Remote SMB/Network Hosts (Untrusted):** Remote servers referenced via UNC paths (`\\server\share`), verbatim device paths (`\\?\GLOBALROOT\...`), or shortcut icon locations.
5. **Untrusted Launch Directory (Lower-Trust Environment):** Folders such as `Downloads` or USB drives where an attacker may place rogue DLLs alongside an executable.

## Protected Assets

- **User data integrity & availability:** Preventing unintended overwrite, truncation, cross-junction writes, or silent permanent deletion.
- **User credentials (Net-NTLM / SMB auth):** Preventing zero-click outbound SMB authentication via shell icon probing or unconfirmed UNC access.
- **Windows execution-origin markers (MotW):** Preserving `:Zone.Identifier` streams across file copies and ZIP extractions so SmartScreen / Protected View remain effective.
- **Process integrity & UI responsiveness:** Preventing DLL hijacking, parser panics killing active transfers, and decompression/entry-count denial of service.

## Trust Boundaries & Enforced Invariants

| Boundary | Invariant | Primary Enforcement |
|---|---|---|
| Filesystem → UI | Filenames and preview text cannot spoof extensions or control layout visually via BiDi/invisible/control characters | `sanitize_display_name()`, `sanitize_preview_text()`, and `is_dangerous_display_char()` in `rdir-core/src/entry.rs` |
| Filesystem → Windows Shell (Icons & Thumbnails) | Browsing a folder never triggers live shell probing on non-allowlisted extensions, UNC/mapped network drives, symlinks, cloud placeholders, or shortcuts/`desktop.ini` with MotW or remote references; `IShellItemImageFactory::GetImage(SIIGBF_ICONONLY)` is used only for safe local per-file icons (including App Execution Aliases), verified-local `.url` shortcuts with local `IconFile=`, and verified-local `desktop.ini` folders; live Shell thumbnail extraction (`SIIGBF_THUMBNAILONLY`) is strictly restricted to allowlisted local regular media/document/3D files | `shell_icon.rs` (`is_per_file_icon_ext`, `is_safe_local_icon_target`, `desktop_ini_has_safe_local_icon`, `url_shortcut_has_safe_local_icon`), `platform.rs` (`is_unc_path`, `is_network_drive_path`, `shortcut_has_remote_reference`), `preview.rs` (`is_safe_local_regular_file`), `state.rs` (`shell_icon_cache_key`) |
| Entry Points → Network (UNC/Device) | Only normal local paths and verbatim local drive paths (`\\?\X:\...`) skip confirmation; navigation, new tabs, clipboard paste, and external drops require explicit confirmation | `platform.rs` (`is_unc_path`), `app.rs`, `ui_views.rs` (`ConfirmUncNavigation`, `ConfirmUncTransfer`) |
| Address Bar → Process / URI Launch | Bare command names resolve strictly from `System32`, `%SystemRoot%`, absolute non-UNC `PATH` entries, and Windows Registry `App Paths` (never the current folder, preventing CWD binary planting); URIs allow only `http://`, `https://`, and `ms-settings:` with no control chars | `platform.rs` (`resolve_trusted_command_exe`, `is_safe_address_uri`, `run_address_bar_command`), `worker.rs`, `app.rs` |
| Untrusted `.zip` → Local Disk | Extraction explicitly rejects zip-slip, ADS/expanded DOS device names, >64 nested dirs (`MAX_EXTRACT_DEPTH`), >50,000 entries, >4 GiB / >90% free disk, and single-entry or cumulative >100× zip bombs; preserves MotW (and stamps `ZoneId=3` from UNC sources) even on long paths | `archive.rs`, `platform.rs` (`ensure_motw_on_copy`), `zip 9.10.0` `enclosed_name()` |
| Copy/Overwrite → Destination | Iterative symlink-safe copy, move, and delete never traverse source or destination symlinks/NTFS junctions, never truncate existing files on cancel or disk full, and stamp `ZoneId=3` when copying from UNC shares without an existing MotW stream | `ops.rs` (`copy_tree_iterative`, `remove_path_force_readonly`, `copy_file_stream`, `atomic_replace_file`), `platform.rs` (`ensure_motw_on_copy`) |
| Launch Folder → Process Loader | Runtime loads restrict to System32 via `SetDefaultDllDirectories` + `SetDllDirectoryW("")`; MSVC release binaries additionally embed `/DEPENDENTLOADFLAG:0x800`, `/CETCOMPAT`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, and CFG, with `overflow-checks = true` | `platform.rs` (`harden_dll_search_order`), `crates/rdir-app/build.rs`, `Cargo.toml`, `.github/workflows/ci.yml`, `.github/workflows/release.yml` |
| Parser Failures → Active Ops | Panics in image/archive/icon decoders are isolated via `catch_unwind` and `panic = "unwind"` | `Cargo.toml`, `preview.rs`, `archive.rs`, `shell_icon.rs`, `worker.rs` |

## Release Build Profile

- Official Windows x64 releases are built on **MSVC** with `-C control-flow-guard` (enforced via `.cargo/config.toml`), `overflow-checks = true`, `/DEPENDENTLOADFLAG:0x800`, `/CETCOMPAT`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, and `/MANIFEST:EMBED`, and verified post-build with `dumpbin` in both CI and Release workflows.
- Release workflows pin all GitHub Actions to full 40-character commit SHAs, verify the Inno Setup installer SHA-256, run `cargo audit`, separate build (`contents: read`) from publish (`contents: write`), and emit GitHub build-provenance attestations (`actions/attest-build-provenance`).
- File copy, move, and ZIP extraction walk destination ancestor/relative components with `symlink_metadata` to block NTFS junction traversal, check for overlapping ZIP entries, enforce real-archive-size zip-bomb ratio limits, and sanitize BiDi/invisible/line-break filename spoofing characters.
- Releases ship both a **portable archive** (`.zip` / `rdir.exe`) and a **per-user Inno Setup installer** (`setup.exe`, `PrivilegesRequired=lowest`, installing into `%LOCALAPPDATA%\Programs\RDir` with optional user-level `HKCU` *"Open in RDir"* context-menu integration only — never modifying `Win+E` or default Explorer handlers). SHA-256 checksums for all release artifacts are published in `SHA256SUMS.txt`.
- Users are advised to install `rdir.exe` in a dedicated directory rather than launching it directly from `Downloads` or removable media.
- Dependency advisories are checked continuously via `cargo audit` against the committed `Cargo.lock`.

## Out of Scope / Non-Goals

- Protecting against a compromised OS kernel, malicious administrator, or attacker already executing arbitrary code as the same Windows user.
- Sandboxing arbitrary executables or scripts that the user explicitly double-clicks to launch.
- Inspecting remote network shares without authenticating once the user explicitly clicks **Open** or **Continue** in the network confirmation dialog.

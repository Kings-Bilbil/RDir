# RDir Threat Model

This document defines the principals, trust boundaries, protected assets, enforced security invariants, and non-goals for **RDir** (`v2.0.0`, **Windows 10/11 64-bit only**, native Win32 + Direct2D/DirectWrite architecture).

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
| Filesystem → UI | Filenames cannot spoof extensions visually via BiDi/control characters | `sanitize_display_name()` in `rdir-core/src/entry.rs` |
| Filesystem → Windows Shell (Icons & Thumbnails) | Browsing a folder never triggers live shell icon probing on non-allowlisted extensions, UNC/device paths, removable drives, or MotW/remote shortcuts; live Shell thumbnail extraction (`IShellItemImageFactory::GetImage`) is strictly restricted to allowlisted local regular media/document files (never UNC/network drives, symlinks, cloud-only placeholders, or shortcuts) | `shell_icon.rs`, `platform.rs` (`is_unc_path`, `is_network_drive_path`, `is_removable_or_network_path`, `shortcut_has_remote_reference`), `preview.rs` (`is_safe_local_regular_file`), `state.rs` (`shell_icon_cache_key`) |
| Entry Points → Network (UNC/Device) | Only normal local paths and verbatim local drive paths (`\\?\X:\...`) skip confirmation; navigation, new tabs, clipboard paste, and external drops require explicit confirmation | `platform.rs` (`is_unc_path`), `app.rs`, `ui_views.rs` (`ConfirmUncNavigation`, `ConfirmUncTransfer`) |
| Untrusted `.zip` → Local Disk | Extraction blocks zip-slip, ADS/DOS device names, >50,000 entries, >4 GiB / >90% free disk, and single-entry or cumulative >100× zip bombs; preserves MotW even on long paths | `archive.rs`, `zip 9.10.0` `enclosed_name()` |
| Copy/Overwrite → Destination | Copying never writes through source or destination symlinks/NTFS junctions and never truncates existing files on cancel or disk full | `ops.rs` (`copy_recursive`, `copy_file_stream`, `atomic_replace_file`) |
| Launch Folder → Process Loader | Runtime loads restrict to System32 via `SetDefaultDllDirectories`; MSVC release binaries additionally embed `/DEPENDENTLOADFLAG:0x800` and CFG | `platform.rs` (`harden_dll_search_order`), `crates/rdir-app/build.rs`, `.github/workflows/ci.yml` |
| Parser Failures → Active Ops | Panics in image/archive/icon decoders are isolated via `catch_unwind` and `panic = "unwind"` | `Cargo.toml`, `preview.rs`, `archive.rs`, `shell_icon.rs`, `worker.rs` |

## Release Build Profile

- Official Windows x64 releases are built on **MSVC** with `-C control-flow-guard`, `/DEPENDENTLOADFLAG:0x800`, and `/MANIFEST:EMBED`.
- Releases ship both a **portable archive** (`.zip` / `rdir.exe`) and a **per-user Inno Setup installer** (`setup.exe`, `PrivilegesRequired=lowest`, installing into `%LOCALAPPDATA%\Programs\RDir` with optional user-level `HKCU` *"Open in RDir"* context-menu integration only — never modifying `Win+E` or default Explorer handlers). SHA-256 checksums for all release artifacts are published in `SHA256SUMS.txt`.
- Users are advised to install `rdir.exe` in a dedicated directory rather than launching it directly from `Downloads` or removable media.
- Dependency advisories are checked continuously via `cargo audit` against the committed `Cargo.lock`.

## Out of Scope / Non-Goals

- Protecting against a compromised OS kernel, malicious administrator, or attacker already executing arbitrary code as the same Windows user.
- Sandboxing arbitrary executables or scripts that the user explicitly double-clicks to launch.
- Inspecting remote network shares without authenticating once the user explicitly clicks **Open** or **Continue** in the network confirmation dialog.

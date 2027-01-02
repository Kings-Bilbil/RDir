# Security Policy

## Supported Versions

| Version | Supported |
| ------- | --------- |
| 2.x     | Yes       |
| 1.x     | Legacy    |

## Threat Model & Privacy

See [THREAT-MODEL.md](THREAT-MODEL.md) for the formal list of principals, trust boundaries, and enforced security invariants.

- **100% offline:** RDir contains no telemetry, analytics, updater pings, or background network calls.
- **No silent destructive actions:** Default deletion sends items to the OS Recycle Bin/Trash. Permanent deletion requires explicit user confirmation, with nested warnings for protected Windows OS directories (`C:\Windows\System32`, etc.).
- **Platform scope:** RDir is built exclusively for **Windows 10 / 11 (64-bit)** using native **Win32, Direct2D, and DirectWrite** (no cross-platform GUI toolkit, no WebView/Chromium).
- **DLL & shell hardening:** On Windows, RDir calls `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)` and `SetDllDirectoryW("")` at startup for runtime loads; MSVC release builds additionally link with `/DEPENDENTLOADFLAG:0x800`, `/CETCOMPAT`, `/DYNAMICBASE`, `/HIGHENTROPYVA`, `/NXCOMPAT`, `-C control-flow-guard` (via `.cargo/config.toml`), and `overflow-checks = true`, all verified post-build with `dumpbin` in both CI and Release workflows, to restrict static DLL imports (`d2d1.dll`, `dwrite.dll`, `dwmapi.dll`, `ole32.dll`, `propsys.dll`, `bcryptprimitives.dll`, `imm32.dll`) before `main()` executes. Always install `rdir.exe` in a dedicated trusted directory rather than launching it directly from `Downloads` or removable media. Official releases ship both a portable archive and a per-user Inno Setup installer (`PrivilegesRequired=lowest`, installing into `%LOCALAPPDATA%\Programs\RDir` with optional `HKCU`-only *"Open in RDir"* context-menu integration). RDir also resolves `cmd.exe` from the active Windows system directory, sets `System32` as CWD for document launches and after startup, uses native `SHOpenWithDialog`, avoids live shell probing on non-allowlisted extensions, UNC/mapped network drives, symlinks, cloud placeholders, and shortcuts/`desktop.ini` with MotW or remote references, uses `IShellItemImageFactory::GetImage(SIIGBF_ICONONLY)` for safe local per-file icons (including Windows 11 App Execution Aliases) and verified-local `desktop.ini` folders, restricts Shell thumbnail extraction (`SIIGBF_THUMBNAILONLY`) to allowlisted local regular files (never UNC/network drives, symlinks, or OneDrive cloud-only placeholders), and embeds a single `asInvoker` + `longPathAware` + `PerMonitorV2` application manifest.
- **UNC & device-path confirmation:** Only normal local paths and verbatim local drive paths (`\\?\X:\...`) bypass network confirmation. All UNC, `\\?\UNC\...`, `\\?\GLOBALROOT\...`, and `\\.\...` paths require explicit confirmation for navigation, new tabs, clipboard paste, and external file drops.
- **Mark-of-the-Web (MotW):** File copies preserve `:Zone.Identifier` NTFS Alternate Data Streams (including extended paths `>= 240` chars, best-effort on supporting filesystems) and stamp `ZoneId=3` when copying or extracting from UNC shares without an existing stream; ZIP extraction propagates the archive's `:Zone.Identifier` to extracted files.
- **Crash, filename & archive safety:** File overwrites write to a temporary file first with `sync_data()` before atomic replacement and refuse to traverse destination symlinks/junctions. RDir blocks expanded Windows reserved DOS device names (`CONIN$`, `CONOUT$`, `COM0`, `LPT0`, `COM¹⁻³`, `LPT¹⁻³`), strips invisible/BiDi/control spoofing characters from display names and previews, and inspects shortcut targets/ancestors for remote references and symlinks. ZIP extraction enforces explicit Zip-Slip rejection, a 64-level `MAX_EXTRACT_DEPTH` cap, a 50,000-entry limit, a 4 GiB / 90% free-disk cap, and both single-entry and cumulative zip-bomb ratio limits. Image previews/thumbnails enforce dimension and memory limits, and untrusted parser and worker operation paths are isolated with `catch_unwind`.

## Verifying Releases

Official release binaries should include a `SHA256SUMS.txt` file. Verify downloads before running:

```powershell
Get-FileHash .\RDir-vX.Y.Z-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\RDir-vX.Y.Z-windows-x64.zip -Algorithm SHA256
Get-FileHash .\rdir.exe -Algorithm SHA256
```

Compare the output against the corresponding entry in `SHA256SUMS.txt`.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities.
Instead, use GitHub's **Private Vulnerability Reporting** ([Report a vulnerability](https://github.com/Kings-Bilbil/RDir/security/advisories/new)) on the repository, or contact the maintainer (`Kings-Bilbil`) privately with:

1. A clear description of the issue and affected version.
2. Steps to reproduce or a minimal proof of concept.
3. Expected vs. actual behavior and potential impact.

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.

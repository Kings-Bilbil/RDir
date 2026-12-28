# Contributing to RDir

Thank you for your interest in contributing to **[RDir](https://github.com/Kings-Bilbil/RDir)**! This project is open source, **Windows-only (Windows 10 / 11 64-bit)**, and licensed under the **MIT License** ([LICENSE](LICENSE)).

## Design Principles

Please keep these principles in mind for every change:

1. **Stay ultra-lightweight and native:** Built exclusively for Windows using native **Win32, Direct2D & DirectWrite** — no WebView/Chromium overhead, no DirectX 12 GPU bloat, no automatic background indexing, and zero disk I/O on the UI thread.
2. **Keep `rdir-core` decoupled:** Filesystem logic, caching, watching, search, and safe file operations live in `crates/rdir-core` with zero GUI dependencies.
3. **Virtualize large lists:** UI views must only render rows visible in the viewport so folders with 50,000+ entries remain responsive.
4. **Safe by default:** Deletions go to the OS Recycle Bin/Trash unless the user explicitly chooses permanent deletion and confirms.

## Local Development

```bash
# Run tests
cargo test --workspace

# Check lints and formatting
cargo fmt --all
cargo clippy --workspace --all-targets

# Run in debug mode
cargo run -p rdir-app

# Build optimized release binary
cargo build --release -p rdir-app

# Optional: build Windows installer locally (requires Inno Setup 6)
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "installer\rdir.iss"
```

## Safety Tip

When testing destructive operations (copy, move, rename, delete), always use a disposable test folder instead of personal documents.

## Pull Requests

- Keep changes focused and small.
- Include unit tests in `rdir-core` for new filesystem logic.
- Note any measurable impact on binary size, startup time, or memory usage if you add dependencies.

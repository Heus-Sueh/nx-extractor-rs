# nx-extractor-rs

A fast, native cross-platform desktop and CLI tool written in **Rust** and **egui** for **Windows, Linux, and macOS** to extract, convert, and firmware-patch Nintendo Switch & Switch 2 game dumps — no emulator and no external runtime dependencies required.

## Features

**Extract**
- ExeFS, RomFS (with BKTR update patches applied on top of the base game), DLC RomFS
- Selective extraction: quick presets (**All**, **ExeFS + RomFS**, **RomFS only**, **ExeFS only**) plus optional folder/glob path filters (`Actor/, Movie/*.mp4, main.npdm`) in both GUI and CLI
- `control.nacp` (including FW 20.0+ compressed titles) plus icons, and an `info.txt` with the title name and version
- Input: NSP, NSZ, XCI, XCZ, Switch 2 `.nup` (decrypted, no keys needed), and `.nx` (NXFormat compiled statically in pure Rust — no external `.dll`/`.dylib`/`.so` needed)

**Convert**
- XCI / XCZ → NSP
- NSZ → NSP
- NSP / XCI → NSZ (multi-threaded zstd level 1–22)
- Extracted Switch 2 game folder (`exefs/` + `romfs/`, or `base/` + `updates/<version>/` + `dlc/<id>/<version>/`) → `.nup` (parallel zstd)
- Folder or `.nup` → `.nx` ([NXFormat](https://github.com/fab918/nxformat): deduplicated and verified after packing), and `.nx` → `.nup`
- Batch queue with whole-window drag & drop

**Firmware patch** (run newer games on older firmware)
- Re-encrypts NCA3 key areas for an older key generation (`1.0.0` through `20.0.0`), converts titlekey crypto to standard crypto (no ticket needed), and lowers the `cnmt` `RequiredSystemVersion`
- Recalculates content hashes and content IDs in the Meta `.cnmt` NCA so the resulting NSP stays internally consistent
- Input: NSP, NSZ, XCI, XCZ → output NSP. Needs sigpatches on console; games requiring newer system features may still crash

**Cross-platform desktop UI**
- Native `egui` / `eframe` frontend with Light, Dark, and System themes
- Responsive layout (sidebar rail on desktop widths, compact top bar on narrow windows)
- Accessible keyboard navigation (`Ctrl/Cmd+1/2/3` tabs, `Ctrl/Cmd+K` keys, `Ctrl/Cmd+Enter` run, `Esc` close dialogs) and AccessKit support
- Interface in **English, Español, Français, 日本語 (with automatic system CJK font loading), and Deutsch**

## Download

Prebuilt binaries are published on [Releases](../../releases):
- **Linux**: `nx-extractor-rs-x86_64.AppImage` (portable, `chmod +x` and run) or `nx-extractor-rs-linux-x86_64.tar.gz`
- **Windows (Portable)**: `nx-extractor-rs-windows-x86_64-portable.zip` (single self-contained `.exe` with `portable.txt` so `settings.json`, keys, and default outputs stay in the same folder without touching `%APPDATA%`)

## Usage

### GUI
Run `nx-extractor-rs` with no arguments to launch the desktop interface.

1. Provide your own `prod.keys` (and optionally `title.keys`), dumped from your own console.
   - If placed next to the executable or in `~/.switch` (`%USERPROFILE%\.switch` on Windows), they are auto-detected on startup.
   - You can also drag and drop `prod.keys` / `title.keys` onto the window at any time.
2. **Extract**: pick Base game, optional Update, and optional DLCs, select outputs (or use a preset / path filter), and click **Extract**.
3. **Convert**: add files or folders (or drag & drop), choose the target format, and click **Convert**.
4. **Firmware**: add NSP/NSZ/XCI/XCZ files, choose the target firmware generation, and click **Patch**.

Output layout:

```text
<output>/<TitleID>/
  exefs/
  romfs/
  control.nacp
  control/
  info.txt
  dlc/<DLC TitleID>/romfs/
```

### CLI

Pass arguments to run headless without opening the GUI:

```bash
# Extract only ExeFS + RomFS
nx-extractor-rs extract --prod-keys prod.keys --base game.xci --update upd.nsp --only exefs,romfs --out ./extracted

# Extract only specific folders or files inside RomFS/ExeFS
nx-extractor-rs extract --prod-keys prod.keys --base game.nsp --only romfs --filter "Actor/,Movie/*.mp4" --out ./extracted

# Convert to NSZ or NX
nx-extractor-rs convert --prod-keys prod.keys --to nsz --level 18 --out ./converted game.nsp
nx-extractor-rs convert --to nx --out ./converted ./extracted/0100...
```

## Building from source

Requires the [Rust toolchain](https://rustup.rs/) (Edition 2024 / Rust 1.85+). `nxformat-packer` is compiled statically from source as a Cargo dependency — no external `.dll`, `.dylib`, or `.so` files are required on any platform.

### Linux

Install system GUI build headers (e.g. on Arch: `gtk3 libxkbcommon wayland`; on Debian/Ubuntu: `libgtk-3-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev pkg-config`), then run:

```bash
cargo build --release
```

Binary: `target/release/nx-extractor-rs`

### Windows

```powershell
cargo build --release
```

Binary: `target\release\nx-extractor-rs.exe`

### macOS

```bash
cargo build --release
```

Binary: `target/release/nx-extractor-rs`

## Testing

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Credits & License

- Licensed under the **MIT License** — Copyright (c) 2026 **Heus Sueh** ([LICENSE](LICENSE)).
- Rewrite in Rust + `egui` based on the original **NX Extractor** by **Paulo Castillo (`siriusgoldsmith`)** (MIT License).
- Switch container and crypto formats inspired by [LibHac](https://github.com/Thealexbarney/LibHac) and [NSC_Builder](https://github.com/julesontheroad/NSC_Builder) (MIT).
- Switch 2 NUP layout follows [Lichii](https://github.com/zortos293/Lichii/tree/nx2) / [Eglantine](https://github.com/Eglantine-Community/Eglantine).
- `.nx` support compiles the official [nxformat](https://github.com/fab918/nxformat) (`nxformat-packer`, MIT) crate directly from source.

> This tool does **not** include any cryptographic keys or game content. Use it only with backups of games you own.

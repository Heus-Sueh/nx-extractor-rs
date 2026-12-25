# NX Extractor

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/icon-dark.png">
    <img src="docs/icon.png" alt="NX Extractor icon" width="96">
  </picture>
</p>

A fast, native cross-platform desktop tool written in **Rust** and **egui** for **Windows, Linux, and macOS** to extract, convert, and firmware-patch Nintendo Switch & Switch 2 game dumps — no command line, no emulator, and no runtime dependencies required.

*Português / Español más abajo.*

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

## Usage

1. Provide your own `prod.keys` (and optionally `title.keys`), dumped from your own console.
   - If placed next to the executable (or `.app` bundle on macOS) or in `~/.switch` (`%USERPROFILE%\.switch` on Windows), they are auto-detected on startup.
   - You can also drag and drop `prod.keys` / `title.keys` onto the window at any time.
2. **Extract**: pick Base game, optional Update, and optional DLCs, select outputs, and click **Extract**.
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

## CLI usage

Pass arguments to run headless without opening the GUI:

```bash
# Extract only ExeFS + RomFS (selective components)
nx-extractor extract --prod-keys prod.keys --base game.xci --update upd.nsp --only exefs,romfs --out ./extracted

# Extract only specific folders or files inside RomFS/ExeFS
nx-extractor extract --prod-keys prod.keys --base game.nsp --only romfs --filter "Actor/,Movie/*.mp4" --out ./extracted

# Convert to NSZ or NX
nx-extractor convert --prod-keys prod.keys --to nsz --level 18 --out ./converted game.nsp
nx-extractor convert --to nx --out ./converted ./extracted/0100...
```

## Building from source

Requires the [Rust toolchain](https://rustup.rs/) (Edition 2024 / Rust 1.85+). `nxformat-packer` is compiled statically from source as a Cargo dependency — no external `.dll`, `.dylib`, or `.so` files are required on any platform.

### Linux

Install system GUI build headers (e.g. on Arch: `gtk3 libxkbcommon wayland`; on Debian/Ubuntu: `libgtk-3-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev pkg-config`), then run:

```bash
cargo build --release
```

The binary is created at `target/release/nx-extractor`.

### Windows

```powershell
cargo build --release
```

`build.rs` automatically embeds `app.ico`. The single self-contained executable is at `target\release\nx-extractor.exe`.

### macOS

```bash
cargo build --release
```

To package a `.app` bundle:

```bash
mkdir -p dist/NxExtractor.app/Contents/MacOS dist/NxExtractor.app/Contents/Resources
cp target/release/nx-extractor dist/NxExtractor.app/Contents/MacOS/
cp macos/Info.plist dist/NxExtractor.app/Contents/Info.plist
codesign --force --sign - dist/NxExtractor.app
```

## Testing

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

## Notes & Credits

- This tool does **not** include any cryptographic keys or game content. Use it only with backups of games you own.
- Pure-Rust Switch container/crypto implementation inspired by [LibHac](https://github.com/Thealexbarney/LibHac) and [NSC_Builder](https://github.com/julesontheroad/NSC_Builder) (MIT).
- Switch 2 NUP layout follows [Lichii](https://github.com/zortos293/Lichii/tree/nx2) / [Eglantine](https://github.com/Eglantine-Community/Eglantine).
- `.nx` support uses the official [nxformat](https://github.com/fab918/nxformat) library (MIT).

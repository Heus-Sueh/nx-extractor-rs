use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};

use crate::core::TaskReporter;
use crate::core::converter::{ConvertOptions, ConvertTarget, convert_item};
use crate::core::extractor::{ExtractOptions, run_extract};
use crate::core::firmware_patcher::{FirmwarePatchOptions, patch_firmware_file};
use crate::lang::Language;

struct StdoutReporter {
    total: AtomicU64,
    value: AtomicU64,
    last_pct: AtomicI32,
}

impl StdoutReporter {
    fn new() -> Self {
        Self {
            total: AtomicU64::new(0),
            value: AtomicU64::new(0),
            last_pct: AtomicI32::new(-1),
        }
    }

    fn print_pct(&self) {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return;
        }
        let val = self.value.load(Ordering::Relaxed);
        let pct = ((val.saturating_mul(100) / total).min(100)) as i32;
        let prev = self.last_pct.load(Ordering::Relaxed);
        if (pct >= prev + 5 || (pct == 100 && prev != 100))
            && self
                .last_pct
                .compare_exchange(prev, pct, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            eprintln!("  [{pct:3}%]");
        }
    }
}

impl TaskReporter for StdoutReporter {
    fn log(&self, message: &str) {
        println!("{message}");
    }

    fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.value.store(0, Ordering::Relaxed);
        self.last_pct.store(-1, Ordering::Relaxed);
    }

    fn report(&self, current: u64) {
        self.value.store(current, Ordering::Relaxed);
        self.print_pct();
    }

    fn report_add(&self, delta: u64) {
        self.value.fetch_add(delta, Ordering::Relaxed);
        self.print_pct();
    }
}

/// Run CLI mode if command-line arguments are present.
/// Returns `Ok(true)` if CLI handled execution, `Ok(false)` to launch the GUI.
pub fn try_run_cli(args: &[String]) -> Result<bool, String> {
    if args.len() <= 1 {
        return Ok(false);
    }

    match args[1].as_str() {
        "-h" | "--help" | "help" => {
            print_usage(&args[0]);
            Ok(true)
        }
        "extract" => {
            run_extract_cli(&args[2..])?;
            Ok(true)
        }
        "convert" => {
            run_convert_cli(&args[2..])?;
            Ok(true)
        }
        "firmware" => {
            run_firmware_cli(&args[2..])?;
            Ok(true)
        }
        other => Err(format!(
            "Unknown subcommand '{other}'. Run `{} --help` for usage.",
            args[0]
        )),
    }
}

fn print_usage(bin: &str) {
    println!(
        "nx-extractor-rs v{} — CLI & GUI\n\
         \n\
         Usage:\n\
           {bin}                               Launch GUI\n\
           {bin} extract [OPTIONS]             Extract ExeFS/RomFS/Control/DLC\n\
           {bin} convert [OPTIONS] <FILES...>  Convert between NSP/NSZ/NUP/NX\n\
           {bin} firmware [OPTIONS] <FILES...> Patch firmware keygen / RSV\n\
         \n\
         Extract options:\n\
           --prod-keys <PATH>   Path to prod.keys\n\
           --title-keys <PATH>  Path to title.keys (optional)\n\
           --base <PATH>        Base game file (NSP/NSZ/XCI/XCZ/NUP/NX)\n\
           --update <PATH>      Update file (NSP/NSZ/XCI/XCZ)\n\
           --dlc <PATH>         DLC file (repeatable)\n\
           --out <DIR>          Output directory (required)\n\
           --only <PARTS>       Extract only comma-separated parts: exefs,romfs,nacp,dlc\n\
           --filter <PATTERN>   Extract only matching paths/globs (repeatable, e.g. Actor/,*.npdm)\n\
           --no-exefs           Skip ExeFS\n\
           --no-romfs           Skip RomFS\n\
           --no-nacp            Skip control.nacp + icons\n\
           --no-dlc             Skip DLC RomFS\n",
        env!("CARGO_PKG_VERSION")
    );
}

fn next_arg<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i)
        .map(String::as_str)
        .ok_or_else(|| format!("Missing value for {flag}"))
}

fn run_extract_cli(args: &[String]) -> Result<(), String> {
    let mut prod_keys = None;
    let mut title_keys = None;
    let mut base_file = None;
    let mut update_file = None;
    let mut dlc_files = Vec::new();
    let mut output_dir = None;
    let mut exefs = true;
    let mut romfs = true;
    let mut nacp = true;
    let mut dlc_romfs = true;
    let mut path_filters = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prod-keys" => {
                prod_keys = Some(PathBuf::from(next_arg(args, &mut i, "--prod-keys")?))
            }
            "--title-keys" => {
                title_keys = Some(PathBuf::from(next_arg(args, &mut i, "--title-keys")?))
            }
            "--base" => base_file = Some(PathBuf::from(next_arg(args, &mut i, "--base")?)),
            "--update" => update_file = Some(PathBuf::from(next_arg(args, &mut i, "--update")?)),
            "--dlc" => dlc_files.push(PathBuf::from(next_arg(args, &mut i, "--dlc")?)),
            "--out" => output_dir = Some(PathBuf::from(next_arg(args, &mut i, "--out")?)),
            "--only" => {
                let parts = next_arg(args, &mut i, "--only")?;
                exefs = false;
                romfs = false;
                nacp = false;
                dlc_romfs = false;
                for part in parts.split(',').map(|s| s.trim().to_ascii_lowercase()) {
                    match part.as_str() {
                        "exefs" => exefs = true,
                        "romfs" => romfs = true,
                        "nacp" | "control" => nacp = true,
                        "dlc" => dlc_romfs = true,
                        "" => {}
                        other => {
                            return Err(format!(
                                "Invalid --only component '{other}' (expected exefs, romfs, nacp, dlc)"
                            ));
                        }
                    }
                }
            }
            "--filter" => {
                path_filters.push(next_arg(args, &mut i, "--filter")?.to_owned());
            }
            "--no-exefs" => exefs = false,
            "--no-romfs" => romfs = false,
            "--no-nacp" => nacp = false,
            "--no-dlc" => dlc_romfs = false,
            other => return Err(format!("Unknown option for extract: {other}")),
        }
        i += 1;
    }

    let output_dir = output_dir.ok_or_else(|| "--out <DIR> is required".to_owned())?;
    let opts = ExtractOptions {
        prod_keys,
        title_keys,
        output_dir,
        base_file,
        update_file,
        dlc_files,
        exefs,
        romfs,
        nacp,
        dlc_romfs,
        path_filters,
        lang: Language::En,
    };

    let reporter = StdoutReporter::new();
    run_extract(&opts, &reporter).map_err(|e| e.to_string())
}

fn run_convert_cli(args: &[String]) -> Result<(), String> {
    let mut prod_keys = None;
    let mut title_keys = None;
    let mut output_dir = None;
    let mut target = ConvertTarget::Nsp;
    let mut zstd_level = 18;
    let mut inputs = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prod-keys" => {
                prod_keys = Some(PathBuf::from(next_arg(args, &mut i, "--prod-keys")?))
            }
            "--title-keys" => {
                title_keys = Some(PathBuf::from(next_arg(args, &mut i, "--title-keys")?))
            }
            "--out" => output_dir = Some(PathBuf::from(next_arg(args, &mut i, "--out")?)),
            "--to" => {
                let v = next_arg(args, &mut i, "--to")?;
                target = match v.to_ascii_lowercase().as_str() {
                    "nsp" => ConvertTarget::Nsp,
                    "nsz" => ConvertTarget::Nsz,
                    "nup" => ConvertTarget::Nup,
                    "nx" => ConvertTarget::Nx,
                    _ => {
                        return Err(format!(
                            "Invalid --to target '{v}' (expected nsp|nsz|nup|nx)"
                        ));
                    }
                };
            }
            "--level" => {
                let v = next_arg(args, &mut i, "--level")?;
                zstd_level = v
                    .parse::<i32>()
                    .map_err(|_| format!("Invalid zstd level: {v}"))?;
            }
            other if other.starts_with('-') => {
                return Err(format!("Unknown option for convert: {other}"));
            }
            path => inputs.push(PathBuf::from(path)),
        }
        i += 1;
    }

    let output_dir = output_dir.ok_or_else(|| "--out <DIR> is required".to_owned())?;
    let opts = ConvertOptions {
        prod_keys,
        title_keys,
        output_dir,
        target,
        zstd_level,
        lang: Language::En,
    };
    let reporter = StdoutReporter::new();
    for input in &inputs {
        convert_item(input, &opts, &reporter).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn run_firmware_cli(args: &[String]) -> Result<(), String> {
    let mut prod_keys = None;
    let mut title_keys = None;
    let mut output_dir = None;
    let mut target_key_gen = 11u8;
    let mut patch_rsv = true;
    let mut inputs = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--prod-keys" => {
                prod_keys = Some(PathBuf::from(next_arg(args, &mut i, "--prod-keys")?))
            }
            "--title-keys" => {
                title_keys = Some(PathBuf::from(next_arg(args, &mut i, "--title-keys")?))
            }
            "--out" => output_dir = Some(PathBuf::from(next_arg(args, &mut i, "--out")?)),
            "--keygen" => {
                let v = next_arg(args, &mut i, "--keygen")?;
                target_key_gen = v
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid keygen: {v}"))?;
            }
            "--no-rsv" => patch_rsv = false,
            other if other.starts_with('-') => {
                return Err(format!("Unknown option for firmware: {other}"));
            }
            path => inputs.push(PathBuf::from(path)),
        }
        i += 1;
    }

    let prod_keys = prod_keys.ok_or_else(|| "--prod-keys <PATH> is required".to_owned())?;
    let output_dir = output_dir.ok_or_else(|| "--out <DIR> is required".to_owned())?;
    let opts = FirmwarePatchOptions {
        prod_keys,
        title_keys,
        output_dir,
        target_key_gen,
        patch_required_system_version: patch_rsv,
        lang: Language::En,
    };
    let reporter = StdoutReporter::new();
    for input in &inputs {
        patch_firmware_file(input, &opts, &reporter).map_err(|e| e.to_string())?;
    }
    Ok(())
}

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::core::nup::{KIND_ADDON, KIND_BASE, NupPackage, NupWriter, detect_nup_sources};
use crate::core::{CoreError, CoreResult, TaskReporter};
use crate::lang::Language;

pub fn is_nx(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("nx"))
}

pub fn platform_for(title_id: u64) -> &'static str {
    if (title_id >> 56) == 0x04 {
        "switch2"
    } else {
        "switch1"
    }
}

/// Run an `nxconvert` command in-process using the statically linked `nxformat-packer` Rust crate.
/// Works identically across Windows, Linux, and macOS with zero external DLL/dylib/so files.
pub fn run(
    args: &[String],
    with_progress: bool,
    _lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let mut full_args: Vec<String> = args.to_vec();
    if with_progress && !full_args.iter().any(|a| a == "--frontend") {
        full_args.push("--frontend".to_owned());
    }

    // Bridge `nxformat_packer::cli::Sink` (which requires `'static`) to `&dyn TaskReporter`
    // using a scoped thread-safe channel drained while `cli::run` executes.
    let (tx, rx) = std::sync::mpsc::channel::<(bool, String)>();
    let tx = Arc::new(Mutex::new(Some(tx)));

    let sink_tx = Arc::clone(&tx);
    let sink: nxformat_packer::cli::Sink = Arc::new(move |is_error: bool, line: &str| {
        if let Ok(guard) = sink_tx.lock()
            && let Some(sender) = guard.as_ref()
        {
            let _ = sender.send((is_error, line.to_owned()));
        }
    });

    let handle = std::thread::spawn(move || {
        let res =
            nxformat_packer::cli::run(full_args, Some(sink), None).map_err(|err| err.to_string());
        // Drop sender so the receiver loop terminates cleanly.
        if let Ok(mut guard) = tx.lock() {
            *guard = None;
        }
        res
    });

    let mut total = 0u64;
    while let Ok((is_error, line)) = rx.recv() {
        if let Some(rest) = line.strip_prefix("@TOTAL\t") {
            if let Some(tok) = rest.split('\t').next()
                && let Ok(t) = tok.parse::<u64>()
            {
                total = total.saturating_add(t);
                reporter.set_total(total);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("@PROGRESS\t") {
            if let Some(tok) = rest.split('\t').next()
                && let Ok(p) = tok.parse::<u64>()
            {
                reporter.report(p);
            }
            continue;
        }
        if line.starts_with('@') || line.starts_with("elapsed_s=") {
            continue;
        }
        let prefix = if is_error { "  [!] " } else { "  " };
        reporter.log(&format!("{prefix}{line}"));
    }

    let result = handle
        .join()
        .map_err(|_| CoreError::Message("nxformat worker thread panicked".into()))?;
    result.map_err(|err| CoreError::Message(format!("nxformat: {err}")))
}

pub fn from_nup(
    nup: &Path,
    output: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let pkg = NupPackage::open(nup, lang)?;
    let title = pkg
        .titles
        .iter()
        .find(|t| t.kind == KIND_BASE)
        .or_else(|| pkg.titles.iter().find(|t| t.kind != KIND_ADDON))
        .or_else(|| pkg.titles.first())
        .ok_or_else(|| CoreError::Message(lang.t("badNup").into()))?;
    let plat = platform_for(title.id).to_owned();
    drop(pkg);

    let args = vec![
        "pack-nup".to_owned(),
        nup.to_string_lossy().into_owned(),
        output.to_string_lossy().into_owned(),
        "--platform".to_owned(),
        plat,
        "--no-trail".to_owned(),
    ];
    run(&args, true, lang, reporter)
}

pub fn from_folder(
    folder: &Path,
    output: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let temp = PathBuf::from(format!("{}.tmp.nup", output.display()));
    let res = (|| -> CoreResult<()> {
        let sources = detect_nup_sources(folder, lang)?;
        let mut writer = NupWriter::new(lang);
        writer.compress = false;
        writer.write(&sources, &temp, reporter)?;
        from_nup(&temp, output, lang, reporter)
    })();
    let _ = fs::remove_file(&temp);
    res
}

pub fn extract(
    nx: &Path,
    folder: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let args = vec![
        "extract".to_owned(),
        nx.to_string_lossy().into_owned(),
        folder.to_string_lossy().into_owned(),
        "--no-restore".to_owned(),
    ];
    run(&args, true, lang, reporter)
}

pub fn verify(nx: &Path, lang: Language, reporter: &dyn TaskReporter) -> CoreResult<()> {
    let args = vec!["verify".to_owned(), nx.to_string_lossy().into_owned()];
    run(&args, false, lang, reporter)
}

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=app.ico");

    #[cfg(target_os = "windows")]
    {
        if Path::new("app.ico").exists() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("app.ico");
            if let Err(err) = res.compile() {
                println!("cargo:warning=Could not embed Windows icon: {err}");
            }
        }
    }

    let _ = Path::new("app.ico");
}

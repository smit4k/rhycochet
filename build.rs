//! Gives the program its icon on Windows.

fn main() {
    const ICON: &str = "assets/logo/rhycochet.ico";
    println!("cargo::rerun-if-changed={ICON}");
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let result = winresource::WindowsResource::new().set_icon(ICON).compile();
        if let Err(error) = result {
            // It works just as well without one.
            println!("cargo::warning=could not add the icon: {error}");
        }
    }
}

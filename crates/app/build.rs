// Compile l'interface Slint et embarque l'icône dans l'exécutable Windows.
fn main() {
    let config = slint_build::CompilerConfiguration::new().embed_resources(slint_build::EmbedResourcesKind::EmbedFiles);
    slint_build::compile_with_config("ui/app.slint", config).expect("interface Slint");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/app-icon.ico");
        resource.set("ProductName", "OBSControl");
        resource.set("FileDescription", "OBSControl");
        resource.set("LegalCopyright", "GPL-3.0-or-later");
        if let Err(error) = resource.compile() {
            println!("cargo:warning=icône Windows non intégrée : {error}");
        }
    }
}

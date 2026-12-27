fn main() {
    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Killswitch");
        res.set("FileDescription", "Killswitch Dev Port & Process Killer");
        res.set("CompanyName", "Aakarsh Goyal");
        res.set("LegalCopyright", "© 2026 Aakarsh Goyal");
        let _ = res.compile();
    }
}

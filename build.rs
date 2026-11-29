fn main() {
    println!("cargo:rerun-if-changed=assets/logo/zenrpc.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo/zenrpc.ico");
        res.set("ProductName", "ZenRPC");
        res.set("FileDescription", "ZenRPC — Discord Rich Presence Utility");
        if let Err(err) = res.compile() {
            panic!("failed to compile Windows icon resource: {err}");
        }
    }
}

//! Windows'ta .exe dosyasına simge ve sürüm bilgisi gömer.
fn main() {
    println!("cargo:rerun-if-changed=../assets/ikon/lab-kilit.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../assets/ikon/lab-kilit.ico");
    res.set("ProductName", "Lab Kilit");
    res.set("FileDescription", "Lab Kilit - Öğrenci istemcisi");
    res.set("LegalCopyright", "MIT Lisansı");
    // Kaynak derleyici (rc.exe) bulunamazsa derleme durmasın; yalnızca simgesiz .exe üretilir.
    if let Err(e) = res.compile() {
        println!("cargo:warning=Windows simgesi eklenemedi: {e}");
    }
}

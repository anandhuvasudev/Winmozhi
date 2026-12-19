fn main() {
    slint_build::compile("ui/settings.slint").expect("Slint compilation failed");

    if cfg!(target_os = "windows") {
        let mut res = winresource::WindowsResource::new();
        let icon_path = std::path::Path::new("../../assets/WindowIcon.ico");
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        res.set("ProductName", "Winmozhi");
        res.set("FileDescription", "Winmozhi Manglish to Malayalam Keyboard");
        res.set_manifest(
            r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3">
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </asmv3:windowsSettings>
  </asmv3:application>
</assembly>
"#,
        );
        res.compile().expect("Failed to compile Windows resources");
    }
}
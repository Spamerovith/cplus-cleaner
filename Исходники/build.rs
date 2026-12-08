use std::path::PathBuf;

include!("src/icon_art.rs");

fn main() {
    println!("cargo:rerun-if-changed=src/icon_art.rs");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CPLUS_TEST_ASINVOKER");
    let level = if std::env::var("CPLUS_TEST_ASINVOKER").is_ok() { "asInvoker" } else { "requireAdministrator" };

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());

    // --- иконка .ico (32-бит BMP-записи) ---
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let mut images: Vec<Vec<u8>> = Vec::new();
    for &sz in &sizes {
        let rgba = icon_rgba(sz);
        let mut bmp = Vec::new();
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(sz as i32).to_le_bytes());
        bmp.extend_from_slice(&((sz * 2) as i32).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        let mask_row = ((sz + 31) / 32) * 4;
        let img_size = sz * sz * 4 + mask_row * sz;
        bmp.extend_from_slice(&img_size.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 16]);
        for y in (0..sz).rev() {
            for x in 0..sz {
                let i = ((y * sz + x) * 4) as usize;
                bmp.extend_from_slice(&[rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
            }
        }
        bmp.extend(std::iter::repeat(0u8).take((mask_row * sz) as usize));
        images.push(bmp);
    }
    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (i, &sz) in sizes.iter().enumerate() {
        let b = if sz >= 256 { 0u8 } else { sz as u8 };
        ico.extend_from_slice(&[b, b, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += images[i].len() as u32;
    }
    for img in &images {
        ico.extend_from_slice(img);
    }
    let ico_path = out.join("app.ico");
    std::fs::write(&ico_path, ico).unwrap();

    // --- манифест: права администратора, DPI ---
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="CPlus.Cleaner" version="1.0.0.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="LEVEL" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>
"#;
    let manifest = manifest.replace("LEVEL", level);
    let man_path = out.join("app.manifest");
    std::fs::write(&man_path, manifest).unwrap();

    let esc = |p: &PathBuf| p.display().to_string().replace('\\', "\\\\");
    let rc = format!(
        "1 ICON \"{}\"\n1 24 \"{}\"\n\
1 VERSIONINFO\nFILEVERSION 1,0,0,0\nPRODUCTVERSION 1,0,0,0\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  BLOCK \"041904B0\"\n  BEGIN\n   VALUE \"FileDescription\", \"C+ Cleaner\"\n   VALUE \"ProductName\", \"C+ Cleaner\"\n   VALUE \"FileVersion\", \"1.0.0\"\n   VALUE \"ProductVersion\", \"1.0.0\"\n  END\n END\n BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x419, 1200\n END\nEND\n",
        esc(&ico_path),
        esc(&man_path)
    );
    let rc_path = out.join("app.rc");
    std::fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .unwrap();
    println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
}

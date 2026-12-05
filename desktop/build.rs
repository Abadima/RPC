//! Links a Windows resource file into the exe: version information, a manifest,
//! and the icon. Several antivirus scanners flagged 1.0.2, which had none. The
//! `.res` is written here, so no resource compiler is needed. It does not
//! replace a signature: the Publisher Windows shows comes only from one.
//!
//! Also takes the Universal C Runtime from Windows (a hybrid CRT) rather than
//! linking it in.

use std::env;
use std::fs;
use std::path::PathBuf;

/// English (US).
const LANGUAGE: u16 = 0x0409;
/// UTF-16.
const CODE_PAGE: u16 = 1200;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

/// Sizes of `assets/tray-N.rgba`; `platform/windows/tray.rs` has the command that makes them.
const ICON_SIZES: [u32; 3] = [16, 32, 48];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    for size in ICON_SIZES {
        println!("cargo:rerun-if-changed=assets/tray-{size}.rgba");
    }
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }
    let out =
        PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("parousia.res");
    fs::write(&out, resources()).expect("the resource file can be written");
    println!("cargo:rustc-link-arg-bins={}", out.display());
    // Fills in the PE checksum, otherwise 0.
    println!("cargo:rustc-link-arg-bins=/RELEASE");
    // `libcmt` pulls in the static `libucrt`; `ucrt.lib` imports it from Windows instead.
    let features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    if features.split(',').any(|feature| feature == "crt-static") {
        println!("cargo:rustc-link-arg-bins=/NODEFAULTLIB:libucrt.lib");
        println!("cargo:rustc-link-arg-bins=/DEFAULTLIB:ucrt.lib");
    }
}

fn version_part(name: &str) -> u16 {
    env::var(name)
        .ok()
        .and_then(|part| part.parse().ok())
        .unwrap_or_else(|| panic!("{name} is a number up to 65535"))
}

fn resources() -> Vec<u8> {
    let version = [
        version_part("CARGO_PKG_VERSION_MAJOR"),
        version_part("CARGO_PKG_VERSION_MINOR"),
        version_part("CARGO_PKG_VERSION_PATCH"),
    ];
    // A `.res` starts with an empty entry.
    let mut res = Vec::new();
    entry(&mut res, 0, 0, 0, 0, &[]);
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes());
    group.extend((ICON_SIZES.len() as u16).to_le_bytes());
    for (index, size) in ICON_SIZES.into_iter().enumerate() {
        let id = index as u16 + 1;
        let path = format!("assets/tray-{size}.rgba");
        let rgba = fs::read(&path).unwrap_or_else(|err| panic!("can't read {path}: {err}"));
        let image = icon_image(&rgba, size);
        group.extend([size as u8, size as u8, 0, 0]);
        group.extend(1u16.to_le_bytes());
        group.extend(32u16.to_le_bytes());
        group.extend((image.len() as u32).to_le_bytes());
        group.extend(id.to_le_bytes());
        entry(&mut res, RT_ICON, id, 0x1010, LANGUAGE, &image);
    }
    entry(&mut res, RT_GROUP_ICON, 1, 0x1030, LANGUAGE, &group);
    entry(
        &mut res,
        RT_VERSION,
        1,
        0x0030,
        LANGUAGE,
        &version_info(version),
    );
    entry(
        &mut res,
        RT_MANIFEST,
        1,
        0x0030,
        LANGUAGE,
        manifest(version).as_bytes(),
    );
    res
}

/// One resource: header, then data, each padded to 32 bits.
fn entry(res: &mut Vec<u8>, kind: u16, id: u16, flags: u16, language: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    res.extend([0xFF, 0xFF]);
    res.extend(kind.to_le_bytes());
    res.extend([0xFF, 0xFF]);
    res.extend(id.to_le_bytes());
    res.extend(0u32.to_le_bytes());
    res.extend(flags.to_le_bytes());
    res.extend(language.to_le_bytes());
    res.extend(0u32.to_le_bytes());
    res.extend(0u32.to_le_bytes());
    res.extend(data);
    pad(res);
}

fn pad(data: &mut Vec<u8>) {
    data.resize(data.len().next_multiple_of(4), 0);
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// A 32-bit icon as `.ico` stores it: header, bottom-up BGRA pixels, then a transparency mask.
fn icon_image(rgba: &[u8], size: u32) -> Vec<u8> {
    let side = size as usize;
    assert_eq!(rgba.len(), side * side * 4, "a {size}x{size} RGBA image");
    let mask_row = (side.div_ceil(32)) * 4;
    let pixels = side * side * 4;
    let mut image = Vec::with_capacity(40 + pixels + mask_row * side);
    image.extend(40u32.to_le_bytes());
    image.extend((size as i32).to_le_bytes());
    // Pixels and mask together.
    image.extend((size as i32 * 2).to_le_bytes());
    image.extend(1u16.to_le_bytes());
    image.extend(32u16.to_le_bytes());
    image.extend(0u32.to_le_bytes());
    image.extend(((pixels + mask_row * side) as u32).to_le_bytes());
    image.extend([0u8; 16]);
    let rows: Vec<&[u8]> = rgba.chunks_exact(side * 4).rev().collect();
    for row in &rows {
        for [r, g, b, a] in row.as_chunks::<4>().0 {
            image.extend([*b, *g, *r, *a]);
        }
    }
    for row in &rows {
        let mut mask = vec![0u8; mask_row];
        for (x, [.., alpha]) in row.as_chunks::<4>().0.iter().enumerate() {
            if *alpha == 0 {
                mask[x / 8] |= 0x80 >> (x % 8);
            }
        }
        image.extend(mask);
    }
    image
}

enum Value<'a> {
    None,
    Binary(&'a [u8]),
    Text(&'a str),
}

/// One node of a version resource: lengths, text flag, key, value, children, each 32-bit aligned.
fn node(key: &str, value: Value, children: &[Vec<u8>]) -> Vec<u8> {
    let mut node = vec![0u8; 6];
    node.extend(wide(key));
    pad(&mut node);
    let (value_length, text) = match value {
        Value::None => (0, true),
        Value::Binary(bytes) => {
            node.extend(bytes);
            (bytes.len(), false)
        }
        Value::Text(text) => {
            let text = wide(text);
            node.extend(&text);
            (text.len() / 2, true)
        }
    };
    for child in children {
        pad(&mut node);
        node.extend(child);
    }
    let length = u16::try_from(node.len()).expect("a version resource node fits in 64 KiB");
    node[0..2].copy_from_slice(&length.to_le_bytes());
    node[2..4].copy_from_slice(&(value_length as u16).to_le_bytes());
    node[4..6].copy_from_slice(&u16::from(text).to_le_bytes());
    node
}

fn version_info([major, minor, patch]: [u16; 3]) -> Vec<u8> {
    let high = u32::from(major) << 16 | u32::from(minor);
    let low = u32::from(patch) << 16;
    let prerelease = !env::var("CARGO_PKG_VERSION_PRE")
        .unwrap_or_default()
        .is_empty();
    let fixed: Vec<u8> = [
        0xFEEF_04BD, // signature
        0x0001_0000, // structure version
        high,        // file version
        low,
        high, // product version
        low,
        0x3F, // which flags are meaningful
        if prerelease { 0x2 } else { 0 },
        0x0004_0004, // VOS_NT_WINDOWS32
        0x1,         // VFT_APP
        0,           // subtype
        0,           // date
        0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let version = env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Abadima"),
        ("FileDescription", "Parousia Desktop"),
        ("FileVersion", version.as_str()),
        ("InternalName", "Parousia-Desktop"),
        (
            "LegalCopyright",
            "Copyright Abadima and Parousia contributors. Apache License 2.0.",
        ),
        ("OriginalFilename", "Parousia-Desktop.exe"),
        ("ProductName", "Parousia Desktop"),
        ("ProductVersion", version.as_str()),
    ]
    .into_iter()
    .map(|(key, value)| node(key, Value::Text(value), &[]))
    .collect();
    let table = format!("{LANGUAGE:04X}{CODE_PAGE:04X}");
    let string_info = node(
        "StringFileInfo",
        Value::None,
        &[node(&table, Value::None, &strings)],
    );
    let translation = [LANGUAGE.to_le_bytes(), CODE_PAGE.to_le_bytes()].concat();
    let var_info = node(
        "VarFileInfo",
        Value::None,
        &[node("Translation", Value::Binary(&translation), &[])],
    );
    node(
        "VS_VERSION_INFO",
        Value::Binary(&fixed),
        &[string_info, var_info],
    )
}

/// Runs as the invoking user, declares Windows 10/11, per-monitor DPI, themed controls.
fn manifest([major, minor, patch]: [u16; 3]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Parousia.Desktop" version="{major}.{minor}.{patch}.0"/>
  <description>Parousia Desktop</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#
    )
}

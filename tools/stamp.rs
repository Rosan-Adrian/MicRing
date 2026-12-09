// Puts the icon, the application manifest and the version info into an EXE, with Windows' own UpdateResource.
// The GNU toolchain has no resource compiler, so build.cmd runs this after `cargo build`.
//   stamp <exe> <icon.ico> <app.manifest> <version x.y.z>

use windows_sys::Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, UpdateResourceW};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("stamp <exe> <icon.ico> <app.manifest> <version>");
        std::process::exit(2);
    }
    let ico = std::fs::read(&args[2]).expect("icon");
    let manifest = std::fs::read(&args[3]).expect("manifest");
    let version: Vec<u16> = args[4].split('.').map(|p| p.parse().unwrap_or(0)).chain(std::iter::repeat(0)).take(4).collect();

    unsafe {
        let exe = wide(&args[1]);
        let h = BeginUpdateResourceW(exe.as_ptr(), 0);
        if h.is_null() {
            eprintln!("cannot open {}", args[1]);
            std::process::exit(1);
        }
        let put = |kind: u16, id: u16, lang: u16, data: &[u8]| {
            if UpdateResourceW(h, kind as usize as _, id as usize as _, lang, data.as_ptr() as _, data.len() as u32) == 0 {
                eprintln!("UpdateResource {} {} failed", kind, id);
                std::process::exit(1);
            }
        };

        // Icons: one RT_ICON per picture in the .ico, and the RT_GROUP_ICON that lists them.
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        let mut group = vec![0u8, 0, 1, 0];
        group.extend_from_slice(&(count as u16).to_le_bytes());
        for i in 0..count {
            let e = &ico[6 + i * 16..6 + (i + 1) * 16];
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let offset = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            put(RT_ICON, (i + 1) as u16, 0, &ico[offset..offset + size]);
            group.extend_from_slice(&e[0..12]); // width, height, colours, reserved, planes, bit count, size
            group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
        }
        put(RT_GROUP_ICON, 1, 0, &group);
        put(RT_MANIFEST, 1, 0, &manifest);
        put(RT_VERSION, 1, 0x0409, &version_info(&version, &args[4]));

        if EndUpdateResourceW(h, 0) == 0 {
            eprintln!("EndUpdateResource failed");
            std::process::exit(1);
        }
    }
    println!("stamped {}", args[1]);
}

fn pad4(b: &mut Vec<u8>) {
    while b.len() % 4 != 0 {
        b.push(0);
    }
}

/// One VS_VERSIONINFO block: wLength, wValueLength, wType, key, value, children, each 32-bit aligned.
fn node(key: &str, kind: u16, value: &[u8], value_len: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; 6];
    b[2..4].copy_from_slice(&value_len.to_le_bytes());
    b[4..6].copy_from_slice(&kind.to_le_bytes());
    for c in wide(key) {
        b.extend_from_slice(&c.to_le_bytes());
    }
    pad4(&mut b);
    b.extend_from_slice(value);
    for child in children {
        pad4(&mut b);
        b.extend_from_slice(child);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn string(key: &str, text: &str) -> Vec<u8> {
    let w = wide(text);
    let bytes: Vec<u8> = w.iter().flat_map(|c| c.to_le_bytes()).collect();
    node(key, 1, &bytes, w.len() as u16, &[])
}

fn version_info(v: &[u16], text: &str) -> Vec<u8> {
    let ms = ((v[0] as u32) << 16) | v[1] as u32;
    let ls = ((v[2] as u32) << 16) | v[3] as u32;
    let fixed: Vec<u32> = vec![0xFEEF04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0];
    let fixed_bytes: Vec<u8> = fixed.iter().flat_map(|d| d.to_le_bytes()).collect();
    let full = format!("{}.0", text);
    let table = node(
        "040904B0",
        1,
        &[],
        0,
        &[
            string("CompanyName", "Rosan-Adrian"),
            string("FileDescription", "MicRing"),
            string("FileVersion", &full),
            string("InternalName", "MicRing"),
            string("LegalCopyright", "MIT License, Rosan-Adrian"),
            string("OriginalFilename", "MicRing.exe"),
            string("ProductName", "MicRing"),
            string("ProductVersion", text),
            string("Comments", "Shows your Discord voice state (muted, deafened, speaking) next to the taskbar clock"),
        ],
    );
    let strings = node("StringFileInfo", 1, &[], 0, &[table]);
    let translation = node("Translation", 0, &[0x09, 0x04, 0xB0, 0x04], 4, &[]);
    let vars = node("VarFileInfo", 1, &[], 0, &[translation]);
    node("VS_VERSION_INFO", 0, &fixed_bytes, fixed_bytes.len() as u16, &[strings, vars])
}

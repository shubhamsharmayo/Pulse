use std::{env, fs, path::PathBuf};

// Resource 1 is shared by Explorer, the taskbar and the window title bar.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes()); // HeaderSize, both identifiers are ordinal
    let flags = if kind == 0 { 0 } else { 0x1030 };
    for word in [0xffff, kind, 0xffff, id, 0, 0, flags, 0, 0, 0, 0, 0] {
        out.extend(word.to_le_bytes());
    }
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn main() {
    println!("cargo:rerun-if-changed=Pulse.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // MSVC and rust-lld accept .res. Stock GNU ld does not, so keep the GNU test harness portable.
    println!("cargo:rerun-if-env-changed=PULSE_LINKER");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && env::var("PULSE_LINKER").as_deref() != Ok("rust-lld")
    {
        return;
    }
    // Build a Windows .res directly so the GNU build needs no separate resource compiler.
    let ico = include_bytes!("Pulse.ico");
    assert_eq!(&ico[..4], &[0, 0, 1, 0]);
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = ico[..6].to_vec();
    let mut res = Vec::new();
    resource(&mut res, 0, 0, &[]); // null resource header
    for i in 0..count {
        let pos = 6 + usize::from(i) * 16;
        let entry = &ico[pos..pos + 16];
        let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
        resource(&mut res, RT_ICON, i + 1, &ico[offset..offset + size]);
        // A group entry addresses the image by ID instead of a file offset.
        group.extend(&entry[..12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, &group);
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("Pulse.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bin=optimizer-gui={}", path.display());
}

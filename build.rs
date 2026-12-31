use std::io::Write;
use std::path::Path;

fn main() {
    let out = std::env::var("OUT_DIR").unwrap();

    // Hyphenation patterns are only needed for one language at a time, so they are stored
    // compressed and unpacked on first use.
    println!("cargo:rerun-if-changed=assets/hyphen");
    let mut table = String::from("static PATTERNS: &[(&str, usize, &[u8])] = &[\n");
    let mut files: Vec<_> = std::fs::read_dir("assets/hyphen").unwrap().map(|e| e.unwrap().path()).filter(|p| p.file_stem().unwrap() != "LICENSES").collect();
    files.sort();
    for p in files {
        let raw = std::fs::read(&p).unwrap();
        let mut z = libdeflater::Compressor::new(libdeflater::CompressionLvl::best());
        let mut buf = vec![0; z.deflate_compress_bound(raw.len())];
        let n = z.deflate_compress(&raw, &mut buf).unwrap();
        let name = p.file_stem().unwrap().to_str().unwrap();
        let bin = Path::new(&out).join(format!("{name}.hyp"));
        std::fs::File::create(&bin).unwrap().write_all(&buf[..n]).unwrap();
        table += &format!("    (\"{name}\", {}, include_bytes!({:?})),\n", raw.len(), bin);
    }
    table += "];\n";
    std::fs::write(Path::new(&out).join("patterns.rs"), table).unwrap();

    // Loaded by Windows the first time one of their functions is called. Most sessions never
    // use the network, the MP3 decoder or the password store.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        // The empty test program for main.rs uses none of them, which is fine.
        println!("cargo:rustc-link-arg-bins=/IGNORE:4199");
        for d in ["winhttp", "bcrypt", "mfplat", "mfreadwrite", "shlwapi", "api-ms-win-shcore-stream-winrt-l1-1-0"] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{d}.dll");
        }
    }

    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    if let Ok(ico) = std::fs::read("assets/icon.ico") {
        let file = Path::new(&out).join("quire.res");
        std::fs::write(&file, res::build(&ico, &std::fs::read("assets/app.manifest").unwrap())).unwrap();
        println!("cargo:rustc-link-arg-bins={}", file.display());
        // The manifest above replaces the linker's default one.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
}

/// Write a compiled resource file by hand. The format is simple, and it saves everyone who
/// builds the project from needing a resource compiler.
mod res {
    fn pad(o: &mut Vec<u8>) {
        while !o.len().is_multiple_of(4) {
            o.push(0);
        }
    }

    fn entry(o: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
        pad(o);
        o.extend((data.len() as u32).to_le_bytes());
        o.extend(32u32.to_le_bytes());
        for v in [kind, id] {
            o.extend(0xFFFFu16.to_le_bytes());
            o.extend(v.to_le_bytes());
        }
        o.extend(0u32.to_le_bytes());
        o.extend(0x1030u16.to_le_bytes());
        o.extend(0x0409u16.to_le_bytes());
        o.extend([0u8; 8]);
        o.extend(data);
    }

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    /// A version block: length, value length, type, key, value, children.
    fn block(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut o = vec![0, 0];
        let n = if text { value.len() / 2 } else { value.len() };
        o.extend((n as u16).to_le_bytes());
        o.extend((text as u16).to_le_bytes());
        o.extend(wide(key));
        pad(&mut o);
        o.extend(value);
        for c in children {
            pad(&mut o);
            o.extend(c);
        }
        let n = o.len() as u16;
        o[..2].copy_from_slice(&n.to_le_bytes());
        o
    }

    fn version() -> Vec<u8> {
        let v = std::env::var("CARGO_PKG_VERSION").unwrap();
        let n: Vec<u32> = v.split(['.', '-']).take(3).map(|p| p.parse().unwrap_or(0)).collect();
        let (hi, lo) = (n[0] << 16 | n[1], n[2] << 16);
        let mut fixed = Vec::new();
        for d in [0xFEEF_04BDu32, 0x10000, hi, lo, hi, lo, 0x3F, 0, 0x40004, 1, 0, 0, 0] {
            fixed.extend(d.to_le_bytes());
        }
        let s = |k: &str, v: &str| block(k, &wide(v), true, &[]);
        let strings = block(
            "040904B0",
            &[],
            true,
            &[
                s("CompanyName", "teddycitrus"),
                s("FileDescription", "Quire"),
                s("FileVersion", &v),
                s("InternalName", "quire"),
                s("LegalCopyright", "Copyright (c) teddycitrus. MIT License."),
                s("OriginalFilename", "quire.exe"),
                s("ProductName", "Quire"),
                s("ProductVersion", &v),
            ],
        );
        let table = block("StringFileInfo", &[], true, &[strings]);
        let var = block("VarFileInfo", &[], true, &[block("Translation", &[0x09, 0x04, 0xB0, 0x04], false, &[])]);
        block("VS_VERSION_INFO", &fixed, false, &[table, var])
    }

    pub fn build(ico: &[u8], manifest: &[u8]) -> Vec<u8> {
        let mut o = Vec::new();
        // Every resource file starts with an empty entry.
        o.extend([0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
        o.extend([0u8; 16]);
        let n = ico[4] as usize;
        let mut group = ico[..6].to_vec();
        for i in 0..n {
            let e = &ico[6 + i * 16..22 + i * 16];
            let u = |k: usize| u32::from_le_bytes(e[k..k + 4].try_into().unwrap()) as usize;
            entry(&mut o, 3, i as u16 + 1, &ico[u(12)..u(12) + u(8)]);
            group.extend(&e[..12]);
            group.extend((i as u16 + 1).to_le_bytes());
        }
        entry(&mut o, 14, 1, &group);
        entry(&mut o, 16, 1, &version());
        entry(&mut o, 24, 1, manifest);
        o
    }
}

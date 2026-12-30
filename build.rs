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
}

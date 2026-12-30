//! Natural voices that run on this PC: the Supertonic 3 model on the sherpa-onnx runtime.
//! Both are downloaded on request and loaded only while something is being read.

use super::player::Clip;
use crate::net;
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::time::Instant;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::*;
use windows::core::*;

struct Asset {
    url: &'static str,
    sha256: &'static str,
    size: u64,
    folder: &'static str,
}

const RUNTIME: Asset = Asset {
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-lib.tar.bz2",
    sha256: "895a0160132486804490370626028fc97eac9c2fa3fcf6284b838ebbe4d15050",
    size: 8_400_000,
    folder: "sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-lib",
};
const MODEL: Asset = Asset {
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
    sha256: "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
    size: 128_000_000,
    folder: "sherpa-onnx-supertonic-3-tts-int8-2026-05-11",
};
pub const DOWNLOAD_MB: u32 = 130;

/// Speaker number and what to call it.
pub const VOICES: [(u32, &str); 10] = [
    (0, "Female 1"),
    (1, "Female 2"),
    (2, "Female 3"),
    (3, "Female 4"),
    (4, "Female 5"),
    (5, "Male 1"),
    (6, "Male 2"),
    (7, "Male 3"),
    (8, "Male 4"),
    (9, "Male 5"),
];

const LANGS: [&str; 31] = [
    "en", "ko", "ja", "ar", "bg", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hi", "hr", "hu", "id", "it", "lt", "lv", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "vi",
];

pub fn dir(cache: &Path) -> PathBuf {
    cache.join("voices")
}

pub fn installed(cache: &Path) -> bool {
    let d = dir(cache);
    d.join(RUNTIME.folder).join(r"lib\sherpa-onnx-c-api.dll").exists() && d.join(MODEL.folder).join("voice.bin").exists()
}

pub fn remove(cache: &Path) -> std::io::Result<()> {
    std::fs::remove_dir_all(dir(cache))
}

/// Download, verify and unpack. `progress` gets 0 to 1 and may return false to cancel.
pub fn install(cache: &Path, mut progress: impl FnMut(f32) -> bool) -> std::result::Result<(), String> {
    let d = dir(cache);
    std::fs::create_dir_all(&d).map_err(|e| format!("The folder for voices could not be created: {e}"))?;
    let total = (RUNTIME.size + MODEL.size) as f32;
    let mut base = 0u64;
    for a in [&RUNTIME, &MODEL] {
        let z = d.join(a.folder.to_string() + ".tar.bz2");
        net::download(a.url, &z, a.sha256, |n, _| progress(((base + n) as f32 / total).min(0.97))).map_err(|e| format!("The voices could not be downloaded: {e}"))?;
        base += a.size;
        // Windows has shipped tar since 2018, and it understands bzip2.
        use std::os::windows::process::CommandExt;
        let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join(r"System32\tar.exe");
        let ok = std::process::Command::new(tar).arg("-xf").arg(&z).arg("-C").arg(&d).creation_flags(0x0800_0000).status().is_ok_and(|s| s.success());
        let _ = std::fs::remove_file(&z);
        if !ok {
            let _ = std::fs::remove_dir_all(d.join(a.folder));
            return Err("The voices could not be unpacked. Check that there is enough disk space.".into());
        }
    }
    progress(1.0);
    Ok(())
}

// The structures below mirror c-api.h of sherpa-onnx 2.0.4, the exact version downloaded
// above. They are plain data, so all zero means "not used".
type Str = *const c_char;

#[repr(C)]
struct Vits {
    a: [Str; 4],
    f: [f32; 3],
    d: Str,
}
#[repr(C)]
struct Matcha {
    a: [Str; 5],
    f: [f32; 2],
    d: Str,
}
#[repr(C)]
struct Kokoro {
    a: [Str; 4],
    f: f32,
    d: [Str; 3],
}
#[repr(C)]
struct Kitten {
    a: [Str; 4],
    f: f32,
    l: Str,
}
#[repr(C)]
struct Zipvoice {
    a: [Str; 6],
    f: [f32; 4],
}
#[repr(C)]
struct Pocket {
    a: [Str; 7],
    n: i32,
}
#[repr(C)]
struct Supertonic {
    duration_predictor: Str,
    text_encoder: Str,
    vector_estimator: Str,
    vocoder: Str,
    tts_json: Str,
    unicode_indexer: Str,
    voice_style: Str,
}
#[repr(C)]
struct Model {
    vits: Vits,
    num_threads: i32,
    debug: i32,
    provider: Str,
    matcha: Matcha,
    kokoro: Kokoro,
    kitten: Kitten,
    zipvoice: Zipvoice,
    pocket: Pocket,
    supertonic: Supertonic,
}
#[repr(C)]
struct Config {
    model: Model,
    rule_fsts: Str,
    max_num_sentences: i32,
    rule_fars: Str,
    silence_scale: f32,
}
#[repr(C)]
struct Generation {
    silence_scale: f32,
    speed: f32,
    sid: i32,
    reference_audio: *const f32,
    reference_audio_len: i32,
    reference_sample_rate: i32,
    reference_text: Str,
    num_steps: i32,
    extra: Str,
    phoneme_codepoints: *const i32,
    phoneme_codepoints_lens: *const i32,
    phoneme_codepoints_num_sentences: i32,
    tokens: *const Str,
    tokens_lens: *const i32,
    tokens_num_sentences: i32,
}
#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    rate: i32,
}
type Progress = unsafe extern "C" fn(*const f32, i32, f32, *mut c_void) -> i32;

pub struct Engine {
    lib: HMODULE,
    onnx: HMODULE,
    tts: *const c_void,
    destroy: unsafe extern "C" fn(*const c_void),
    generate: unsafe extern "C" fn(*const c_void, Str, *const Generation, Option<Progress>, *mut c_void) -> *const Audio,
    free: unsafe extern "C" fn(*const Audio),
    /// Seconds of work per second of speech, smoothed.
    pub cost: f32,
}

impl Engine {
    pub fn new(cache: &Path) -> std::result::Result<Engine, String> {
        let bad = |e: Error| format!("The natural voices could not be started: {}", e.message());
        let d = dir(cache);
        let lib = d.join(RUNTIME.folder).join("lib");
        let m = d.join(MODEL.folder);
        unsafe {
            // Loaded by full path. Windows has its own, older onnxruntime.dll.
            let onnx = LoadLibraryExW(&HSTRING::from(lib.join("onnxruntime.dll").as_path()), None, LOAD_WITH_ALTERED_SEARCH_PATH).map_err(bad)?;
            let h = LoadLibraryExW(&HSTRING::from(lib.join("sherpa-onnx-c-api.dll").as_path()), None, LOAD_WITH_ALTERED_SEARCH_PATH).map_err(bad)?;
            // SAFETY: signatures follow c-api.h of the pinned version.
            macro_rules! f {
                ($n:literal) => {
                    std::mem::transmute(GetProcAddress(h, s!($n)).ok_or("The natural voices are damaged. Remove and download them again.")?)
                };
            }
            let create: unsafe extern "C" fn(*const Config) -> *const c_void = f!("SherpaOnnxCreateOfflineTts");
            // The runtime reads paths as UTF-8.
            let p = |n: &str| CString::new(m.join(n).to_string_lossy().into_owned()).unwrap_or_default();
            let files = ["duration_predictor.int8.onnx", "text_encoder.int8.onnx", "vector_estimator.int8.onnx", "vocoder.int8.onnx", "tts.json", "unicode_indexer.bin", "voice.bin"].map(p);
            let mut c: Config = std::mem::zeroed();
            c.model.num_threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4)) as i32;
            c.model.provider = c"cpu".as_ptr();
            c.model.supertonic = Supertonic {
                duration_predictor: files[0].as_ptr(),
                text_encoder: files[1].as_ptr(),
                vector_estimator: files[2].as_ptr(),
                vocoder: files[3].as_ptr(),
                tts_json: files[4].as_ptr(),
                unicode_indexer: files[5].as_ptr(),
                voice_style: files[6].as_ptr(),
            };
            c.max_num_sentences = 1;
            c.silence_scale = 1.0;
            let tts = create(&c);
            if tts.is_null() {
                return Err("The natural voices are damaged. Remove and download them again.".into());
            }
            Ok(Engine {
                lib: h,
                onnx,
                tts,
                destroy: f!("SherpaOnnxDestroyOfflineTts"),
                generate: f!("SherpaOnnxOfflineTtsGenerateWithConfig"),
                free: f!("SherpaOnnxDestroyOfflineTtsGeneratedAudio"),
                cost: 0.0,
            })
        }
    }

    pub fn say(&mut self, sid: u32, text: &str, lang: &str) -> std::result::Result<Clip, String> {
        let t = CString::new(text.replace('\0', "")).unwrap_or_default();
        let l = lang.split('-').next().unwrap_or("");
        let l = if LANGS.contains(&l) { l } else { "en" };
        let extra = CString::new(format!("{{\"lang\":\"{l}\"}}")).unwrap_or_default();
        let started = Instant::now();
        unsafe {
            let mut g: Generation = std::mem::zeroed();
            g.silence_scale = 1.0;
            g.speed = 1.0;
            g.sid = sid as i32;
            // More steps sound better. Use them when this PC has the time.
            g.num_steps = if self.cost > 0.0 && self.cost < 0.3 { 8 } else { 5 };
            g.extra = extra.as_ptr();
            let a = (self.generate)(self.tts, t.as_ptr(), &g, None, std::ptr::null_mut());
            if a.is_null() || (*a).n <= 0 {
                return Err("The natural voice could not read this sentence.".into());
            }
            let mut c = Clip { rate: (*a).rate as u32, pcm: std::slice::from_raw_parts((*a).samples, (*a).n as usize).to_vec(), words: Vec::new() };
            (self.free)(a);
            let k = started.elapsed().as_secs_f32() / c.secs().max(0.2) * if g.num_steps == 8 { 0.7 } else { 1.0 };
            self.cost = if self.cost == 0.0 { k } else { self.cost * 0.7 + k * 0.3 };
            c.trim();
            c.guess_words(text);
            Ok(c)
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.tts);
            let _ = FreeLibrary(self.lib);
            let _ = FreeLibrary(self.onnx);
        }
    }
}

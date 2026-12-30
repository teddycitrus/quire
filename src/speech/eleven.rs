//! ElevenLabs voices, with the reader's own API key.

use super::player::Clip;
use crate::formats::epub::base64;
use crate::json::Json;
use crate::net;
use std::path::Path;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Security::Credentials::*;
use windows::core::*;

const HOST: &str = "https://api.elevenlabs.io";
const TARGET: PCWSTR = w!("Quire/ElevenLabs");

pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    /// US dollars per 1,000 characters, from the public price list.
    pub price: f32,
}
pub const MODELS: [ModelInfo; 2] = [ModelInfo { id: "eleven_flash_v2_5", label: "Cheaper", price: 0.05 }, ModelInfo { id: "eleven_multilingual_v2", label: "Richer", price: 0.10 }];

pub fn model(id: &str) -> &'static ModelInfo {
    MODELS.iter().find(|m| m.id == id).unwrap_or(&MODELS[0])
}

/// The key lives in Windows Credential Manager, never in a settings file.
pub fn key() -> Option<String> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if CredReadW(TARGET, CRED_TYPE_GENERIC, None, &mut p).is_ok() {
            let c = &*p;
            let b = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
            CredFree(p.cast());
            return String::from_utf8(b).ok().filter(|k| !k.is_empty());
        }
    }
    std::env::var("ELEVENLABS_API_KEY").ok().filter(|k| !k.trim().is_empty())
}

pub fn set_key(k: &str) -> bool {
    let mut b = k.trim().as_bytes().to_vec();
    let c = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(TARGET.0.cast_mut()),
        CredentialBlobSize: b.len() as u32,
        CredentialBlob: b.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&c, 0).is_ok() }
}

pub fn forget_key() {
    unsafe {
        let _ = CredDeleteW(TARGET, CRED_TYPE_GENERIC, None);
    }
}

fn host() -> String {
    // Lets tests run against a local server.
    std::env::var("QUIRE_ELEVENLABS_HOST").unwrap_or_else(|_| HOST.into())
}

fn explain(status: u32, body: &[u8]) -> String {
    let j = Json::parse(&String::from_utf8_lossy(body)).unwrap_or_default();
    let d = j.get("detail");
    let code = d.get("status").str().or(d.get("code").str()).unwrap_or("");
    let msg = d.get("message").str().unwrap_or("");
    match (status, code) {
        (_, "quota_exceeded") => "Your ElevenLabs credits have run out.".into(),
        (401, "missing_permissions") => "This ElevenLabs key is not allowed to do that. Give it access to Text to Speech and Voices.".into(),
        (401, _) => "ElevenLabs did not accept this key.".into(),
        (429, _) => "ElevenLabs is busy. Try again in a moment.".into(),
        _ if !msg.is_empty() => format!("ElevenLabs: {msg}"),
        _ => format!("ElevenLabs answered with error {status}."),
    }
}

fn call(method: &str, path: &str, key: &str, body: &str) -> std::result::Result<Vec<u8>, String> {
    // A line break in a pasted key would corrupt the request.
    if !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("ElevenLabs did not accept this key.".into());
    }
    let h = format!("xi-api-key: {key}\r\nContent-Type: application/json\r\n");
    let r = net::fetch(method, &format!("{}{path}", host()), &h, body.as_bytes()).map_err(|_| "ElevenLabs could not be reached. Check your internet connection.".to_string())?;
    if r.status == 200 { Ok(r.body) } else { Err(explain(r.status, &r.body)) }
}

pub fn voices(key: &str) -> std::result::Result<Vec<(String, String)>, String> {
    let b = call("GET", "/v2/voices?page_size=100&include_total_count=false", key, "")?;
    let j = Json::parse(&String::from_utf8_lossy(&b)).ok_or("ElevenLabs sent an answer that makes no sense.")?;
    let mut v: Vec<(String, String)> = j.get("voices").arr().iter().filter_map(|v| Some((v.get("voice_id").str()?.to_string(), v.get("name").str().unwrap_or("Unnamed").to_string()))).collect();
    v.sort_by_key(|v| v.1.to_lowercase());
    Ok(v)
}

/// Clips are kept on disk so nothing is ever paid for twice.
fn cached(dir: &Path, voice: &str, model: &str, text: &str) -> Option<std::path::PathBuf> {
    let mut h = net::Sha256::new()?;
    for p in [voice, model, text] {
        h.add(p.as_bytes());
        h.add(&[0]);
    }
    Some(dir.join("speech").join(h.finish() + ".clip"))
}

/// Keep the clip folder under a gigabyte, oldest first.
pub fn tidy(dir: &Path) {
    let Ok(d) = std::fs::read_dir(dir.join("speech")) else { return };
    let mut f: Vec<_> = d.flatten().filter_map(|e| e.metadata().ok().map(|m| (m.modified().ok(), m.len(), e.path()))).collect();
    let mut total: u64 = f.iter().map(|f| f.1).sum();
    if total < 1 << 30 {
        return;
    }
    f.sort();
    for (_, n, p) in f {
        if total < 800 << 20 {
            break;
        }
        if std::fs::remove_file(p).is_ok() {
            total -= n;
        }
    }
}

pub fn say(cache: &Path, key: &str, voice: &str, model: &str, text: &str, before: &str) -> std::result::Result<Clip, String> {
    let file = cached(cache, voice, model, text);
    if let Some(c) = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| unpack(&b)) {
        return Ok(c);
    }
    let mut j = vec![("text", text.into()), ("model_id", model.into())];
    if !before.is_empty() {
        // Context keeps the tone steady from one sentence to the next. It is not billed.
        j.push(("previous_text", before.into()));
    }
    let body = Json::Obj(j.into_iter().map(|(k, v)| (k.to_string(), v)).collect()).text();
    let b = call("POST", &format!("/v1/text-to-speech/{voice}/with-timestamps?output_format=mp3_44100_64"), key, &body)?;
    let j = Json::parse(&String::from_utf8_lossy(&b)).ok_or("ElevenLabs sent an answer that makes no sense.")?;
    let mp3 = base64(j.get("audio_base64").str().unwrap_or("").as_bytes());
    let a = j.get("alignment");
    let mut words = Vec::new();
    let mut at = 0u32;
    let mut inside = false;
    for (c, t) in a.get("characters").arr().iter().zip(a.get("character_start_times_seconds").arr()) {
        let c = c.str().unwrap_or("");
        let w = c.chars().all(|c| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}'));
        if w && !inside {
            words.push((t.num().unwrap_or(0.0) as f32, at));
        }
        inside = w;
        at += c.encode_utf16().count() as u32;
    }
    let mut out = Vec::with_capacity(mp3.len() + words.len() * 8 + 4);
    out.extend((words.len() as u32).to_le_bytes());
    for (t, p) in &words {
        out.extend(t.to_le_bytes());
        out.extend(p.to_le_bytes());
    }
    out.extend(&mp3);
    if let Some(f) = file {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, &out);
    }
    let mut c = unpack(&out).ok_or("ElevenLabs sent audio that could not be played.")?;
    if c.words.is_empty() {
        c.guess_words(text);
    }
    Ok(c)
}

fn unpack(b: &[u8]) -> Option<Clip> {
    let n = crate::file::u32le(b, 0);
    let mp3 = b.get(4 + n * 8..)?;
    let mut c = mp3_pcm(mp3).ok()?;
    c.words = b[4..4 + n * 8].as_chunks::<8>().0.iter().map(|w| (f32::from_le_bytes([w[0], w[1], w[2], w[3]]), u32::from_le_bytes([w[4], w[5], w[6], w[7]]))).collect();
    c.trim();
    Some(c)
}

/// Decode with the MP3 decoder built into Windows.
fn mp3_pcm(b: &[u8]) -> Result<Clip> {
    static START: std::sync::Once = std::sync::Once::new();
    unsafe {
        START.call_once(|| {
            let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        });
        let s = windows::Win32::UI::Shell::SHCreateMemStream(Some(b)).ok_or_else(Error::from_thread)?;
        let bs = MFCreateMFByteStreamOnStream(&s)?;
        let r = MFCreateSourceReaderFromByteStream(&bs, None)?;
        let first = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        r.SetCurrentMediaType(first, None, &t)?;
        let t = r.GetCurrentMediaType(first)?;
        let (rate, chans) = (t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1) as usize);
        let mut pcm = Vec::new();
        loop {
            let (mut flags, mut sample) = (0u32, None);
            r.ReadSample(first, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(s) = sample {
                let buf = s.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                buf.Lock(&mut p, None, Some(&mut n))?;
                let d = std::slice::from_raw_parts(p, n as usize);
                pcm.extend(d.chunks_exact(2 * chans).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0));
                buf.Unlock()?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        Ok(Clip { rate, pcm, words: Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors_are_explained() {
        let e = |s, b: &str| explain(s, b.as_bytes());
        assert!(e(401, r#"{"detail":{"status":"invalid_api_key","message":"Invalid API key"}}"#).contains("did not accept"));
        assert!(e(401, r#"{"detail":{"status":"quota_exceeded","message":"x"}}"#).contains("credits"));
        assert_eq!(e(422, r#"{"detail":{"message":"Too long"}}"#), "ElevenLabs: Too long");
        assert!(e(500, "oops").contains("500"));
    }
}

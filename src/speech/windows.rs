//! The voices that come with Windows. Free, instant and offline.

use super::player::Clip;
use crate::file::{u16le, u32le};
use windows::Media::Core::SpeechCue;
use windows::Media::SpeechSynthesis::*;
use windows::Storage::Streams::DataReader;
use windows::core::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub lang: String,
}

pub fn voices() -> Vec<Info> {
    let run = || -> Result<Vec<Info>> {
        let mut v = Vec::new();
        for i in SpeechSynthesizer::AllVoices()? {
            let name = i.DisplayName()?.to_string_lossy();
            v.push(Info { id: i.Id()?.to_string_lossy(), name: name.trim_start_matches("Microsoft ").to_string(), lang: i.Language()?.to_string_lossy().to_lowercase() });
        }
        Ok(v)
    };
    run().unwrap_or_default()
}

pub struct Engine {
    s: SpeechSynthesizer,
    voice: String,
}

impl Engine {
    pub fn new() -> Result<Engine> {
        let s = SpeechSynthesizer::new()?;
        s.Options()?.SetIncludeWordBoundaryMetadata(true)?;
        // Pauses are added by the player so that every engine sounds alike.
        let _ = s.Options()?.SetAppendedSilence(SpeechAppendedSilence::Min);
        Ok(Engine { s, voice: String::new() })
    }

    pub fn say(&mut self, voice: &str, text: &str) -> Result<Clip> {
        if self.voice != voice {
            for v in SpeechSynthesizer::AllVoices()? {
                if v.Id()? == voice {
                    self.s.SetVoice(&v)?;
                    self.voice = voice.into();
                }
            }
        }
        let st = self.s.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
        let n = st.Size()? as u32;
        let r = DataReader::CreateDataReader(&st.GetInputStreamAt(0)?)?;
        r.LoadAsync(n)?.join()?;
        let mut b = vec![0u8; n as usize];
        r.ReadBytes(&mut b)?;
        let mut c = wav(&b).ok_or_else(|| Error::from(windows::Win32::Foundation::E_FAIL))?;
        for t in st.TimedMetadataTracks()? {
            if t.Id()? != "SpeechWord" {
                continue;
            }
            for cue in t.Cues()? {
                let cue: SpeechCue = cue.cast()?;
                let at = cue.StartTime()?.duration as f32 / 1e7;
                if let Ok(p) = cue.StartPositionInInput().and_then(|p| p.Value()) {
                    c.words.push((at, p.max(0) as u32));
                }
            }
        }
        c.words.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(c)
    }
}

fn wav(b: &[u8]) -> Option<Clip> {
    let mut i = 12;
    let (mut rate, mut chans) = (0, 1);
    while i + 8 <= b.len() {
        let n = u32le(b, i + 4);
        match &b[i..i + 4] {
            b"fmt " => {
                chans = u16le(b, i + 10).max(1);
                rate = u32le(b, i + 12) as u32;
                if u16le(b, i + 22) != 16 {
                    return None;
                }
            }
            b"data" => {
                // The size can be missing when the header was written before the audio.
                let d = &b[i + 8..(i + 8 + n).min(b.len())];
                let pcm = d.chunks_exact(2 * chans).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0).collect();
                return Some(Clip { rate, pcm, words: Vec::new() });
            }
            _ => {}
        }
        i += 8 + n + (n & 1);
    }
    None
}

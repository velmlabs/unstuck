//! Hearing: how well a recording of the device's own sound fits what the owner likes.
use crate::{config::{Config, MusicConfig}, models::{address, noul, post}};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard { /** How well it fits the theme, 0 to 1. */ pub fits: f64, /** How surely someone sings or raps. */ pub singing: f64 }
/// What there is to hear in a video.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said { /** What is spoken, written down. */ pub words: Option<String>, /** How surely there is music. */ pub music: f64 }
pub trait Ears {
    /// What the owner likes when the goal does not say it. May be empty.
    fn theme(&self) -> &str;
    /// How long to listen to one piece, in milliseconds.
    fn long(&self) -> u64;
    /// What fits less than this is not good enough.
    fn enough(&self) -> f64;
    /// `wav` is a WAV file in base64.
    fn hear(&mut self, wav: &str, theme: &str) -> Result<Heard, String>;
    /// What is said in it.
    fn said(&mut self, _wav: &str) -> Result<Said, String> { Err("these ears do not understand speech".into()) }
    /// These words, spoken, as an MP3 file.
    fn say(&mut self, _words: &str) -> Result<Vec<u8>, String> { Err("no voice is set up".into()) }
    fn spent(&self) -> f64 { 0.0 }
}

/// Writes down what is said, and its price for a minute.
const SPEECH: &str = "@cf/openai/whisper-large-v3-turbo"; const SPEECH_PRICE: f64 = 0.000513;
/// Reads words out, in English, and its price for a thousand characters.
const READER: &str = "@cf/deepgram/aura-1"; const READER_PRICE: f64 = 0.015;
/// The first seconds of a WAV file as our driver makes it. That is enough to tell whether anyone speaks.
fn beginning(wav: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine}; const MOST: usize = 44 + 20 * 32_000; if wav.len() <= MOST.div_ceil(3) * 4 { return wav.into(); }
    let Ok(mut b) = STANDARD.decode(&wav[..MOST.div_ceil(3) * 4]) else { return wav.into() }; b.truncate(MOST); b[4..8].copy_from_slice(&(MOST as u32 - 8).to_le_bytes()); b[40..44].copy_from_slice(&(MOST as u32 - 44).to_le_bytes()); STANDARD.encode(b)
}
/// Clef-omni at Cloudflare: a model that listens and answers questions with probabilities.
pub struct Omni { /** Who speaks. */ pub speaker: String, cfg: MusicConfig, key: String, spent: f64, slow: bool, pub waits: Vec<u64> }
impl Omni {
    pub fn new(cfg: MusicConfig, key: String) -> Omni { Omni { speaker: crate::config::VoiceConfig::default().speaker, cfg, key, spent: 0.0, slow: false, waits: vec![1, 3] } }
    fn ask<const N: usize>(&mut self, wav: &str, about: &str, questions: [(&str, String); N]) -> Result<serde_json::Value, String> {
        let q: serde_json::Map<_, _> = questions.into_iter().map(|(k, q)| (k.to_string(), json!({"type": "noul", "instructions": q, "criteria": {"true": "yes", "false": "no"}}))).collect();
        let b = json!({"model": "clef-omni", "state": about, "audio": [format!("data:audio/wav;base64,{wav}")], "questions": q});
        let r = post(&address(&self.cfg.url)?, &[("authorization", &format!("Bearer {}", self.key))], &self.key, "application/json", b.to_string().as_bytes(), &self.waits, &mut self.slow)?; let r = if r["result"].is_object() { &r["result"] } else { &r };
        self.spent += r["usage"]["input_tokens"].as_f64().unwrap_or(0.0) * self.cfg.price_in / 1e6; Ok(r["answers"].clone())
    }
    /// None when this setup cannot listen.
    pub fn of(c: &Config) -> Result<Option<Omni>, String> {
        let Some(m) = c.ears() else { return Ok(None) };
        let key = std::env::var(&m.key_env).ok().filter(|k| !k.is_empty()).ok_or(format!("the environment variable {} is not set", m.key_env))?; Ok(Some(Omni { speaker: c.voice.speaker.clone(), ..Omni::new(m, key) }))
    }
}
impl Ears for Omni {
    fn theme(&self) -> &str { &self.cfg.theme }
    fn long(&self) -> u64 { self.cfg.seconds * 1000 }
    fn enough(&self) -> f64 { self.cfg.fits }
    fn hear(&mut self, wav: &str, theme: &str) -> Result<Heard, String> {
        let a = self.ask(wav, "The audio is a part of a piece of music, recorded while it played on a device.", [("fits", format!("Does this music fit the theme? Theme: {theme}")), ("singing", "Is there singing or rapping?".into())])?;
        Ok(Heard { fits: noul(&a["fits"])?, singing: noul(&a["singing"])? })
    }
    /// The one that writes down speech makes up words when there is only music, so the other one says first whether anyone speaks.
    fn said(&mut self, wav: &str) -> Result<Said, String> {
        let a = self.ask(&beginning(wav), "The audio was recorded while a video or a voice message played.", [("speech", "Does someone speak?".into()), ("music", "Is there music?".into())])?; let music = noul(&a["music"])?; if noul(&a["speech"])? < 0.5 { return Ok(Said { words: None, music }); }
        let url = address(&self.cfg.url)?; let (base, _) = url.split_once("/@cf/").ok_or("[music] url is not at Cloudflare, so speech cannot be written down")?;
        let r = post(&format!("{base}/{SPEECH}"), &[("authorization", &format!("Bearer {}", self.key))], &self.key, "application/json", json!({"audio": wav}).to_string().as_bytes(), &self.waits, &mut self.slow)?; let r = if r["result"].is_object() { &r["result"] } else { &r };
        self.spent += r["transcription_info"]["duration"].as_f64().unwrap_or(0.0) / 60.0 * SPEECH_PRICE; Ok(Said { words: r["text"].as_str().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()), music })
    }
    fn say(&mut self, words: &str) -> Result<Vec<u8>, String> {
        let url = address(&self.cfg.url)?; let (base, _) = url.split_once("/@cf/").ok_or("[music] url is not at Cloudflare, so nothing can be spoken")?;
        let r = post(&format!("{base}/{READER}"), &[("authorization", &format!("Bearer {}", self.key))], &self.key, "application/json", json!({"text": words, "speaker": self.speaker, "encoding": "mp3"}).to_string().as_bytes(), &self.waits, &mut self.slow)?;
        self.spent += words.chars().count() as f64 / 1000.0 * READER_PRICE; use base64::Engine; r["file"].as_str().and_then(|f| base64::engine::general_purpose::STANDARD.decode(f).ok()).filter(|f| !f.is_empty()).ok_or("the answer was no sound".into())
    }
    fn spent(&self) -> f64 { self.spent }
}

#[cfg(test)]
mod tests {
    use super::beginning; use base64::{engine::general_purpose::STANDARD as B, Engine};
    #[test] fn only_the_beginning_of_a_long_recording_is_asked_about() {
        assert_eq!(beginning("UklG"), "UklG"); let mut w = vec![7u8; 44 + 60 * 32_000]; w[..4].copy_from_slice(b"RIFF"); let b = B.decode(beginning(&B.encode(&w))).unwrap(); assert_eq!((b.len(), &b[..4]), (44 + 640_000, &b"RIFF"[..])); let n = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize; assert_eq!((n(4), n(40)), (b.len() - 8, b.len() - 44));
    }
}

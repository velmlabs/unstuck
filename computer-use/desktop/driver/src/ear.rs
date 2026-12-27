//! Puts together what was heard: 16000 numbers a second, one channel, as the models want it.
use base64::Engine;
use serde_json::{json, Value};
use std::{sync::mpsc::{Receiver, RecvTimeoutError}, time::{Duration, Instant}};

/// Everything below this counts as silence.
const SILENT: u16 = 65;
/// How long to wait for the first sound: a preview has to load.
const START: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 4000 });
/// The sound that this computer plays, from now on. It ends when this is dropped.
pub struct Ear { pub sound: Receiver<Vec<i16>>, pub stop: Option<Box<dyn FnOnce() + Send>> }
impl Drop for Ear { fn drop(&mut self) { if let Some(s) = self.stop.take() { s(); } } }
impl Ear {
    /// From the first sound on, for `ms`, or until it was silent for `still` milliseconds.
    pub fn listen(&self, ms: u64, still: Option<u64>) -> Result<Value, String> {
        let most = ms as usize * 16; let (mut all, mut loud, mut any): (Vec<i16>, usize, bool) = (vec![], 0, false); let begin = Instant::now(); let mut last = begin;
        while all.len() < most && begin.elapsed() < START + Duration::from_millis(ms + 3000) {
            match self.sound.recv_timeout(Duration::from_millis(50)) {
                Ok(b) => { any = true; last = Instant::now(); for s in b { if s.unsigned_abs() >= SILENT { loud = all.len(); } else if all.is_empty() { continue; } if all.len() < most { all.push(s); } } }
                Err(RecvTimeoutError::Disconnected) if any => break, Err(RecvTimeoutError::Disconnected) => return Err("the recording broke off".into()),
                // some systems send nothing at all while nothing plays
                Err(RecvTimeoutError::Timeout) => if !all.is_empty() && still.is_some_and(|s| last.elapsed() > Duration::from_millis(s)) { break; },
            }
            if all.is_empty() { if begin.elapsed() > START { break; } } else if still.is_some_and(|s| all.len() - loud > s as usize * 16) { break; }
        }
        Ok(wav(&all))
    }
    /// All that was heard so far.
    pub fn all(&self) -> Value { wav(&self.sound.try_iter().flatten().take(16_000 * 120).collect::<Vec<_>>()) }
}
/// Sound laid down at the time it was played. Where nothing came, it is silent.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Track { rate: f64, wide: usize, all: Vec<i16> }
#[cfg_attr(not(windows), allow(dead_code))]
impl Track {
    pub fn new(rate: u32, channels: usize) -> Track { Track { rate: rate as f64, wide: channels, all: vec![] } }
    /// Pieces that follow each other never fit to the last sample, so small gaps are left alone.
    pub fn put(&mut self, at: f64, s: &[i16]) {
        let (here, have) = ((at * self.rate).round() as i64, (self.all.len() / self.wide) as i64); let skip = if have == 0 { (-here).max(0) as usize * self.wide } else { 0 };
        if here - have > (self.rate * 0.03) as i64 { self.all.resize(here as usize * self.wide, 0); } self.all.extend(s.iter().skip(skip));
    }
    /// So many seconds of it as bytes, and the loudest moment from 0 to 1.
    pub fn from(&self, start: f64, long: f64) -> (Vec<u8>, f64) {
        let n = |t: f64| (t * self.rate).round() as usize * self.wide; let s: Vec<i16> = self.all.iter().copied().skip(n(start)).chain(std::iter::repeat(0)).take(n(long)).collect();
        (s.iter().flat_map(|x| x.to_le_bytes()).collect(), s.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0) as f64 / 32768.0)
    }
}
/// Quiet sound is made louder; `peak` says how loud it was.
fn wav(s: &[i16]) -> Value {
    let peak = s.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0); let up = if peak < SILENT { 1.0 } else { (23000.0 / peak as f64).max(1.0) }; let n = s.len() as u32 * 2; let mut o = Vec::with_capacity(44 + n as usize);
    o.extend(b"RIFF"); o.extend((36 + n).to_le_bytes()); o.extend(b"WAVEfmt "); for v in [16u32, 1 | 1 << 16, 16_000, 32_000, 2 | 16 << 16] { o.extend(v.to_le_bytes()); } o.extend(b"data"); o.extend(n.to_le_bytes()); for x in s { o.extend(((*x as f64 * up).round() as i16).to_le_bytes()); }
    json!({"wav": base64::engine::general_purpose::STANDARD.encode(o), "peak": peak as f64 / 32768.0})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    fn ear(l: Vec<Vec<i16>>) -> Ear { let (tx, rx) = channel(); for b in l { tx.send(b).unwrap(); } std::mem::forget(tx); Ear { sound: rx, stop: None } }
    fn heard(v: &Value) -> (usize, i16) { let b = base64::engine::general_purpose::STANDARD.decode(v["wav"].as_str().unwrap()).unwrap(); assert_eq!((&b[..4], u32::from_le_bytes(b[24..28].try_into().unwrap()), u16::from_le_bytes(b[34..36].try_into().unwrap()), u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize), (&b"RIFF"[..], 16_000, 16, b.len() - 44)); ((b.len() - 44) / 2, b.get(44..46).map_or(0, |x| i16::from_le_bytes(x.try_into().unwrap()))) }
    #[test] fn it_starts_with_the_first_sound_and_ends_in_time() { let v = ear(vec![vec![0; 9000], vec![1000; 900], vec![0; 100], vec![1000; 40_000]]).listen(500, None).unwrap(); assert_eq!(heard(&v), (8000, 23000), "made louder"); assert_eq!(v["peak"], 1000.0 / 32768.0); }
    #[test] fn sound_lies_where_it_was_played() {
        let mut t = Track::new(100, 2); t.put(-0.02, &[9; 10]); assert_eq!(t.all, [9; 6], "what came before the start is left out"); t.put(0.05, &[8; 4]); assert_eq!(t.all.len(), 10, "no hole of 20 ms"); t.put(1.0, &[16384, -16384]); assert_eq!((t.all.len(), &t.all[198..]), (202, &[0, 0, 16384, -16384][..]));
        let (b, peak) = t.from(0.99, 0.05); assert_eq!((b.len(), peak), (20, 0.5)); assert_eq!(&b[..8], [0, 0, 0, 0, 0, 64, 0, 192]); assert_eq!(t.from(5.0, 0.01), (vec![0; 4], 0.0));
    }
    #[test] fn silence_ends_it() { let v = ear(vec![vec![20_000; 1600], vec![0; 50_000]]).listen(20_000, Some(100)).unwrap(); let n = heard(&v).0; assert!((3200..=51_600).contains(&n), "{n}"); let v = ear(vec![vec![20_000; 1600]]).listen(20_000, Some(100)).unwrap(); assert_eq!(heard(&v).0, 1600, "nothing comes any more"); }
    #[test] fn nothing_heard_is_an_answer_and_no_recording_is_not() { let v = ear(vec![vec![3; 9000]]).listen(9000, None).unwrap(); assert_eq!((heard(&v).0, &v["peak"]), (0, &json!(0.0))); let (tx, rx) = channel(); drop(tx); assert!(Ear { sound: rx, stop: None }.listen(100, None).is_err()); }
    #[test] fn a_tape_holds_everything_and_the_recorder_is_stopped() { let (tx, rx) = channel(); let (done, was) = channel(); let mut e = ear(vec![vec![0; 100], vec![70; 100]]); e.stop = Some(Box::new(move || done.send(()).unwrap())); assert_eq!(heard(&e.all()).0, 200); drop(e); was.try_recv().unwrap(); drop((tx.send(1), rx)); }
}

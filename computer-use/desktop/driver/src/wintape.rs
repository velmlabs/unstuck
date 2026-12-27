//! Windows: hears what the computer plays, and records the screen together with it.
use crate::{desk::{Area, Film, NO_SOUND}, ear::{Ear, Track}};
use std::{io::Write, os::windows::process::CommandExt, path::PathBuf, process::{Child, Command, Stdio}, sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc::channel, Arc, Mutex}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use windows::Win32::{Media::Audio::*, System::{Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED}, Performance::{QueryPerformanceCounter, QueryPerformanceFrequency}}};

fn say(e: impl std::fmt::Display) -> String { e.to_string() }
fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()) }
/// Ends the listening when it is dropped.
struct Hearing(Arc<AtomicBool>);
impl Drop for Hearing { fn drop(&mut self) { self.0.store(true, Relaxed); } }
/// Gives each piece of sound with the time it was played at. Nothing comes while nothing plays.
fn hear(rate: u32, channels: u16, mut each: impl FnMut(f64, &[i16]) + Send + 'static) -> Result<Hearing, String> {
    let over = Arc::new(AtomicBool::new(false)); let (o, (tx, rx)) = (over.clone(), channel());
    std::thread::spawn(move || {
        let open = |monitor: bool| -> windows::core::Result<(IAudioClient, IAudioCaptureClient)> { unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?; let c: IAudioClient = all.GetDefaultAudioEndpoint(if monitor { eCapture } else { eRender }, eConsole)?.Activate(CLSCTX_ALL, None)?;
            let f = WAVEFORMATEX { wFormatTag: 1, nChannels: channels, nSamplesPerSec: rate, nAvgBytesPerSec: rate * channels as u32 * 2, nBlockAlign: channels * 2, wBitsPerSample: 16, cbSize: 0 };
            c.Initialize(AUDCLNT_SHAREMODE_SHARED, (if monitor { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK }) | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 5_000_000, 0, &f, None)?; let r = c.GetService()?; c.Start()?; Ok((c, r))
        } };
        // Wine cannot listen to its own speaker. There the test takes the input, which is that speaker's monitor. Never outside of tests: that would be a microphone.
        let r = match open(false) { Err(e) if cfg!(test) && e.code() == AUDCLNT_E_WRONG_ENDPOINT_TYPE => open(true), r => r };
        let (client, reader) = match r { Ok(x) => { let _ = tx.send(Ok(())); x } Err(e) => { let _ = tx.send(Err(format!("Windows does not let its sound be heard: {} ({:#x})", e.message(), e.code().0))); return; } };
        let mut hz = 1; unsafe { let _ = QueryPerformanceFrequency(&mut hz); }
        while !o.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
            // An error means that the speaker is gone, such as a headset that was pulled out.
            loop { let (mut p, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0u64); unsafe {
                match reader.GetNextPacketSize() { Ok(0) => break, Ok(_) => {} Err(_) => return } if reader.GetBuffer(&mut p, &mut n, &mut flags, None, Some(&mut at)).is_err() { return; }
                let mut q = 0; let _ = QueryPerformanceCounter(&mut q); let long = n as f64 / rate as f64; let ago = if at == 0 || flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 { long } else { (q as f64 / hz as f64 - at as f64 / 1e7).clamp(0.0, 2.0) };
                let many = n as usize * channels as usize; if n > 0 { if p.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 { each(now() - ago, &vec![0; many]); } else { each(now() - ago, std::slice::from_raw_parts(p as *const i16, many)); } } let _ = reader.ReleaseBuffer(n);
            } }
        }
        unsafe { let _ = client.Stop(); }
    });
    rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "the sound of Windows does not answer")??; Ok(Hearing(over))
}
pub fn ear() -> Result<Ear, String> { let (tx, sound) = channel(); let h = hear(16_000, 1, move |_, s| { let _ = tx.send(s.to_vec()); })?; Ok(Ear { sound, stop: Some(Box::new(move || drop(h))) }) }

const RATE: u32 = 48_000;
/// ffmpeg records the picture, and we the sound. They are put together at the end, by the clock.
struct Tape { ffmpeg: Child, dir: PathBuf, zero: u64, sound: Result<(Hearing, Arc<Mutex<Track>>), String>, begun: Instant, most: Duration, kept: bool }
/// Without a console window, which would lie over what is recorded.
fn ffmpeg() -> Command { let mut c = Command::new("ffmpeg"); c.creation_flags(0x0800_0000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()); c }
pub fn film(a: &Area, ms: u64, sound: bool) -> Result<Box<dyn Film>, String> {
    let (w, h) = ((a[2] - a[0]) & !1, (a[3] - a[1]) & !1); if w < 16 || h < 16 { return Err("there is no window to record".into()); }
    let dir = PathBuf::from(std::env::var("USERPROFILE").unwrap_or(".".into())); clear(&dir); let _ = std::fs::remove_file(dir.join(NAMES[0])); let zero = now() as u64; let track = Arc::new(Mutex::new(Track::new(RATE, 2))); let t = track.clone(); let sound = if sound { hear(RATE, 2, move |at, s| t.lock().unwrap().put(at - zero as f64, s)).map(|h| (h, track)) } else { Err(NO_SOUND.into()) };
    let ffmpeg = ffmpeg().args(["-v", "error", "-y", "-copyts", "-t", &format!("{:.1}", ms as f64 / 1000.0), "-f", "gdigrab", "-draw_mouse", "0", "-framerate", "25", "-offset_x", &a[0].to_string(), "-offset_y", &a[1].to_string(), "-video_size", &format!("{w}x{h}"), "-i", "desktop", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "20", "-pix_fmt", "yuv420p", "-output_ts_offset", &format!("-{zero}")]).arg(dir.join(NAMES[1])).stdin(Stdio::piped()).spawn().map_err(|e| format!("recording needs the program ffmpeg: {e}"))?;
    let mut t = Tape { ffmpeg, dir, zero, sound, begun: Instant::now(), most: Duration::from_millis(ms), kept: false };
    for _ in 0..60 { std::thread::sleep(Duration::from_millis(50)); if t.ffmpeg.try_wait().map_err(say)?.is_some() { return Err("ffmpeg could not record".into()); } if t.dir.join(NAMES[1]).exists() { break; } } Ok(Box::new(t))
}
const NAMES: [&str; 3] = ["plan6-lent-tape.mp4", "plan6-lent-tape.mkv", "plan6-lent-tape.pcm"];
fn clear(dir: &std::path::Path) { for n in &NAMES[1..] { let _ = std::fs::remove_file(dir.join(n)); } }
impl Film for Tape {
    fn end(mut self: Box<Self>) -> Result<(String, f64, Option<String>), String> {
        if self.begun.elapsed() < self.most { if let Some(i) = self.ffmpeg.stdin.as_mut() { let _ = i.write_all(b"q").and_then(|_| i.flush()); } } let until = Instant::now() + Duration::from_secs(15);
        while self.ffmpeg.try_wait().map_err(say)?.is_none() { if Instant::now() > until { return Err("the recording did not end".into()); } std::thread::sleep(Duration::from_millis(30)); }
        let [file, picture, pcm] = NAMES.map(|n| self.dir.join(n)); let o = ffmpeg().arg("-i").arg(&picture).stderr(Stdio::piped()).output().map_err(say)?; let t = String::from_utf8_lossy(&o.stderr).into_owned();
        let start = t.split("start: ").nth(1).and_then(|r| r.split(',').next()?.trim().parse::<f64>().ok()).ok_or("ffmpeg wrote no recording")?; if !(0.0..60.0).contains(&start) { return Err(format!("the clock of the recording is wrong: {start} after {}", self.zero)); }
        let mut c = ffmpeg(); c.args(["-v", "error", "-y", "-i"]).arg(&picture); let (mut peak, mut mute) = (0.0, None);
        match &self.sound { Ok((_, t)) => { let (b, p) = t.lock().unwrap().from(start, self.most.min(self.begun.elapsed()).as_secs_f64() + 0.5); peak = p; std::fs::write(&pcm, b).map_err(say)?; c.args(["-f", "s16le", "-ar", &RATE.to_string(), "-ac", "2", "-i"]).arg(&pcm).args(["-c:a", "aac", "-b:a", "160k", "-shortest"]); } Err(e) => mute = Some(e.clone()) }
        if !c.args(["-c:v", "copy", "-movflags", "+faststart"]).arg(&file).status().map_err(say)?.success() { return Err("ffmpeg could not put picture and sound together".into()); } self.kept = true; Ok((file.display().to_string(), peak, mute))
    }
}
impl Drop for Tape { fn drop(&mut self) { let _ = self.ffmpeg.kill(); let _ = self.ffmpeg.wait(); clear(&self.dir); if !self.kept { let _ = std::fs::remove_file(self.dir.join(NAMES[0])); } } }

/// Needs a speaker, a desktop and ffmpeg, so it runs only where PLAN6_TAPE names a folder for the recording. `test/tape.py` looks at it.
#[cfg(test)]
#[test] fn records_picture_and_sound() {
    use windows::Win32::{Foundation::{COLORREF, RECT}, Graphics::Gdi::{CreateSolidBrush, FillRect, GetDC}, UI::WindowsAndMessaging::*};
    let Some(to) = std::env::var_os("PLAN6_TAPE") else { return }; let over = Arc::new(AtomicBool::new(false)); let o = over.clone();
    // Each second a white flash and a tone, at the same moment.
    let show = std::thread::spawn(move || unsafe {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\x02\0\x10\0data".to_vec(); w.extend(9600u32 .to_le_bytes()); for k in 0..4800 { w.extend((((k as f64 * 0.13).sin() * 16000.0) as i16).to_le_bytes()); } let n = w.len() as u32 - 8; w[4..8].copy_from_slice(&n.to_le_bytes());
        let win = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, windows::core::w!("STATIC"), windows::core::w!(""), WS_POPUP | WS_VISIBLE, 0, 0, 640, 480, None, None, None, None).unwrap();
        let rest = |ms: u64| { let end = Instant::now() + Duration::from_millis(ms); while Instant::now() < end { let mut m = MSG::default(); while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } std::thread::sleep(Duration::from_millis(10)); } }; rest(300);
        let (d, r) = (GetDC(Some(win)), RECT { left: 0, top: 0, right: 640, bottom: 480 }); let fill = |c| { let b = CreateSolidBrush(COLORREF(c)); FillRect(d, &r, b); };
        while !o.load(Relaxed) { fill(0xffffff); let _ = PlaySoundA(windows::core::PCSTR(w.as_ptr()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT); rest(200); fill(0); rest(800); } let _ = DestroyWindow(win);
    });
    let e = ear().unwrap(); let t = film(&[0, 0, 640, 480], 20_000, true).unwrap(); std::thread::sleep(Duration::from_secs(6)); let v = e.all(); assert!(v["peak"].as_f64().unwrap() > 0.05, "heard nothing"); let (f, peak, mute) = t.end().unwrap(); assert!(peak > 0.05 && mute.is_none(), "{peak} {mute:?}"); std::fs::rename(&f, PathBuf::from(&to).join("tape.mp4")).unwrap();
    over.store(true, Relaxed); show.join().unwrap(); drop(film(&[0, 0, 640, 480], 20_000, true).unwrap()); let t = film(&[0, 0, 640, 480], 20_000, false).unwrap(); std::thread::sleep(Duration::from_secs(2)); let (f, peak, mute) = t.end().unwrap(); assert!(peak == 0.0 && mute.is_some_and(|m| m.contains("[music]"))); std::fs::rename(&f, PathBuf::from(&to).join("mute.mp4")).unwrap(); for n in NAMES { assert!(!PathBuf::from(std::env::var("USERPROFILE").unwrap()).join(n).exists(), "{n} was left behind"); }
}

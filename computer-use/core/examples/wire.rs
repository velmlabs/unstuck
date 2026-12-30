//! Lets android/driver/test/run.py test any phone connection: it speaks our driver's JSON lines for the phone that a settings file names.
use plan6::{driver::connect, config::Config, device::*, screen::Screen};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

fn act(q: &Value) -> Option<Act> {
    let i = q["i"].as_u64().map(|i| i as usize); let s = |k: &str| q[k].as_str().map(String::from);
    Some(match q["kind"].as_str()? { "tap" => match i { Some(i) => Act::Tap { i }, None => Act::TapAt { x: q["x"].as_i64()? as i32, y: q["y"].as_i64()? as i32 } }, "long" => Act::Long { i: i? }, "type" => Act::Type { i: i?, text: s("text")? }, "scroll" => Act::Scroll { i, dir: s("dir")? },
        "double" => Act::Double { i: i? }, "swipe" => Act::Swipe { i: i?, dir: s("dir")? }, "drag" => Act::Drag { i: i?, to: q["to"].as_u64()? as usize }, "zoom" => Act::Zoom { i, out: q["out"] == true }, "rotate" => Act::Rotate { i, dir: s("dir")? }, "refresh" => Act::Refresh,
        "key" => Act::Key { key: s("key")? }, "hide_keyboard" => Act::HideKeyboard, "open" => Act::Open { app: s("app")? }, "link" => Act::Link { app: s("app")?, url: s("url")? }, "share" => Act::Share { app: s("app")?, text: s("text")? }, _ => return None })
}
/// As our driver prints it: without what is empty or false.
fn show(s: &Screen) -> Value { let mut v = json!(s); for e in v["elements"].as_array_mut().unwrap() { e.as_object_mut().unwrap().retain(|_, v| !(v == "" || v == false || v.is_null())); } v }
fn main() {
    let c = Config::parse(&std::fs::read_to_string(std::env::args().nth(1).expect("settings file")).unwrap()).unwrap(); let mut p = connect(&c).unwrap(); println!("{}", json!({"ready": true, "protocol": 1, "hides": 6}));
    for l in std::io::stdin().lock().lines() {
        let q: Value = serde_json::from_str(&l.unwrap()).unwrap_or(json!({"cmd": "broken"})); let n = q["screen"].as_u64().unwrap_or(0);
        let r = match q["cmd"].as_str() {
            Some("broken") => Ok(json!({"error": "failed"})),
            Some("look") => p.look(q["shot"] == true).map(|(s, p)| { let mut o = json!({"screen": show(&s)}); if let Some(p) = p { o["shot"] = json!(p.jpeg); o["shot_size"] = json!(p.size); } o }),
            Some("wait") => p.wait(q["ms"].as_u64().unwrap_or(6000)).map(|s| json!({"screen": show(&s)})),
            Some("text") => p.text(q["i"].as_u64().unwrap_or(0) as usize, n).map(|t| json!({"text": t})),
            Some("act") => match act(&q) { Some(a) => p.act(&a, n, q["exact"] == true).map(|a| { let mut o = json!({"screen": show(&a.screen), "changed": a.changed}); if let Some(t) = a.typed { o["typed"] = json!(t); } o }), None => Ok(json!({"error": "bad_request"})) },
            _ => Ok(json!({"error": "bad_request"})),
        };
        let mut r = r.unwrap_or_else(|e| match e { DeviceError::Refused { code, why, screen } => { let mut o = json!({"error": code, "why": why}); if let Some(s) = screen { o["screen"] = show(&s); } o } DeviceError::Lost(w) => json!({"error": "failed", "why": w}) });
        r["id"] = q["id"].clone(); println!("{r}"); std::io::stdout().flush().unwrap();
    }
}

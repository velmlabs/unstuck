//! Reads and controls the desktop it runs on. One JSON request per line on standard input, one reply per line on standard output. See docs/desktop.md.
mod desk;
mod driver;
mod picture;
mod reach;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;

use std::{io::{stdin, stdout}, time::Duration};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] { [] => Some(5), ["--quiet", n] => n.parse().ok(), _ => None };
    let Some(quiet) = quiet else { eprintln!("plan6-desktop [--quiet <seconds>]"); std::process::exit(2) };
    let ok = driver::serve(reach::Here::new(), Duration::from_secs(quiet), stdin().lock(), &mut stdout().lock());
    std::process::exit(if ok { 0 } else { 1 });
}

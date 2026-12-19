//! This computer's human-readable name, used as the desktop's default name (what agents pass as
//! `remoteBrowser({ desktop })` and what the dashboard shows), instead of a generic "My Computer".

/// Longest name we send to Cloud or a relay.
const MAX_NAME: usize = 64;

/// The name shown in System Settings → General → About (macOS), `COMPUTERNAME` (Windows), else the host name.
#[tauri::command]
pub fn system_computer_name() -> Option<String> {
    clean_name(&raw_computer_name()?)
}

#[cfg(target_os = "macos")]
fn raw_computer_name() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(target_os = "windows")]
fn raw_computer_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn raw_computer_name() -> Option<String> {
    std::fs::read_to_string("/etc/hostname").ok()
}

/// Trims, drops control characters and quotes (the connect snippet quotes the name), and caps the length.
pub fn clean_name(raw: &str) -> Option<String> {
    let name: String = raw
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\'))
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_NAME)
        .collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::clean_name;

    #[test]
    fn keeps_a_normal_name() {
        assert_eq!(
            clean_name("Kresna's MacBook Pro\n").as_deref(),
            Some("Kresna's MacBook Pro")
        );
    }

    #[test]
    fn drops_quotes_and_control_characters() {
        assert_eq!(
            clean_name("Studio \"Mac\"\t\\").as_deref(),
            Some("Studio Mac")
        );
    }

    #[test]
    fn empty_or_blank_is_none() {
        assert_eq!(clean_name(""), None);
        assert_eq!(clean_name("  \n"), None);
    }

    #[test]
    fn caps_the_length() {
        assert_eq!(clean_name(&"x".repeat(200)).map(|n| n.len()), Some(64));
    }
}

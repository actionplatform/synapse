use std::path::Path;

/// The identifier the system gave to this machine. A container has the one of its image, or of its host, so it has none.
pub fn machine() -> Option<String> {
    if ["/.dockerenv", "/run/.containerenv"].iter().any(|mark| Path::new(mark).exists()) {
        return None;
    }

    read().map(|machine| machine.trim().to_lowercase()).filter(|machine| machine.len() >= 16)
}

#[cfg(target_os = "linux")]
fn read() -> Option<String> {
    ["/etc/machine-id", "/var/lib/dbus/machine-id"].iter().find_map(|path| std::fs::read_to_string(path).ok())
}

#[cfg(target_os = "macos")]
fn read() -> Option<String> {
    let shown = std::process::Command::new("/usr/sbin/ioreg").args(["-rd1", "-c", "IOPlatformExpertDevice"]).output().ok()?;

    quoted(&String::from_utf8_lossy(&shown.stdout), "IOPlatformUUID")
}

#[cfg(any(target_os = "macos", test))]
fn quoted(text: &str, name: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains(name))?;

    line.split('"').nth(3).map(String::from)
}

#[cfg(windows)]
fn read() -> Option<String> {
    let mut command = std::process::Command::new("reg");
    crate::shell::hide(&mut command);

    let shown = command.args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid", "/reg:64"]).output().ok()?;

    last_word(&String::from_utf8_lossy(&shown.stdout), "MachineGuid")
}

#[cfg(any(windows, test))]
fn last_word(text: &str, name: &str) -> Option<String> {
    text.lines().find(|line| line.contains(name))?.split_whitespace().last().map(String::from)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn read() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_identifier_from_the_answer_of_each_system() {
        let mac = "  | {\n  |   \"IOPlatformUUID\" = \"01234567-89AB-CDEF-0123-456789ABCDEF\"\n";
        let windows = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\r\n    MachineGuid    REG_SZ    0b1c2d3e-0000-1111-2222-333344445555\r\n";

        assert_eq!(quoted(mac, "IOPlatformUUID").as_deref(), Some("01234567-89AB-CDEF-0123-456789ABCDEF"));
        assert_eq!(last_word(windows, "MachineGuid").as_deref(), Some("0b1c2d3e-0000-1111-2222-333344445555"));
        assert_eq!(quoted("", "IOPlatformUUID"), None);
        assert_eq!(machine(), machine());
    }
}

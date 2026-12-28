/// Whether the machine runs on its battery now, or nothing when it cannot tell.
#[cfg(target_os = "macos")]
pub fn on_battery() -> Option<bool> {
    let output = std::process::Command::new("pmset").args(["-g", "batt"]).output().ok()?;

    source(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(target_os = "macos")]
fn source(report: &str) -> Option<bool> {
    let line = report.lines().next()?;

    line.contains("drawing from").then(|| line.contains("Battery Power"))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn on_battery() -> Option<bool> {
    supplies(std::path::Path::new("/sys/class/power_supply"))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn supplies(folder: &std::path::Path) -> Option<bool> {
    let mut answer = None;

    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let read = |name: &str| std::fs::read_to_string(entry.path().join(name)).unwrap_or_default().trim().to_string();

        if read("scope") == "Device" {
            continue;
        }

        if read("type") == "Battery" {
            answer = Some(answer.unwrap_or(false) || read("status") == "Discharging");
        } else if read("online") == "1" {
            return Some(false);
        }
    }

    answer
}

#[cfg(windows)]
pub fn on_battery() -> Option<bool> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };

    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }

    match status.ACLineStatus {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android", windows)))]
pub fn on_battery() -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_the_source_of_power() {
        use super::source;

        assert_eq!(source("Now drawing from 'Battery Power'\n -InternalBattery-0\t80%"), Some(true));
        assert_eq!(source("Now drawing from 'AC Power'\n"), Some(false));
        assert_eq!(source(""), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reads_the_source_of_power() {
        use std::fs;

        let folder = std::env::temp_dir().join(format!("synapse-power-{}", std::process::id()));
        let write = |supply: &str, name: &str, value: &str| {
            fs::create_dir_all(folder.join(supply)).unwrap();
            fs::write(folder.join(supply).join(name), format!("{value}\n")).unwrap();
        };

        write("mouse", "type", "Battery");
        write("mouse", "scope", "Device");
        write("mouse", "status", "Discharging");
        assert_eq!(super::supplies(&folder), None);

        write("BAT0", "type", "Battery");
        write("BAT0", "status", "Discharging");
        assert_eq!(super::supplies(&folder), Some(true));

        write("AC", "type", "Mains");
        write("AC", "online", "1");
        assert_eq!(super::supplies(&folder), Some(false));

        fs::remove_dir_all(&folder).unwrap();
    }
}

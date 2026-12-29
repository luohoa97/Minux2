//! The time zone of this computer, which QEMU passes on to Minux.

use std::{fs, process::Command};

/// Tells Minux the time zone `zone`, which is written as in the variable `TZ`.
pub fn add(qemu: &mut Command, zone: &str) {
    // A comma would end it otherwise.
    let zone = zone.replace(',', ",,");
    qemu.arg("-fw_cfg")
        .arg(format!("name=opt/minux/time-zone,string={zone}"));
}

/// The zone of this computer, such as `AEST-10AEDT,M10.1.0,M4.1.0/3`.
pub fn of_this_computer() -> Option<String> {
    from_file(&fs::read("/etc/localtime").ok()?)
}

/// Files with a zone say in their last line how it goes on after the last change that they
/// list. That's all that Minux needs to know.
fn from_file(file: &[u8]) -> Option<String> {
    let lines = file.strip_prefix(b"TZif")?.strip_suffix(b"\n")?;
    let start = lines.iter().rposition(|byte| *byte == b'\n')? + 1;
    let zone = &lines[start..];
    let is_plain = |byte: &u8| byte.is_ascii_graphic();
    // Init has room for 64 letters.
    let fits = !zone.is_empty() && zone.len() <= 64 && zone.iter().all(is_plain);
    fits.then(|| String::from_utf8_lossy(zone).into_owned())
}

#[cfg(test)]
mod tests {
    use super::from_file;

    #[test]
    fn finds_the_zone() {
        let file = b"TZif2\0\n\0AEST\0\nAEST-10AEDT,M10.1.0,M4.1.0/3\n";
        let zone = from_file(file);
        assert_eq!(zone.as_deref(), Some("AEST-10AEDT,M10.1.0,M4.1.0/3"));
        // An old file has no such line, and some zones have no rule.
        assert_eq!(from_file(b"TZif\0\0\0"), None);
        assert_eq!(from_file(b"TZif2\0\n\n"), None);
        assert_eq!(from_file(b"#!/bin/sh\nUTC0\n"), None);
    }
}

//! Gets the Clang that compiles all C code. See `build_c::clang`.

use crate::{Result, download};
use build_c::clang::{LLVM_VERSION, RELEASE, SHA256, VARIABLE, download_directory, name, tool};
use std::{env, fs, process::Command};

/// Downloads it once, and checks that it runs here.
pub fn get() -> Result<()> {
    if env::var_os(VARIABLE).is_none() {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return Err(format!(
                "the Clang that Minux downloads is for x86-64 Linux. Set {VARIABLE} to a \
                 directory with bin/clang, bin/llvm-ar and bin/ld.lld of LLVM {LLVM_VERSION}"
            )
            .into());
        }
        let dir = download_directory();
        if !dir.join("verified").exists() {
            println!("Downloading Clang {LLVM_VERSION}, about 80 MB");
        }
        let name = name();
        download(
            &dir,
            &format!(
                "https://github.com/mstorsjo/llvm-mingw/releases/download/{RELEASE}/{name}.tar.xz"
            ),
            SHA256,
        )?;
        // Much of it is only for Windows programs.
        for entry in fs::read_dir(dir.join(name))? {
            let entry = entry?;
            let file = entry.file_name().into_string().unwrap_or_default();
            // This one has the C++ headers, which are for every system.
            if file.ends_with("-mingw32") && !file.starts_with("generic-") {
                if entry.file_type()?.is_dir() {
                    fs::remove_dir_all(entry.path())?;
                } else {
                    fs::remove_file(entry.path())?;
                }
            }
        }
    }
    let clang = tool("clang");
    let output = Command::new(&clang).arg("--version").output();
    let output = output.map_err(|e| format!("can't run {}: {e}", clang.display()))?;
    if !output.status.success() {
        let problem = String::from_utf8_lossy(&output.stderr);
        return Err(format!("{} doesn't work here: {problem}", clang.display()).into());
    }
    Ok(())
}

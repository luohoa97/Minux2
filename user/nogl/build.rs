use build_c::Library;
use std::{collections::BTreeSet, env, error::Error, fmt::Write, fs, path::Path};

/// Writes a function for each one that the headers declare. It does nothing and says 0.
fn main() -> Result<(), Box<dyn Error>> {
    let mut code = String::from(
        "#define EGL_EGL_PROTOTYPES 0\n#define GL_GLES_PROTOTYPES 0\n#include <EGL/egl.h>\n\
         #include <GLES3/gl32.h>\n",
    );
    let mut seen = BTreeSet::new();
    for header in ["EGL/egl.h", "GLES3/gl32.h"] {
        let path = Path::new("../mesa/source/include").join(header);
        println!("cargo::rerun-if-changed={}", path.display());
        for line in fs::read_to_string(path)?.lines() {
            let line = line.trim();
            let start = ["EGLAPI ", "GL_APICALL "];
            let Some(rest) = start.iter().find_map(|start| line.strip_prefix(start)) else {
                continue;
            };
            let words = rest.replace("EGLAPIENTRY ", "").replace("GL_APIENTRY ", "");
            let declaration = words.trim_end_matches(';');
            let before = declaration.split('(').next().unwrap_or_default().trim_end();
            let Some((kind, name)) = before.rsplit_once([' ', '*']) else {
                continue;
            };
            if name == "eglGetError" || !seen.insert(name.to_owned()) {
                continue;
            }
            let body = if kind.trim() == "void" {
                ""
            } else {
                "return 0;"
            };
            writeln!(code, "{declaration} {{ {body} }}")?;
        }
    }
    writeln!(
        code,
        "EGLint eglGetError(void) {{ return EGL_NOT_INITIALIZED; }}"
    )?;
    let file = Path::new(&env::var("OUT_DIR")?).join("nothing.c");
    fs::write(&file, code)?;
    Library::new()
        .include("../mesa/source/include")
        .flag("-Wno-unused-parameter")
        .file(&file)
        .compile("nogl");
    Ok(())
}

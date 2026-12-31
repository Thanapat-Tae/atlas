//! Convert rustc's x64 GNU raw-dylib arguments to the bundled LLVM librarian.
//! Build tool only. https://doc.rust-lang.org/rustc/codegen-options/index.html#dlltool
use std::{env, fs, io, path::PathBuf, process::Command};

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let (mut input, mut output, mut dll, mut arch) = (None, None, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-d" => input = args.next(),
            "-l" => output = args.next(),
            "-D" => dll = args.next(),
            "-m" => arch = args.next(),
            "-f" | "--temp-prefix" => {
                args.next();
            }
            "--no-leading-underscore" => {}
            _ => {
                return Err(io::Error::other(format!(
                    "unsupported dlltool option {arg}"
                )));
            }
        }
    }
    let (Some(src), Some(out), Some(name), Some("i386:x86-64")) =
        (input, output, dll, arch.as_deref())
    else {
        return Err(io::Error::other("expected rustc x64 import arguments"));
    };
    if name.contains(['\n', '\r', '"', '/', '\\']) {
        return Err(io::Error::other("invalid library"));
    }
    let mut def = fs::read_to_string(&src)?;
    if !def.trim_start().starts_with("LIBRARY") {
        def = format!("LIBRARY \"{name}\"\n{def}");
    }
    let local = PathBuf::from(src).with_extension("llvm.def");
    fs::write(&local, def)?;
    let tool = env::var_os("ATLAS_RUST_LLD").ok_or(io::ErrorKind::NotFound)?;
    let result = Command::new(tool)
        .args(["-flavor", "link", "/lib", "/machine:x64"])
        .arg(format!("/def:{}", local.display()))
        .arg(format!("/out:{out}"))
        .status()?;
    if !result.success() {
        return Err(io::Error::other("LLVM import library generation failed"));
    }
    Ok(())
}

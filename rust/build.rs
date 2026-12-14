use std::{env, fs, path::PathBuf, process::Command};

fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    let mut candidates = Vec::new();
    if let Some(programs) = env::var_os("ProgramFiles(x86)") {
        let kits = PathBuf::from(programs).join("Windows Kits/10/bin");
        if let Ok(versions) = kits.read_dir() {
            for version in versions.flatten() {
                let rc = version.path().join("x64/rc.exe");
                if rc.is_file() {
                    candidates.push(rc);
                }
            }
        }
    }
    candidates
        .into_iter()
        .max()
        .unwrap_or_else(|| "rc.exe".into())
}

fn main() {
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../assets/boniu-moyu.ico");
    println!("cargo:rerun-if-changed=../app.manifest");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = output.join("boniu.res");
    let version = env!("CARGO_PKG_VERSION");
    let manifest = fs::read_to_string("../app.manifest").unwrap();
    let identity = manifest.lines().find(|line| line.contains("<assemblyIdentity ")).unwrap();
    let native = format!(r#"  <assemblyIdentity version="{version}.0" name="Boniu.Native" />"#);
    fs::write(output.join("native.manifest"), manifest.replace(identity, &native)).unwrap();
    let rc = fs::read_to_string("app.rc").unwrap()
        .replace("VERSION_NUMBERS", &version.replace('.', ","))
        .replace("VERSION_STRING", version);
    fs::write(output.join("native.rc"), rc).unwrap();
    let status = Command::new(resource_compiler())
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("/i")
        .arg(&output)
        .arg(output.join("native.rc"))
        .status()
        .expect("Install the Windows SDK or set RC to the path of rc.exe");
    assert!(status.success(), "rc.exe failed");
    println!("cargo:rustc-link-arg={}", resource.display());
}

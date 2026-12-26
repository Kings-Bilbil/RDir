use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn find_windows_rc() -> Option<PathBuf> {
    if Command::new("rc").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc"));
    }
    let pf86 = env::var_os("ProgramFiles(x86)")?;
    let bin_root = PathBuf::from(pf86)
        .join("Windows Kits")
        .join("10")
        .join("bin");
    let entries = fs::read_dir(bin_root).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.join("x64").join("rc.exe").is_file())
        .collect();
    versions.sort();
    versions.pop().map(|p| p.join("x64").join("rc.exe"))
}

fn main() {
    println!("cargo:rerun-if-changed=rdir.manifest");
    println!("cargo:rerun-if-changed=rdir.rc");
    println!("cargo:rerun-if-changed=rdir_msvc.rc");
    println!("cargo:rerun-if-changed=rdir.ico");
    println!("cargo:rerun-if-changed=rdir_icon_64.png");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let profile = env::var("PROFILE").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let manifest_path = manifest_dir.join("rdir.manifest");
    let rc_path = manifest_dir.join("rdir.rc");
    let msvc_rc_path = manifest_dir.join("rdir_msvc.rc");

    if target_env == "msvc" {
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
        if let Some(rc_exe) = find_windows_rc() {
            let res_path = out_dir.join("rdir_msvc.res");
            let status = Command::new(rc_exe)
                .args(["/nologo", "/fo"])
                .arg(&res_path)
                .arg(&msvc_rc_path)
                .status();
            match status {
                Ok(s) if s.success() => {
                    println!("cargo:rustc-link-arg-bin=rdir={}", res_path.display());
                }
                Ok(s) => {
                    panic!("rc.exe exited with {s} while compiling rdir_msvc.rc");
                }
                Err(e) => {
                    println!(
                        "cargo:warning=failed to run rc.exe ({e}); skipping icon/version resource"
                    );
                }
            }
        } else {
            println!("cargo:warning=Windows SDK rc.exe not found; skipping icon/version resource");
        }
        println!("cargo:rustc-link-arg-bin=rdir=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=rdir=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        // Restrict static dependent DLL resolution to %SystemRoot%\System32 before main() runs.
        println!("cargo:rustc-link-arg-bin=rdir=/DEPENDENTLOADFLAG:0x800");
    } else if target_env == "gnu" {
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
        let obj_path = out_dir.join("rdir_manifest.o");
        match Command::new("windres")
            .arg(&rc_path)
            .args(["-O", "coff", "-o"])
            .arg(&obj_path)
            .status()
        {
            Ok(status) if status.success() => {
                println!("cargo:rustc-link-arg-bin=rdir={}", obj_path.display());
            }
            Ok(status) => {
                if profile == "release" {
                    panic!(
                        "windres exited with {status}; refusing to build release without manifest"
                    );
                }
                println!("cargo:warning=windres exited with {status}; skipping embedded manifest");
                return;
            }
            Err(e) => {
                if profile == "release" {
                    panic!(
                        "windres not available ({e}); refusing to build release without manifest"
                    );
                }
                println!("cargo:warning=windres not available ({e}); skipping embedded manifest");
                return;
            }
        }

        // Override GCC's *endfile spec to drop MinGW's bundled default-manifest.o
        // so ld.exe emits only RDir's RT_MANIFEST without duplicate merge failures.
        let specs_path = out_dir.join("no_default_manifest.specs");
        let specs_content = "*endfile:\n\
%{mdaz-ftz:crtfastmath.o%s;Ofast|ffast-math|funsafe-math-optimizations:%{!shared:%{!mno-daz-ftz:crtfastmath.o%s}}} \
%{fvtable-verify=none:%s; fvtable-verify=preinit:vtv_end.o%s; fvtable-verify=std:vtv_end.o%s} \
crtend.o%s\n";
        match fs::write(&specs_path, specs_content) {
            Ok(()) => {
                println!(
                    "cargo:rustc-link-arg-bin=rdir=-specs={}",
                    specs_path.to_string_lossy().replace('\\', "/")
                );
            }
            Err(e) => {
                if profile == "release" {
                    panic!("failed to write GCC specs override ({e})");
                }
                println!("cargo:warning=failed to write GCC specs override ({e})");
            }
        }
    }
}

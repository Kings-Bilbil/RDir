use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn parse_sdk_version(name: &std::ffi::OsStr) -> Vec<u32> {
    name.to_string_lossy()
        .split('.')
        .filter_map(|part| part.parse::<u32>().ok())
        .collect()
}

fn find_windows_rc() -> Option<PathBuf> {
    if let Some(pf86) = env::var_os("ProgramFiles(x86)") {
        let bin_root = PathBuf::from(pf86)
            .join("Windows Kits")
            .join("10")
            .join("bin");
        if let Ok(entries) = fs::read_dir(bin_root) {
            let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.join("x64").join("rc.exe").is_file())
                .map(|p| {
                    let key = p.file_name().map(parse_sdk_version).unwrap_or_default();
                    (key, p)
                })
                .collect();
            versions.sort_by(|a, b| a.0.cmp(&b.0));
            if let Some((_, best)) = versions.pop() {
                return Some(best.join("x64").join("rc.exe"));
            }
        }
    }
    if Command::new("rc").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc"));
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=rdir.manifest");
    println!("cargo:rerun-if-changed=rdir.rc");
    println!("cargo:rerun-if-changed=rdir_msvc.rc");
    println!("cargo:rerun-if-changed=rdir.ico");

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
                    if profile == "release" {
                        panic!("failed to run rc.exe ({e}); required for MSVC release build");
                    }
                    println!(
                        "cargo:warning=failed to run rc.exe ({e}); skipping icon/version resource"
                    );
                }
            }
        } else {
            if profile == "release" {
                panic!("Windows SDK rc.exe not found; required for MSVC release build");
            }
            println!("cargo:warning=Windows SDK rc.exe not found; skipping icon/version resource");
        }
        println!("cargo:rustc-link-arg-bin=rdir=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=rdir=/MANIFESTINPUT:{}",
            manifest_path.display()
        );
        // Restrict static dependent DLL resolution to %SystemRoot%\System32 before main() runs.
        println!("cargo:rustc-link-arg-bin=rdir=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-bin=rdir=/CETCOMPAT");
        println!("cargo:rustc-link-arg-bin=rdir=/DYNAMICBASE");
        println!("cargo:rustc-link-arg-bin=rdir=/HIGHENTROPYVA");
        println!("cargo:rustc-link-arg-bin=rdir=/NXCOMPAT");
    } else if target_env == "gnu" {
        if profile == "release" {
            println!(
                "cargo:warning=Building release on MinGW GNU; official security-hardened releases require MSVC (/DEPENDENTLOADFLAG:0x800 + CFG)"
            );
        }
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

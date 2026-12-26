use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=rdir.manifest");
    println!("cargo:rerun-if-changed=rdir.rc");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let profile = env::var("PROFILE").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let manifest_path = manifest_dir.join("rdir.manifest");
    let rc_path = manifest_dir.join("rdir.rc");

    if target_env == "msvc" {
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

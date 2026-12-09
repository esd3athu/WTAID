//! Link the RTSS compatibility marker into the overlay executable.
//!
//! See `rtss.c` for why the marker exists. The object is linked directly rather
//! than through a static library so the linker cannot drop it as unreferenced.

fn main() {
    println!("cargo:rerun-if-changed=rtss.c");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut build = cc::Build::new();
    build.file("rtss.c").warnings(false);

    // MSVC is the release toolchain. GNU is accepted when a cross compiler is
    // installed; a Linux-only check then simply runs without the marker.
    let objects = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
        Ok("msvc") => build.compile_intermediates(),
        Ok("gnu") => match build.try_compile_intermediates() {
            Ok(objects) => objects,
            Err(error) => {
                println!("cargo:warning=RTSS marker not linked: {error}");
                return;
            }
        },
        _ => return,
    };

    for object in objects {
        println!("cargo:rustc-link-arg={}", object.display());
    }
}

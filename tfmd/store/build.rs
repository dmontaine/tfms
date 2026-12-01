// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

// Links the distribution's libsqlcipher (dynamic; pkg-config name `sqlcipher`).
fn main() {
    println!("cargo:rustc-link-lib=sqlcipher");
    println!("cargo:rerun-if-changed=build.rs");
}

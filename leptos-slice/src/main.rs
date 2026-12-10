//! Build glue for `cargo leptos`: it needs a server bin, but the real server
//! is the app in the parent crate, which mounts `render()` on its own router.

#[cfg(feature = "ssr")]
fn main() {
    print!("{}", leptos_slice::render("ok"));
}

#[cfg(not(feature = "ssr"))]
fn main() {}

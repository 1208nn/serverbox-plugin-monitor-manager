//! `shy.monitor` — install, upgrade and configure the ServerBox Monitor on the
//! host ServerBox connects to.
//!
//! A *target* names what is managed: `user` (the login account), `user:<name>`
//! (another account, installed through `runuser`) or `system`/`openrc`
//! (`/opt`, root). Long operations run as `sbm:app/jobs` so their output
//! streams; anything outside the login account goes through `sbm:app/root`.

mod l10n {
    sbm_plugin_sdk::define_l10n!("l10n.toml");
}
mod config;
#[cfg(target_arch = "wasm32")]
mod host;
mod scripts;
mod ui;

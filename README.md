# Monitor Manager — a ServerBox plugin

Install, upgrade, restart and configure the ServerBox Monitor on a Linux
server, including Tailscale HTTPS serving and plaintext-HTTP access.

## Design

- **Least privilege.** The login account is managed with `process`; system
  targets and other accounts go through `root` (sudo-confirmed). Install,
  upgrade, uninstall and restart run as `sbm:app/jobs`, so their output streams
  and no button waits on the service.
- **A target's unit is not trusted.** The paths and binary of another account
  come from /etc/passwd and the installer's own conventions, never from that
  account's writable unit; only a binary owned by root or the login account is
  ever run for its version.
- **Localized.** All 17 ServerBox locales live in `l10n.toml` and are loaded
  at compile time with `define_l10n!`.
- **Config edits.** Changing `[server] host` or `[remote_access] allow_insecure`
  updates just that setting and asks for a restart. The installer's `.env` sets
  `SBM_HOST`, which outranks `[server] host`, so the listen address is read
  from and written to `.env` when it sets one. Serve is managed separately.
- **Tailscale HTTPS.** The panel checks whether Tailscale serves the Monitor port
  over HTTPS and shows the URL; it does not check the TLS handshake.

## Layout

```
manifest.json      metadata, permissions, cardSlot
Cargo.toml         standalone crate, sbm_plugin_sdk + serde_json
l10n.toml          17-locale UI strings
wit/plugin.wit     imports host/shell/root/job/store, exports sbm:app/ui + jobs
src/lib.rs         entry module
src/ui.rs          declarative UI, sheets, card
src/host.rs        action handlers, jobs, store (wasm32 only)
src/plan.rs        which installer invocation a target gets (host-testable)
src/config.rs      config.toml edits and initial password parsing
src/serve.rs       Tailscale serve mapping
src/scripts.rs     shell scripts used by the host layer
src/detect.sh      the status probe DETECT embeds
```

## Build

```sh
rustup target add wasm32-wasip2
cargo test
cargo clippy --target wasm32-wasip2 -- -D warnings
python3 scripts/plugin-dev.py pack --build . -o monitor_manager.fsba
```

## Hot reload

Enable **Plugins → Reload** in the App, then:

```sh
python3 scripts/plugin-dev.py watch --url http://<host>:<port> --token <hex> --build .
```

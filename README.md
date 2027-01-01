# Monitor Manager — a ServerBox plugin

Install, upgrade, restart and configure the ServerBox Monitor on a Linux
server, including Tailscale HTTPS serving and plaintext-HTTP access.

## Design

- **Least privilege.** The login account is managed with `process`; system
  targets and other accounts go through `root` (sudo-confirmed). Long install,
  upgrade and uninstall operations stream through `jobs`.
- **Localized.** All 17 ServerBox locales live in `l10n.toml` and are loaded
  at compile time with `define_l10n!`.
- **Config edits.** Changing `[server] host` or `[remote_access] allow_insecure`
  updates just that setting and restarts Monitor. Serve is managed separately.
- **Tailscale HTTPS.** The panel checks the HTTPS mapping, local backend listener
  and tailnet listeners on the Monitor port. A single bound family is shown as
  IPv4 or IPv6. This checks sockets, not the TLS handshake.

## Layout

```
manifest.json      metadata, permissions, cardSlot
Cargo.toml         standalone crate, sbm_plugin_sdk + serde_json
l10n.toml          17-locale UI strings
wit/plugin.wit     imports host/shell/root/job/store, exports sbm:app/ui + jobs
src/lib.rs         entry module
src/ui.rs          declarative UI, sheets, card
src/host.rs        action handlers, jobs, store (wasm32 only)
src/config.rs      config.toml edits and initial password parsing
src/serve.rs       Tailscale mapping and listener checks
src/scripts.rs     shell scripts used by the host layer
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

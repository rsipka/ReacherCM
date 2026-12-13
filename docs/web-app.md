# Web app (beta)

The web app is Reacher CM in a browser. It is served by a Reacher CM Sync server under `/web/` on the server's own hostname and uses the same account. It lists your sessions read-only and opens SSH and Telnet sessions in the browser through a Reacher Link agent, also through SSH jump hosts, with an SFTP file browser and several sessions in tabs.

## How it keeps your vaults private

- **Sign-in**: OAuth with PKCE as the client `reachercm-web`, returning to `/web/oauth/callback`. The Sync server only lets accounts with two-factor sign-in or a passkey approve it, and checks again at every token refresh.
- **Vault keys**: the browser is approved from a device that already has your vaults, with the same request and 6-digit code as a new phone (`/api/v1/vault-device-links`). The approving device sends the vault identity sealed for that request; the server only relays ciphertext.
- **What the browser keeps**: in IndexedDB, the sign-in and the identity's copy sealed by your master password (Argon2id, 64 MiB). The identity key itself is dropped on arrival. An account without a master password cannot be approved here.
- **Opening vaults**: the master password opens the identity inside WebAssembly (`src-tauri/crates/vault-reader`, built from the app's vault formats), which then opens the personal vault and organization vaults. JavaScript only gets the decrypted items, never a key. An organization vault's key must come from the owner the approving device verified.
- The page locks after 15 minutes without use, and *Sign out* revokes the browser's device on the server and clears everything it kept.

## SSH and Telnet in the browser

A browser cannot open TCP connections, so the web app reaches servers through a **Reacher Link agent**. SSH and Telnet sessions can be opened; each opens in a tab of its own, and tabs keep running while you look at another one or at the session list.

- **Route**: the session's *Connect through* is followed. It may start with a Reacher Link agent on the same Sync server; a route without one asks which of your agents to use. After it can come SSH jump hosts: saved SSH sessions (the first one by its own *Connect through*, as in the app, then its own jump hosts) and typed-in SSH servers. An SSH session's own jump hosts come last. Proxies and WireGuard tunnels can't run in a browser, so such a session says it can't be opened.
- **Connecting**: the page asks the Sync server for a one-time pass for the agent and the first host and port on the way (`POST /api/v1/link/passes`, same 2FA rule and agent rules as the app), opens the hub WebSocket (`/link/v1/connect`) and runs TLS 1.3 pinned to the agent's key inside it. SSH runs inside that TLS, in WebAssembly (`src-tauri/crates/web-ssh`, russh); each further hop is an SSH connection inside a `direct-tcpip` channel of the one before (like `ssh -J`). The hub and the Sync server only see ciphertext.
- **Host keys**: nothing is sent to a server before you accept its key, on every hop. Keys saved with a saved session (`host_keys`) and keys you trusted in this browser are checked; a new key asks you, a changed key blocks the connection.
- **Login**: each hop's saved password or key (or its linked credential) is tried once, then the page asks for a user and password, or the key's passphrase. Keyboard-interactive with the password is tried when plain password login is refused. A login kept only in a password manager is asked for.
- **Telnet** uses the app's own Telnet code (`src-tauri/src/telnet/protocol.rs`, built into the WebAssembly): the session's mode (active, passive, raw TCP), Enter and Backspace settings, window size, and the saved user name and password typed in at the device's prompts during the first minute.
- **Files**: *Files* beside an SSH terminal opens an SFTP browser on the same connection: folders, upload (button or drag and drop), download, new folder, rename and delete.
- The terminal is xterm.js and follows the window size. Closing a tab or locking the page ends its connections.

Not yet: keys stored only on another device, agent forwarding, port forwarding, RDP and VNC.

The app's tests open bundles, organization keys, password copies and device approvals that the app itself writes with this reader, so the two cannot drift apart.

## Releases

Every release (stable, dev and nightly; `build-web` in `.github/workflows/release.yml`) attaches `reachercm-web.tar.gz` (the contents of `build/web`, with `version.json`), its `.sha256` and a `.sig` made with the app's update signing key. The Sync server's `web` service installs it from there and checks for newer builds; see the Sync server's `docs/web-app.md`.

## Build

Needs the `wasm32-unknown-unknown` Rust target, `wasm-bindgen-cli` of the version in `src-tauri/crates/vault-reader/Cargo.lock` (`web-ssh` uses the same) and clang (`ring` compiles C for WebAssembly, which gcc can't; GitHub's runners already have it):

```sh
sudo apt install clang   # Fedora: sudo dnf install clang; macOS: xcode-select --install
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version>
npm run web:build   # output in build/web
npm run web:check   # type check
```

Copy `build/web` into the directory the Sync server's `web` service serves (`WEB_APP_BUILD`); see the Sync server's `docs/web-app.md` for the service and the reverse proxy.

`npm run web:dev` serves it at `http://localhost:1430/web/` and sends `/api` and `/oauth` to `SYNC_URL` (default `http://127.0.0.1:8080`).

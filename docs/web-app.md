# Web app (beta)

The web app is Reacher CM in a browser. It is served by a Reacher CM Sync server under `/web/` on the server's own hostname and uses the same account. It lists your sessions read-only and opens SSH sessions in the browser through a Reacher Link agent.

## How it keeps your vaults private

- **Sign-in**: OAuth with PKCE as the client `reachercm-web`, returning to `/web/oauth/callback`. The Sync server only lets accounts with two-factor sign-in or a passkey approve it, and checks again at every token refresh.
- **Vault keys**: the browser is approved from a device that already has your vaults, with the same request and 6-digit code as a new phone (`/api/v1/vault-device-links`). The approving device sends the vault identity sealed for that request; the server only relays ciphertext.
- **What the browser keeps**: in IndexedDB, the sign-in and the identity's copy sealed by your master password (Argon2id, 64 MiB). The identity key itself is dropped on arrival. An account without a master password cannot be approved here.
- **Opening vaults**: the master password opens the identity inside WebAssembly (`src-tauri/crates/vault-reader`, built from the app's vault formats), which then opens the personal vault and organization vaults. JavaScript only gets the decrypted items, never a key. An organization vault's key must come from the owner the approving device verified.
- The page locks after 15 minutes without use, and *Sign out* revokes the browser's device on the server and clears everything it kept.

## SSH in the browser

A browser cannot open TCP connections, so the web app reaches SSH servers through a **Reacher Link agent**. A session whose *Connect through* is a single Reacher Link agent step on the same Sync server uses that agent; a session that connects directly asks which of your agents to use. Other routes (WireGuard, proxies, SSH jump hosts, more than one step) say they can't be opened in the browser yet.

- **Connecting**: the page asks the Sync server for a one-time pass for the agent, host and port (`POST /api/v1/link/passes`, same 2FA rule and agent rules as the app), opens the hub WebSocket (`/link/v1/connect`) and runs TLS 1.3 pinned to the agent's key inside it. SSH runs inside that TLS, in WebAssembly (`src-tauri/crates/web-ssh`, russh), so the hub and the Sync server only see ciphertext.
- **Host key**: nothing is sent to the server before you accept its key. Keys saved with the session (`host_keys`) and keys you trusted in this browser are checked; a new key asks you, a changed key blocks the connection.
- **Login**: the session's saved password or key (or its linked credential) is tried once, then the page asks for a user and password or a pasted private key. Keyboard-interactive with the password is tried when plain password login is refused.
- The terminal is xterm.js and follows the window size. Closing the tab or locking the page ends the connection.

Not yet: multi-step routes, keys stored only on another device, agent forwarding, SFTP, several sessions at once.

The app's tests open bundles, organization keys, password copies and device approvals that the app itself writes with this reader, so the two cannot drift apart.

## Releases

Every release (stable, dev and nightly; `build-web` in `.github/workflows/release.yml`) attaches `reachercm-web.tar.gz` (the contents of `build/web`, with `version.json`), its `.sha256` and a `.sig` made with the app's update signing key. The Sync server's `web` service installs it from there and checks for newer builds; see the Sync server's `docs/web-app.md`.

## Build

Needs the `wasm32-unknown-unknown` Rust target and `wasm-bindgen-cli` of the version in `src-tauri/crates/vault-reader/Cargo.lock` (`web-ssh` uses the same):

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version>
npm run web:build   # output in build/web
npm run web:check   # type check
```

Copy `build/web` into the directory the Sync server's `web` service serves (`WEB_APP_BUILD`); see the Sync server's `docs/web-app.md` for the service and the reverse proxy.

`npm run web:dev` serves it at `http://localhost:1430/web/` and sends `/api` and `/oauth` to `SYNC_URL` (default `http://127.0.0.1:8080`).

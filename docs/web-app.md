# Web app (beta)

The web app is Reacher CM in a browser. It is served by a Reacher CM Sync server under `/web/` on the server's own hostname and uses the same account. This first version lists your sessions read-only; connecting from the browser comes later.

## How it keeps your vaults private

- **Sign-in**: OAuth with PKCE as the client `reachercm-web`, returning to `/web/oauth/callback`. The Sync server only lets accounts with two-factor sign-in or a passkey approve it, and checks again at every token refresh.
- **Vault keys**: the browser is approved from a device that already has your vaults, with the same request and 6-digit code as a new phone (`/api/v1/vault-device-links`). The approving device sends the vault identity sealed for that request; the server only relays ciphertext.
- **What the browser keeps**: in IndexedDB, the sign-in and the identity's copy sealed by your master password (Argon2id, 64 MiB). The identity key itself is dropped on arrival. An account without a master password cannot be approved here.
- **Opening vaults**: the master password opens the identity inside WebAssembly (`src-tauri/crates/vault-reader`, built from the app's vault formats), which then opens the personal vault and organization vaults. JavaScript only gets the decrypted items, never a key. An organization vault's key must come from the owner the approving device verified.
- The page locks after 15 minutes without use, and *Sign out* revokes the browser's device on the server and clears everything it kept.

The app's tests open bundles, organization keys, password copies and device approvals that the app itself writes with this reader, so the two cannot drift apart.

## Build

Needs the `wasm32-unknown-unknown` Rust target and `wasm-bindgen-cli` of the version in `src-tauri/crates/vault-reader/Cargo.lock`:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <version>
npm run web:build   # output in build/web
npm run web:check   # type check
```

Copy `build/web` into the directory the Sync server's `web` service serves (`WEB_APP_BUILD`); see the Sync server's `docs/web-app.md` for the service and the reverse proxy.

`npm run web:dev` serves it at `http://localhost:1430/web/` and sends `/api` and `/oauth` to `SYNC_URL` (default `http://127.0.0.1:8080`).

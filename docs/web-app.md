# Web app (beta)

The web app is Reacher CM in a browser. It is served by a Reacher CM Sync server under `/web/` on the server's own hostname and uses the same account. It opens your personal and organization vaults, lets you edit them, and opens SSH, Telnet, RDP and VNC sessions in tabs through a Reacher Link agent, also through SSH jump hosts. Running the server side is described in the Sync server's [web app](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/web-app.md) page.

## What it does

- **Session list** like the app's sidebar: each vault (the personal one is *Private*) with nested folders, folder icons and colours, OS logos, favourites, tag markers and `tag:`/`type:` search. *Sessions* and *Credentials* tabs; *SSH keys* and *Trash* have their own buttons. On a phone the list and a session take turns.
- **Editing**: right-click (long-press) a session, folder or vault to add, edit, duplicate, move to Trash or restore, and to manage saved credentials, SSH keys (import, copy the public key) and tag looks. The session editor uses the app's labels: login from a folder's credential, the session's own login or *Each person's own login*, *Connect through* (Reacher Link agents, saved SSH sessions and proxies), tab colour, and per-type options (terminal type, Backspace, cursor, Telnet mode, RDP size, colours, layout and more). Fields the web app doesn't edit are kept. Edits are encrypted in the browser and merge with other devices' changes; viewers of a shared vault see it read-only. A folder's *Edit folder…* sets its icon, tab colour and login. Several sessions can be selected (Ctrl/Cmd+click, Shift+click, or *Select sessions*) and edited together, moved to a folder or another vault (saved credentials copied or unlinked), or trashed; with a mouse, sessions and folders can be dragged into folders and sessions into order. Editors show previous passwords, and the *Credentials* tab has folders.
- **Preferences** in the header change the account's synced language, theme, terminal font and size, cursor, scrollback, default terminal colours, line numbers and times, and session logging.
- **Sign out** closes the vaults and sessions but keeps the browser approved, so the master password opens them again. **Forget this browser** (on the unlock screen) removes it from the account; the next sign-in needs a new approval.

## How it keeps your vaults private

- **Sign-in**: OAuth with PKCE as the client `reachercm-web`, returning to `/web/oauth/callback`. The Sync server only lets accounts with two-factor sign-in or a passkey approve it, and checks again at every token refresh.
- **Vault keys**: the browser is approved from a device that already has your vaults, with the same request and 6-digit code as a new phone (`/api/v1/vault-device-links`). The approving device sends the vault identity sealed for that request; the server only relays ciphertext.
- **What the browser keeps**: in IndexedDB, the sign-in and the identity's copy sealed by your master password (Argon2id, 64 MiB). The identity key itself is dropped on arrival. An account without a master password cannot be approved here.
- **Opening vaults**: the master password opens the identity inside WebAssembly (`src-tauri/crates/vault-reader`, built from the app's vault formats), which then opens the personal vault and organization vaults. JavaScript only gets the decrypted items, never a key. An organization vault's key must come from the owner the approving device verified.
- The page locks after 15 minutes without use (typing counts as use). *Forget this browser* revokes the browser's device on the server and clears everything it kept.

## Sessions in the browser

A browser cannot open TCP connections, so the web app reaches servers through a **Reacher Link agent**. SSH, Telnet, RDP and VNC sessions can be opened; each opens in a tab of its own, and tabs keep running while you look at another one or at the session list.

- **Route**: the session's *Connect through* is followed. It may start with a Reacher Link agent on the same Sync server; a route without one asks which of your agents to use. After it can come SOCKS5, SOCKS4 and HTTP CONNECT proxies and SSH jump hosts in any order: saved SSH sessions (the first one by its own *Connect through*, as in the app, then its own jump hosts or its older single proxy) and typed-in SSH servers. An SSH session's own jump hosts (or, without them, its older proxy setting) come last. WireGuard tunnels can't run in a browser, so such a session says it can't be opened. A proxy password kept only in a password manager can't be fetched either; the page says so.
- **Connecting**: the page asks the Sync server for a one-time pass for the agent and the first host and port on the way (`POST /api/v1/link/passes`, same 2FA rule and agent rules as the app), opens the hub WebSocket (`/link/v1/connect`) and runs TLS 1.3 pinned to the agent's key inside it. SSH runs inside that TLS, in WebAssembly (`src-tauri/crates/web-ssh`, russh); each further hop is an SSH connection inside a `direct-tcpip` channel of the one before (like `ssh -J`). A proxy is asked for the next host on the connection to it (from the agent, or from the SSH server before it), also in WebAssembly, so the pass names the first proxy when the route starts with one. The hub and the Sync server only see ciphertext.
- **Host keys**: nothing is sent to a server before you accept its key, on every hop. Keys saved with a saved session (`host_keys`) and keys you trusted in this browser are checked; a new key asks you, a changed key blocks the connection.
- **Login**: each hop's saved password or key (or its linked credential) is tried once, then the page asks for a user and password, or the key's passphrase. Keyboard-interactive with the password is tried when plain password login is refused. A login kept only in a password manager is asked for.
- **Telnet** uses the app's own Telnet code (`src-tauri/src/telnet/protocol.rs`, built into the WebAssembly): the session's mode (active, passive, raw TCP), Enter and Backspace settings, window size, and the saved user name and password typed in at the device's prompts during the first minute.
- **Files**: *Files* beside an SSH terminal opens an SFTP browser on the same connection: folders, upload (button or drag and drop; replacing a file asks first, files over 512 MiB are left to the app), download, new folder, rename and delete.
- **RDP** logs in with NLA (or TLS for servers such as xrdp), asks about the server's certificate the first time as the app does, and asks for a password when none is saved or it is refused. **VNC** covers VNC passwords and Mac logins (Apple's own only when the last step is an SSH jump host), and the session's encryption: VeNCrypt (X509None, X509Vnc, X509Plain, using the app's own code) or TLS from the first byte (as an iDRAC with SSL encryption wants). Its certificate is checked against the ones the session trusts and the ones trusted in this browser; a new one asks first, as for RDP (a browser can't check it against the system's certificate authorities as the app does). The desktop is drawn in the tab with keyboard, mouse, wheel, Ctrl+Alt+Del and text clipboard; an RDP desktop follows the tab's size where the server allows it.
- The terminal is xterm.js and follows the window size. Closing a tab or locking the page ends its connections.
- **Split view**: *Split right* / *Split down* in a session's bar, or drag a tab from the tab bar onto the session area (beside a pane, in it, or along a whole side); dividers move; *Remove from split* and *Back to one* undo it. Below 900 px of window width only the focused pane shows. The rules are the app's (`src/lib/terminal/split.ts`).
- **Broadcast input**: the broadcast button adds a terminal tab; what is typed, pasted or tapped on the key row in a chosen terminal also goes to the other chosen ones (`src/lib/terminal/broadcast.ts`, so mouse reports and the terminal's answers stay where they are). A bar above the terminals says what typing does and stops it. Nothing is saved.
- **Terminal colours**: a session's own terminal theme (session editor, *Terminal*) wins, then the account's default terminal theme, then the app theme's terminal colours, as in the app. The app themes' colours and the bundled iTerm2 schemes are offered; your own themes stay in the app (a session using one gets the default here).
- **Command history** (history button or Ctrl+Shift+R, unless the synced *Command picker* is off): earlier commands newest first, each once, filtered as you type; Enter pastes, Ctrl+Enter pastes and runs, Ctrl+C copies, Tab switches between this session and all. A picked command goes to that terminal only, even during a broadcast; a command of several lines is pasted whole only when the terminal takes bracketed paste, otherwise it is copied. It lists the account's synced history when *Sync history with your account* is on (read from Sync and opened in the browser with the personal vault's key), commands typed in this page's terminals when *Save terminal history* is on (found with the app's recorder code, kept only until the page locks, not uploaded), and on SSH tabs the server's own shell history (*Server history in the picker*; Atuin, fish, zsh or bash, lines that look like secrets left out). The first opening after unlock reads the whole synced history; later ones read only what is new.
- **Find** (magnifier button or Ctrl+Shift+F) searches the scrollback: Enter for the next match, Shift+Enter for the one before, Escape closes.
- **Line numbers and times** follow the synced *Line numbers* and *Timestamps* settings; phones and tablets hide them unless *Show on phones and tablets* is on, and each tab can show or hide them from its bar.
- **Session logging** follows the synced *Log terminal sessions to a file* (printable or all output), its file name pattern and date line, but a page can't write to a folder: the log is kept with the tab (up to 64 MiB) and saved as a download from the tab's log button, which also pauses, stops, starts logging for a tab that isn't logged, and opens the log viewer (Screen, Text, Codes, as in the app; it can also open a log file from this computer). Masking secrets is the app's: with *Mask secrets in text logs* on, the browser logs a tab only when you start an unmasked log from its log button. Log files opened here are limited to 64 MiB, and the viewer keeps at most about 12 million cells of a replay (the oldest rows go first). The log is gone when the tab closes unless saved.

Stays in the app: WireGuard in routes, proxy passwords kept in a password manager, keys stored only on another device, agent forwarding, port forwarding, and RDP's newer graphics pipeline, sound, drives and Kerberos.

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

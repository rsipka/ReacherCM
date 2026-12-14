<p align="center">
  <img src="src-tauri/icons/128x128.png" alt="Reacher CM" width="80" />
</p>

<h1 align="center">Reacher CM</h1>

<p align="center">
  A personal fork of <a href="https://github.com/alexandrosnt/Reach">Reach</a>, the modern, cross-platform SSH client and remote management tool, with additional features.
</p>

<p align="center">
  <a href="https://rsipka.github.io/ReacherCM/">Website</a> · <a href="https://github.com/rsipka/ReacherCM/releases">Download</a> · <a href="https://github.com/rsipka/ReacherCM/issues">Report a Bug</a> · <a href="https://github.com/alexandrosnt/Reach">Upstream Reach</a>
</p>

> **Reacher CM is built on Reach** by [Alexander Nt.](https://github.com/alexandrosnt) and the
> [Reach contributors](https://github.com/alexandrosnt/Reach/graphs/contributors).
> Reacher CM is a personal fork that adds features of its own on top. If you don't
> need what Reacher CM adds, use [Reach](https://github.com/alexandrosnt/Reach) itself. Some features
> are based on the [ReachQ](https://github.com/CPTProgrammer/ReachQ) fork by CPTProgrammer.
>
> **AI-assisted:** most of the code Reacher CM adds is written with AI coding tools
> ([Claude Code](https://claude.com/claude-code)), reviewed and tested by the maintainer.
>
> Reacher CM has its own app id, data folder and keychain entries, so it installs and runs next to
> Reach. It starts empty. See the [migration guide](docs/import-and-migration.md) to bring over your data.

---

## Documentation

- [Sync, backup, and recovery](docs/sync.md): sync locations, Sync accounts, adding devices, organization vaults, recovery
- [Import and migration](docs/import-and-migration.md)
- [Platform compatibility](docs/platform-compatibility.md)
- [Web app (beta)](docs/web-app.md)
- [Reacher CM Sync](https://github.com/rsipka/ReacherCM-Sync): run your own Sync server, Reacher Link hub and web app
- [Contributing](CONTRIBUTING.md), [releases](.github/dev-release.md) and [CI runners](.github/ci-runners.md)

## Why Reacher CM?

Reach, which Reacher CM is built on, is an SSH client built from scratch: native Rust networking, a fast UI, encrypted storage, and apps for Windows, macOS, Linux, Android and iOS. Local use requires no account. A Reacher CM Sync server account is required for account-based sync.

Reacher CM turns it into a connection manager for many kinds of machines: more session types, saved credentials shared by many sessions, password managers, routes through tunnels and jump hosts, organization vaults on your own Sync server, and imports from other tools.

## Added in Reacher CM

- **More session types**: Telnet, serial, VNC with macOS login, SPICE (and Proxmox's `.vv` files), X11 desktops, FTP/FTPS, SFTP and SCP, web sessions for management pages, WinBox, Proxmox VE and Backup Server, and server management over Redfish (iDRAC, iLO and others) with remote and text consoles.
- **Connect through**: chain a WireGuard tunnel, SOCKS or HTTP proxies, SSH jump hosts (saved or typed in) and [Reacher Link](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/reacher-link.md) agents on supported session types, databases and Kubernetes clusters ([routing limits](docs/platform-compatibility.md#connect-through-limits)). Several addresses per session, picked by hand or automatically.
- **Your own Sync server**: [Reacher CM Sync](https://github.com/rsipka/ReacherCM-Sync) adds accounts, end-to-end encrypted personal and organization vaults with key rotation, device approval by code or QR, synced settings and terminal history, and a [web app](docs/web-app.md) (beta). Vaults can also sync through a folder, SFTP, Git, SMB, S3 or Turso, and work offline. [Set up sync](docs/sync.md).
- **Imports** from Remote Desktop Manager, mRemoteNG, MobaXterm, PuTTY, WinSCP and Tabby.
- **Saved credentials** used by many sessions, folders and jump hosts, with folders and password history, and **password managers** (Passbolt, 1Password, Bitwarden, KeePass) instead of a copy.
- **SSH keys managed for you**: generate, sync to chosen devices, deploy, rotate and remove on servers, and see authorized keys across many servers. Post-quantum key exchange, saved host keys per session, X11 forwarding.
- **Organizing many sessions**: folders with icons and colours, tags, favorites, search with `tag:`/`type:`/`folder:`/`is:` filters, bulk edit, compare, clone, move between vaults, a synced trash, and notes and custom fields per session.
- **Terminal**: tmux, Byobu and Zellij sessions that survive a dropped connection, broadcast input, split panes in any direction, floating windows and multi-monitor layouts, tab colours, command history beside the cursor (including Atuin), line numbers and times, error and address highlighting, ZMODEM, a session log viewer, and hundreds of colour schemes.
- **Remote desktop**: RDP clipboard with pictures and files, RemoteApp, RD Gateway, shared drives, Kerberos login, newer picture formats, and FreeRDP as an alternative.
- **Files**: a dual-pane file manager with copy/move dialogs, view, edit and compare.
- **Tools**: ping, port scan and Wake-on-LAN, local TFTP/FTP/SFTP/HTTP servers, screenshots of a session, server monitoring (also for MikroTik), Ansible and Terraform/OpenTofu workspaces.
- **Phones**: long-press menus, touch scrolling and selection, Face ID and fingerprint for vaults and SSH keys, and sessions a phone can't open greyed out.
- **Updates** you can switch off, with release, pre-release and nightly channels, signed **apt and dnf repositories**, a **Czech translation**, and **iOS** builds for LiveContainer.

See the [changelog](CHANGELOG.md) for details.

## Features

### Connect

- **SSH** with tabs, split panes and tab groups, rendered with WebGL.
- **OpenSSH configuration import** with ProxyJump, ControlMaster, and other options. ProxyCommand, Kerberos (GSSAPI), X11 forwarding, and hardware key options have [platform requirements](docs/platform-compatibility.md).
- **Remote Desktop (RDP), VNC and SPICE** in a tab. RDP shares the clipboard, files and a local folder as a drive. SPICE opens KVM/QEMU virtual machines, including Proxmox VE's and virt-manager's .vv files.
- **WSL distros and local shells** next to your servers, plus a **serial console** for routers and switches.
- **SSH host-key verification** prompts by default for new or changed keys. Imported OpenSSH policies can change that behavior. Weaker policies require explicit approval.

### Work

- **Command palette** (Ctrl+Shift+P): any session, tab, page, snippet or action in a few keystrokes.
- **SFTP explorer**: drag and drop, edit in place, compress and extract on the server, drag files straight to your desktop.
- **Port forwarding**: local and SOCKS proxies from the Tunnels panel, plus everything your ssh_config forwards.
- **Snippets** with Tab completion, and **Recipes**: parameterised scripts with a declared risk level, checked before they run.
- **Live server stats** (CPU, memory, disk, network, who's logged in) without installing an agent.
- **Session logging** to plain text files.

### Stay safe

- **Encrypted vault** for sessions, passwords and keys (XChaCha20-Poly1305, Argon2id), with optional encrypted cloud sync.
- **Master password**, plus unlock with Windows Hello, Touch ID, iOS Face ID, Android biometrics, or a FIDO2 security key on supported devices. Auto-lock when idle or when your computer locks.
- **Encrypted backups** of vaults, secrets, and settings require an export password. Restoring a full backup replaces current app data.
- **Zero-trust defaults**: anything that opens a door, like session sharing or the MCP server, stays off until you switch it on.

### DevOps

- **Databases**: PostgreSQL, MySQL, MariaDB, SQL Server, SQLite and Redis. A data grid, a schema-aware SQL editor, a table designer that shows the `ALTER` before it runs, and confirmations scaled to the risk. Connect directly or through an SSH session.
- **Containers and Kubernetes**: Docker, Podman, Compose, Kubernetes and Helm on the servers you already reach.
- **Ansible** and **OpenTofu**: run playbooks and plans with streaming output. On Windows, Ansible runs through WSL.

Databases, Containers, and Kubernetes are built in. Enable Ansible and OpenTofu in **Settings → DevOps**. Saved connections and projects are available under **Sessions → DevOps**.

### Collaborate

- **Session sharing**: two terminals side by side, peer to peer and end-to-end encrypted. The owner decides whether the other side can type.
- **MCP server**: hand a session to Claude Code, Cursor or any MCP client. Loopback only, with guards against writing blind or reading secrets.
- **AI assistant** with your own API key.

### Make it yours

- **Themes** that colour the whole app, not just the terminal, from a registry pinned by SHA-256.
- **Interface size** (Ctrl+= / Ctrl+-) for the whole window, separate from the terminal's text size.
- **Lua plugins** in a sandbox.
- **Ten languages**: English, Czech, German, Spanish, French, Italian, Greek, Bulgarian, Russian and Chinese.
- **A real phone app**: Esc, Ctrl, Alt and arrow keys above the keyboard, pinch to zoom, and a layout that respects notches and large text.

## Download

Get Reacher CM from its [releases page](https://github.com/rsipka/ReacherCM/releases):

- Windows: `.exe`, `.msi`
- macOS: `.dmg`, Apple silicon and Intel
- Linux: `.AppImage`, `.deb`, `.rpm`, `.flatpak` (x86-64)
- Android: `.apk`
- iPhone and iPad: unsigned `.ipa` for [LiveContainer](https://github.com/LiveContainer/LiveContainer) or sideloading. Add the source `https://raw.githubusercontent.com/rsipka/ReacherCM/update-feed/apps.json` in LiveContainer's Sources tab and each release shows up as an update.

The native desktop packages can check for updates from those releases. On Ubuntu, Debian, Fedora and RHEL, stable releases are also available from the signed apt and dnf repositories (both also have a dev channel). Setup is on the [website](https://rsipka.github.io/ReacherCM/#linux).

Debian and Ubuntu:

```bash
curl -fsSL https://rsipka.github.io/ReacherCM/reachercm-packages.asc \
  | sudo gpg --dearmor -o /usr/share/keyrings/reachercm.gpg
echo "deb [signed-by=/usr/share/keyrings/reachercm.gpg] https://rsipka.github.io/ReacherCM/apt ./" \
  | sudo tee /etc/apt/sources.list.d/reachercm.list
sudo apt update && sudo apt install reacher-cm
```

For dev builds, use `apt-dev` in place of `apt`. A downloaded `.deb` installs with `sudo apt install ./ReacherCM_*_amd64.deb`; Debian checks the repository index, not the package file, so it needs no key.

Fedora and RHEL: the `.rpm` is signed. Newer Fedora releases (RPM 6) refuse unsigned packages, so import the key before installing a downloaded file:

```bash
sudo rpm --import https://rsipka.github.io/ReacherCM/reachercm-packages.asc
sudo dnf install ./reacher-cm-*.rpm
```

Or add the dnf repository (stable in `rpm/`, dev builds in `rpm-dev/`):

```bash
sudo tee /etc/yum.repos.d/reachercm.repo <<'EOF'
[reachercm]
name=Reacher CM
baseurl=https://rsipka.github.io/ReacherCM/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://rsipka.github.io/ReacherCM/reachercm-packages.asc
EOF
sudo dnf install reacher-cm
```

Flatpak update notifications open the matching bundle download in your browser. To install or update, run `flatpak install --user --or-update ./ReacherCM_X.Y.Z_amd64.flatpak` with the downloaded filename.

## Built with

[Tauri 2](https://v2.tauri.app), Rust and Svelte 5. The SSH stack is pure Rust ([russh](https://github.com/warp-tech/russh)), with no OpenSSH dependency, and the UI uses the system webview instead of a bundled Chromium, so Reacher CM stays small and light.

| | |
|---|---|
| **Backend** | Rust, Tokio, russh |
| **Frontend** | Svelte 5, SvelteKit, TypeScript, Tailwind CSS 4 |
| **Terminal** | xterm.js with WebGL |
| **Crypto** | XChaCha20-Poly1305, Argon2id, X25519 |

### Build from source

You'll need [Rust](https://rustup.rs), [Node.js 22+](https://nodejs.org) and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.

```bash
git clone https://github.com/rsipka/ReacherCM.git
cd ReacherCM
npm ci
npm run tauri dev     # run it
npm run tauri build   # package it
```

See the [contributor guide](CONTRIBUTING.md) for project-specific dependencies, local checks, and CI.

## Community

- **[Reacher CM issues](https://github.com/rsipka/ReacherCM/issues)**: bugs in Reacher CM and in the features it adds.
- **[Reach issues](https://github.com/alexandrosnt/Reach/issues)**: bugs that Reach has too belong upstream. For a larger change, open an issue there first.
- **[Changelog](CHANGELOG.md)**: what changed in each release.

Pull requests, translations and recipes for the [registry](https://github.com/rsipka/ReacherCM-Registry) are all welcome.

## Support Reach

Reacher CM exists because of Reach. Reach is free and MIT licensed, and it stays that way: nothing is or ever will be paywalled. It's built in spare time with no budget, which is why the installers aren't code-signed yet. If Reach saves you time, **[GitHub Sponsors](https://github.com/sponsors/alexandrosnt)** helps pay for a signing certificate, test hardware, and more evenings spent on Reach. A good bug report or telling a colleague helps just as much.

## Contributors

Thank you to everyone who has sent code to Reach, which Reacher CM is built on. The picture is drawn from the repository's own contributor list, so a merged pull request puts you in it (it can take a few days to show).

<a href="https://github.com/alexandrosnt/Reach/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=alexandrosnt/Reach&max=100" alt="Contributors to Reach" />
</a>

## License

[MIT](LICENSE)

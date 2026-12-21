# Platform compatibility

This table covers common differences between Windows, macOS, Linux, Android, and iOS. Feature availability also depends on the remote server and on local permissions or hardware.

| Capability | Windows, macOS, and Linux | Android and iOS |
| --- | --- | --- |
| SSH and Telnet | Supported | Supported |
| Local shells and WSL | Local shells on all three. WSL on Windows. | Remote terminals only |
| Serial sessions and WinBox | Supported | Desktop only |
| RDP, VNC and SPICE | Supported | Supported |
| RDP audio | Supported | Desktop only |
| RDP file clipboard | Desktop clipboard and drag-and-drop | Use the session's file picker to send files and its download action to save them. |
| Full-pane file manager and FTP, SFTP, SCP sessions | Supported | Supported |
| SSH X11 forwarding and X11 desktop sessions | Requires a local X server. Reacher CM can set one up on Windows. | Desktop only |
| OpenSSH local commands and Kerberos (GSSAPI) | Desktop support depends on the local command or Kerberos setup. | `ProxyCommand`, `LocalCommand`, and GSSAPI require desktop. |
| Immurok | [SSH integration](immurok.md) on all three desktops. Other features vary by platform. | Unavailable |
| SSH hardware-backed keys | Depends on the key, driver, and platform. PKCS#11 needs a provider library, and FIDO2 keys require a supported device. | Use another SSH authentication method for setups that need USB security keys or PKCS#11 middleware. |
| Biometric vault unlock | Windows Hello or Touch ID on supported devices and builds | Android biometrics, Face ID, or Touch ID on supported devices |
| Local Ansible and OpenTofu execution | Enable the tool in **Settings → DevOps** and install the required binary. Ansible uses WSL on Windows. | Running the local tools requires a desktop. |

Unsupported saved session types can remain visible in the list so you can edit, move, or sync them. You can hide them under **Settings → Sessions**.

See the [iOS build and sideloading guide](../src-tauri/ios/README.md) and the [Sync guide](sync.md#add-a-phone-tablet-or-another-computer) for mobile setup.

The [web app](web-app.md) (beta) runs in a browser and opens SSH, Telnet, RDP, VNC, Proxmox and server management sessions through Reacher Link agents.

## Connect through limits

*Connect through* works on network session types, database connections and Kubernetes clusters, with these limits:

- A WireGuard tunnel or a Reacher Link agent can only be the first step. Proxies and SSH jump hosts follow in any order.
- RDP through an RD Gateway connects to the gateway directly; the route is not used for that connection. *Open in FreeRDP* refuses a session that has both a route and an RD Gateway.
- Helm needs a saved SSH session as its way in and does not use *Connect through*.
- The [web app](web-app.md) follows Reacher Link agents, SOCKS/HTTP proxies and SSH jump hosts; sessions whose route has a WireGuard tunnel, or a proxy whose password is kept only in a password manager, can't be opened in a browser.
- Older app versions hide sessions whose route has a Reacher Link agent or an unsaved SSH step until they are updated. Nothing is lost.


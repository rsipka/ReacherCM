# Immurok on desktop

Pair the device in the Immurok companion and enable its SSH agent. On Windows, use the companion’s SSH agent toggle to let its service take over the OpenSSH pipe. ReacherCM does not stop or reconfigure Windows services.

1. On Windows or macOS, generate a key in the companion. On Linux you can also generate one directly in ReacherCM.
2. Open **Settings → Integrations → Immurok** and check the SSH agent. The companion may return cached public keys even when the device is offline.
3. In **Vault → SSH keys → Immurok**, refresh the list. Copy a public key or deploy it to a server where you already have access. Keep the existing login until you verify a new connection.
4. Choose **Agent** in a session or saved credential and select the Immurok fingerprint. Approve signing on the device when prompted. A pinned login requires the selected key, including on reconnect.

If a Windows check fails, confirm that the Immurok service is running and its SSH agent toggle is on. The system agent and Immurok use the same pipe name. ReacherCM checks the server process against the running ImmurokService before requesting keys or signatures. If Windows OpenSSH owns the pipe, the separate system agent choice remains available.

## SSH one-time codes

On macOS enable **imk CLI** in the companion. On Windows enable OTP and run ReacherCM as the companion’s owner. The SSH agent switch is separate.

When SSH asks for a one-time code, choose Immurok, select an account and touch the device if prompted. On macOS, the companion can reuse a recent fingerprint approval. You can star an account for a saved login to show it first next time. You still choose it each time. The preference stays on this computer and applies to that session, host, port and username.

On macOS and Windows the companion identifies accounts by name. Renaming an account clears the match. Reusing the same name can bring back the suggestion. If names are ambiguous or the companion is unavailable, enter the code manually.

## Password references

Enable **imk CLI** on macOS. On Windows, run ReacherCM as the companion’s owner. In **Settings → Password managers**, enable password managers and **Use Immurok for passwords** on each computer. **Test** lists API entry names without reading a password.

Choose Immurok in the password field and select an API entry dedicated to that login. Check the entry and destination on each approval, including separate requests for jump hosts and proxies. Touch the device if prompted. ReacherCM excludes its vault unlock entries from the picker.

Windows and macOS share references by exact name. Keep each name unique and never reuse it for another login. Reordering entries is safe, but replacing one under the same name changes the password the reference will read. Renaming an entry requires selecting it again.

Linux pins both the slot and the name. A synced reference from Linux cannot be used on Windows or macOS, or vice versa. If you need both formats, keep separate credentials. Editing a shared reference also changes it on other synced computers.

## Unlock the local vault

Set a master password and keep it available for recovery. Go to **Settings → Security → Unlock with Immurok**. Each computer needs its own enrollment.

- On Linux, ReacherCM creates a dedicated API entry automatically.
- On macOS, enable **imk CLI**. On Windows, run ReacherCM as the companion’s owner. Open **API keys** in Immurok and add a new entry with the exact name and value shown by ReacherCM. Include the entire value, starting with `RCM-vault-key-v1:`. Save it, then click **Verify** in ReacherCM within five minutes. Touch the device if prompted.

Treat the setup value like a password. It can unlock the vault with a copy of the local unlock data. Keep it out of clipboard history, screen recordings and shared notes. ReacherCM verifies the value by reading it back from Immurok. If you cancel or setup expires, remove the entry only when ReacherCM confirms cancellation and asks you to remove that exact name. Verification may already have finished.

Lock ReacherCM and choose Immurok to test it. A recent approval may allow the read without a new touch. Choose **Use password** to stop waiting. To disable the method, turn it off in ReacherCM and then remove the matching entry from Immurok.

## Device status

Open **Settings → Integrations → Immurok** and click **Check** next to **Device status**. Use **Refresh** after reconnecting or pairing. This check is independent of SSH key discovery and does not request authentication.

- On Windows, ReacherCM checks the running Immurok service, local pairing and the device report. A missing or mismatched pairing appears as **Unpaired**. If the device is claimed by another user or the connection cannot be confirmed, check the companion under the active Windows account.
- On macOS, **Bluetooth connected** means the companion sees a link. Check pairing and battery in the Immurok app. ReacherCM shows the companion’s reported firmware version when available.
- On all desktops, a dash means a reading is unavailable. An available companion may still report a disconnected device.

## ReacherCM support

| Feature | Linux | macOS | Windows |
| --- | --- | --- | --- |
| Discover keys, pin logins, sign and deploy public keys | Yes | Yes | Yes |
| Generate SSH keys | In ReacherCM | In companion | In companion |
| TOTP and preferred SSH accounts | Yes | Yes | Yes |
| API entry password references | Yes | Yes | Yes |
| Immurok vault unlock | Automatic setup | Guided setup | Guided setup |
| Connection and firmware | Yes | Yes | Yes |
| Pairing and battery | Yes | In companion | Yes |

## Companion interfaces

- [Linux](https://github.com/immurok/app-linux-rs/blob/v0.9.6-beta/crates/immurok-daemon/src/socket.rs) provides a dedicated agent plus management commands over a Unix socket. ReacherCM uses the companion’s metadata cache, including slot indexes, for password references.
- [macOS SSH](https://github.com/immurok/app-macos/blob/main/Sources/SSHAgentServer.swift) uses the current user’s `~/.immurok/agent.sock`. The [CLI socket](https://github.com/immurok/app-macos/blob/main/Sources/CLISocketServer.swift) supports listing names and reading OTP or API entries. Its list includes a count and a blank terminator. The [PAM socket](https://github.com/immurok/app-macos/blob/main/Sources/PAMSocketServer.swift) reports the Bluetooth link via `STATUS` and the cached firmware via `OTA:VERSION`.
- [Windows SSH](https://github.com/immurok/app-win/blob/main/ImmurokService/Ssh/SshAgentServer.cs) uses `\\.\pipe\openssh-ssh-agent`. The [CLI pipe](https://github.com/immurok/app-win/blob/main/ImmurokService/Ipc/CliServer.cs) supports name lists and owner-restricted reads. It closes after each response. The [management service](https://github.com/immurok/app-win/blob/main/ImmurokService/Ipc/CommandHandlers.cs) permits read-only `STATUS`, `PAIR:STATUS` and `INFO` queries and restricts key creation and import to trusted clients.

The name lists on macOS and Windows do not establish the Linux slot identity. Reusing an array position as a saved credential ID could select a different secret after a reorder. Vault enrollment also requires a trusted way to provision a dedicated random key. An SSH signature or a successful device status check cannot substitute for that operation.

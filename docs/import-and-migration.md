# Import and migration

Reacher CM installs alongside Reach with a separate data directory and keychain. Choose a full backup to move vault data and settings, a vault link to join an existing synced vault, or a session import to add selected connections.

## Move from Reach or another Reacher CM installation

- **Move vaults and settings.** Export an encrypted `.reachbackup` from the source installation. In Reacher CM, open **Settings → Backup**, select the file, enter its export password, and choose **Verify**. Check the preview before importing. A full restore replaces current app data, so export anything you need from the destination first.
- **Join an existing synced vault.** Use a trusted device's approval or vault link as described in the [Sync guide](sync.md#link-a-device-with-a-vault-link). Check provider and client compatibility before linking to an existing Reach setup, especially if a Turso vault uses the older format.
- **Add selected connections to an existing vault.** Use **Import sessions…** in the Sessions sidebar. This adds sessions to the selected vault. Review the destination before importing credentials into a shared vault.

## Import sessions

1. Select or unlock the destination vault in **Sessions**, then open **Import sessions…**.
2. Choose the source and provide the requested file or pasted text. If **Read from this computer** appears, you can use it to find local settings.
3. Review the preview, including skipped items and missing login details, and select which entries to import. Unsupported entries are reported in the preview. Where an importer offers a credentials option, review which sessions and folders will share the resulting saved credentials.
4. Open a sample of the imported sessions. Check addresses, jump hosts, user names, passwords and local key paths. Add any credentials or keys the export could not carry.

| Source | Input | What to check |
| --- | --- | --- |
| OpenSSH | `~/.ssh/config` | Import host definitions and review local key paths, command approvals, and platform-specific options. Copy or import any private keys separately when moving devices. |
| RDP hosts (Termix) | Termix JSON export or a JSON array of RDP hosts | The importer creates RDP sessions and leaves passwords for you to enter. |
| Remote Desktop Manager (RDM) | `.rdm`, `.xml`, or `.json` export without a master key | SSH, Telnet, RDP and VNC entries can bring over folders, notes and custom fields. If RDM omitted the usernames with the credentials, enter a fallback user name or import in batches by login. Re-enter passwords in Reacher CM. |
| mRemoteNG or mRemote | `confCons.xml` or an XML export | SSH, Telnet, RDP and VNC are supported. If a file uses a custom master password, enter it when prompted or proceed without passwords when the dialog offers that choice. |
| MobaXterm | `.mxtsessions` or `MobaXterm.ini` | SSH, Telnet, RDP and VNC sessions can bring over SSH gateways. Saved passwords come from the INI or local settings and may require the source master password. |
| PuTTY | Windows Registry `.reg` session export or local settings | SSH, Telnet and Raw sessions can bring over key paths and SSH proxies. PuTTY does not store session login passwords. |
| WinSCP | `WinSCP.ini` or `.reg` export | SFTP and SCP sites import as SSH sessions. Passwords protected by a WinSCP master password need to be entered again. |
| Tabby | `.yaml`, `.yml`, or `.json` configuration | SSH and Telnet profiles can bring over jump hosts. Tabby's own vault requires its passphrase. Passwords kept in the system keychain must be entered again. |

Keep source exports private. Their contents can include server addresses, user names and credentials even when you choose to skip importing passwords.

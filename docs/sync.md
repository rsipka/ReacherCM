# Sync, backup, and recovery

Reacher CM keeps vaults on your device so you can work offline. When you set up sync, local changes are sent in the background once the provider is reachable. The app seals vault records on your device before upload, including record names. Existing Turso vaults marked **Old format** need the [format upgrade](#move-a-vault-or-upgrade-turso) to protect names and categories.

## Choose a sync location

Open **Settings → Sync → Vaults → Change location** to choose where your **personal** vault syncs. Leave sync unconfigured to keep personal data on this device. Legacy shared Turso vaults retain their own provider. Organization vaults use the Reacher CM Sync server where the organization is hosted. The Sync server can see vault metadata such as the vault name, ID, and grants.

| Location | What you need |
| --- | --- |
| **Reacher CM account** | An account and the HTTPS origin of a compatible Reacher CM Sync server, such as `https://sync.example.com`. Choose this for account-managed device approvals or organization vaults. Personal vault sync and preference sync are enabled separately. |
| **Folder** | An existing directory accessible to the app. For a mounted share, make sure it is mounted before syncing. |
| **SMB** | A server, share, and login with access to the destination. The optional subfolder must already exist. Reacher CM connects directly to the share. |
| **SFTP** | A host, remote directory, and password or private key. On first connection, verify the server fingerprint before selecting **Trust this key**. |
| **Git** | A repository the device's `git` command can access with an SSH key, credential helper, or HTTPS token. Use a dedicated branch. Each sync replaces its history with a single commit. |
| **S3** | An endpoint, bucket, and access keys that can read and write `reach-vault.reach` under the selected bucket prefix. Vault files can be up to 64 MiB. Choose a dedicated prefix and specify the region if the endpoint does not identify it. |
| **Turso** | Your Turso organization, platform API token, and group. For an existing vault, check its format before relying on sealed record names. |

For Folder, SMB, SFTP, Git, and S3, select **Test connection** before **Use for sync**. An empty destination receives the local vault on first sync. A destination holding this vault can rejoin it. If it holds a different vault, choose a separate destination or use a link from the device that already holds the intended vault.

For Folder, SMB, and SFTP, update every device sharing the destination to get the writer-lock fix. If a write is interrupted and the lock persists, close Reacher CM on every device using that destination before removing only `reach-vault.reach.lock`. Then reopen the app and run **Sync now**.

With a compatible Reacher CM Sync server, a running desktop app or open mobile app checks for changes when the server sends a hint. This covers account preferences, personal and organization vaults, and opted-in terminal history. The app catches up after reconnecting and uses scheduled checks when the server or proxy cannot stream hints.

If you run your own Sync server, see [self-hosting](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/self-hosting.md) and [server and client compatibility](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/compatibility.md).

## Set up account sync

1. On the device that already has your data, unlock the vault and open **Settings → Sync**. Select **Sign in** on desktop or **Set up sync** on mobile. Enter your Sync server address and approve the device in the browser.
2. To upload this device's personal vault, open **Vaults → Change location → Reacher CM account** and select **Use this server for vault sync**. Confirm the move and wait for the upload and verification to finish. If your intended vault is already on another device, join that vault instead of uploading this device's data as a new one.
3. Check the **Vaults** section for the provider and the last successful sync. A successful **Check connection** confirms the account connection. The vault status shows whether vault data has synced.

### Add another phone or tablet

1. In **Settings → Sync**, select **Set up sync** and sign in to the same server and account.
2. Under **Device approvals → Join your synced vaults**, select **Request access** if the setup wizard has not already started a request.
3. On an unlocked device that already has the vaults, open **Settings → Sync → Device approvals** and select **Compare code** on the request. Verify that both devices show the same six digits, then select **Codes match · Approve** on the trusted device.
4. Wait for setup to finish and check the vault list. If an organization vault needs attention, open **Organization vaults** to retry or verify its owner. Organization vaults can be joined without enabling a personal vault on the server.

If the server does not support mobile browser sign-in, generate a pairing QR in the portal under **Devices → Add device → Pair a phone or tablet**. In the app, choose **Use pairing QR instead**. Scan or paste the pairing code, compare the displayed code with the portal, and approve there. This signs in the device. Vault access still requires a vault approval or a link.

### Link a device with a vault link

On the device that already has the synced vault, open **Settings → Sync → Advanced → This device → Link another device** and select **Show link code**. On the new device, use the same section to paste the link or scan its QR where supported, then confirm. For an account-backed personal vault, sign in to the same Sync server and account first. For other providers, the link is for the existing vault and may carry its provider credentials. Treat the code and QR as secrets.

A device that already uses a different provider may ask you to move or back up its data before joining. When an account vault link keeps the previous local vault, **Settings → Backup → Keys and restore → Restore the previous local vault** reopens it. Have its previous password available.

### Choose which preferences sync

Under **Settings → Sync → Preferences**, turn on **Sync preferences** if you want this installation to exchange selected settings with the account. The list shows what is eligible on this device. Choose **Keep local** for individual settings, such as a theme you want to use only on this device. Items marked **Device only** stay local.

**Show local values in the Sync portal** separately shares selected local values with the account for display. Turning it off clears those reported values the next time the device checks in. A cloud beside a setting indicates that the setting is synced with the account.

### Sync terminal history

**Settings → Sessions → Sync history with your account** exchanges the commands in Session history with your other devices, phones and tablets included. Recorded output stays on the device that recorded it. The setting is off by default. It is one of the synced preferences (with a cloud mark beside it while it syncs), so turning it on on one device turns it on on the others; leave it out of the synced preferences on the Sync page to choose it per device. Personal data must sync with a Reacher CM account. Each command is encrypted with a key derived from Personal data before it leaves the device, so the server stores only ciphertext. The first sync offers this device's existing history; what the server already holds is not sent again. Deleting history on one device deletes it on the others.

## Share a vault with an organization

1. Use **Manage organizations** to create or join an organization on the Sync server. In the app, refresh **Organization vaults**, then select **Create vault** or **Open vault**.
2. From **Manage access**, an owner can grant a server user **Viewer** access for reading or **Editor** access for contributing changes. Owners manage access, key rotation, and ownership transfers. A member opening a vault should verify the owner's public key through a trusted channel.
3. Use **Each person's own login** on a supported shared session or jump host when members need their own credentials. Each member chooses a personal saved credential. A login stored inside the shared vault is available to members who can read it.
4. Revoke access under **Manage access**. If uploads are paused after membership or ownership changes, the current owner should update the participating clients and select **Finish key rotation**. Members may need to verify the owner's key again to resume sync.

**Allow managed vault removal** is on by default for new installations. It lets a managed removal request delete the revoked local shared vault, including unsynced edits. Check the setting before planning a removal. **Sign out** signs out this installation locally. Use **Manage devices** in the portal to revoke a lost device's server access.

## Move a vault or upgrade Turso

1. On the device with the most recent edits, run **Sync now** on the old provider and confirm those edits have arrived. Export a full backup before changing providers. Bring any other active device with pending edits online first.
2. In **Settings → Sync → Vaults → Change location**, select and verify the destination. Use the provider's move or setup action. For the account provider, wait for the verified upload before proceeding.
3. Check the new provider and last successful sync in **Vaults**. Move or link your other devices to the same destination and check the vault contents on each. Keep the old provider data until you have verified the move everywhere.
4. For a personal vault moving to Turso, supply the organization, platform API token, and group, then select **Use Turso for personal data**. For the reverse move, select the new provider and verify the personal vault there. If some shared vaults are still on Turso, keep the Turso configuration until they have been moved. **Remove saved Turso setup** clears the saved configuration and leaves the local data and remote databases in place.

If a Turso vault shows **Old format**, update Reacher CM on every device that opens it, then select **Upgrade format** on that vault. New writes use the sealed format after the upgrade. Older clients can no longer follow the vault's changes, and the old table is retained as a backup.

## Check sync and recover data

Start in **Settings → Sync → Vaults** or open the sync indicator in the bottom bar. For a vault that is behind, check its provider, last successful sync, pending changes, and last error. Reconnect the provider and choose **Sync now**. For a vault that reports conflicts, look for entries with **(conflict copy** in their names, compare them with the originals, and retain the edits you need.

| Situation | Recovery option |
| --- | --- |
| New or replacement device, with another trusted device still available | Approve vault access on the trusted device or use its vault link. |
| The system keychain was lost but the vault files remain | Use the backup key with **Restore identity** in the app's recovery screen. Export the key in advance from **Settings → Backup → Keys and restore**. The key opens the vault data and provides no copy of the files. |
| You need a portable copy of vault data or are about to migrate | In **Settings → Backup**, use **Export backup** to save an encrypted `.reachbackup` file. The export password must match its confirmation and contain at least eight characters. Keep the file and password somewhere you can access if you lose the device. |
| You need to restore a full backup | Under **Settings → Backup**, select the file, enter its export password, choose **Verify**, and review the preview. Then choose **Import backup**. This replaces current app data. Export anything you need from the current installation first. Keep the original vault password available if the app asks for it. |
| An account vault needs to return to an earlier server revision | If your portal offers snapshots, request the restore there. On an authorized device, select **Review portal restore** for the vault in **Settings → Sync**. Check the revision and confirm only if you requested it. Publishing changes the active synced revision for devices using that vault. |

See [Import and migration](import-and-migration.md) for bringing data over from Reach or another connection manager.

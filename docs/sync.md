# Sync, backup, and recovery

Reacher CM keeps vaults on your device so you can work offline. When you set up sync, local changes are sent in the background once the provider is reachable. The app seals vault records on your device before upload, including record names. Existing Turso vaults marked **Old format** need the [format upgrade](#move-a-vault-or-upgrade-turso) to protect names and categories.

This guide is for people using the app. To run your own Reacher CM Sync server, see its [self-hosting guide](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/self-hosting.md); what a Sync server can see is listed in [its README](https://github.com/rsipka/ReacherCM-Sync#what-the-server-can-see).

## Choose a sync location

Open **Settings → Sync → Vaults → Change location** to choose where your **personal** vault syncs. Leave sync unconfigured to keep personal data on this device. Legacy shared Turso vaults keep their own provider. Organization vaults use the Reacher CM Sync server where the organization is hosted.

| Location | What you need |
| --- | --- |
| **Reacher CM account** | An account on a Reacher CM Sync server and its HTTPS address, such as `https://sync.example.com`. Needed for device approvals, organization vaults, preference and history sync, [Reacher Link](#reacher-link-and-the-web-app) and the web app. Personal vault sync and preference sync are turned on separately. |
| **Folder** | An existing directory accessible to the app. For a mounted share, make sure it is mounted before syncing. |
| **SMB** | A server, share, and login with access to the destination. The optional subfolder must already exist. Reacher CM connects directly to the share. |
| **SFTP** | A host, remote directory, and password or private key. On first connection, verify the server fingerprint before selecting **Trust this key**. |
| **Git** | A repository the device's `git` command can access with an SSH key, credential helper, or HTTPS token. Use a dedicated branch. Each sync replaces its history with a single commit. |
| **S3** | An endpoint, bucket, and access keys that can read and write `reach-vault.reach` under the selected bucket prefix. Vault files can be up to 64 MiB. Choose a dedicated prefix and specify the region if the endpoint does not identify it. |
| **Turso** | Your Turso organization, platform API token, and group. For an existing vault, check its format before relying on sealed record names. |

For Folder, SMB, SFTP, Git, and S3, select **Test connection** before **Use for sync**. An empty destination receives the local vault on first sync. A destination holding this vault can rejoin it. If it holds a different vault, choose a separate destination or use a [vault link](#link-a-device-with-a-vault-link) from the device that already holds the intended vault.

For Folder, SMB, and SFTP, update every device sharing the destination to get the writer-lock fix. If a write is interrupted and the lock persists, close Reacher CM on every device using that destination before removing only `reach-vault.reach.lock`. Then reopen the app and run **Sync now**.

## Sync with a Reacher CM account

### Sign in and get your vaults

1. Open **Settings → Sync** and choose **Sign in** (**Set up sync** on a phone or tablet), or use the setup wizard's *Account Sync* step or **Sign in to Sync** on the start screen. Enter the server address and approve the device in the browser. On a phone, **Continue in browser** returns to the app when you approve.
2. Reacher CM then shows **Your vaults on Reacher CM Sync**:
   - **Join your synced vaults** when the account already has a personal vault. The request starts at once; approve it on a device that has your vaults (see below).
   - **Start a new personal vault** on the first device of the account. It creates an encrypted personal vault that syncs through the server.
   - **Shared vaults** opens the vaults your organizations share with you. Organization vaults can be joined without a personal vault on the server.
3. To move a vault this device already has onto the server instead, open **Vaults → Change location → Reacher CM account**, select **Use this server for vault sync** and wait for the upload and verification to finish. Finish syncing the old location first and keep a backup.

The same choices stay in the **Your vaults** card at the top of **Settings → Sync**. While you are signed in, the start screen does not offer a local-only vault (**Initialize**), because it could not be moved to Sync later. A green **Check connection** confirms the account connection; the **Vaults** section shows whether each vault has synced.

### Add a phone, tablet or another computer

A new device signs in as above and asks for access. On an unlocked device that already has your vaults:

1. A notice about the request appears; select **Review**. (Requests from other devices are also listed under **Settings → Sync → Device approvals**.)
2. Check that both devices show the same six-digit code, then select **Approve** (**Codes match · Approve** in the list). Instead of waiting for the notice, you can scan the new device's QR code with Reacher CM on your phone (**Scan an approval QR**).
3. Wait for the new device to finish and check its vault list. If an organization vault needs attention, open **Organization vaults** to retry or verify its owner.

The QR code renews every five minutes until the request is picked up, then the six-digit code replaces it. The server only relays encrypted data: the devices agree on the comparison code and a transfer key between themselves. If a phone's QR scan is refused, the app shows the server's reason, such as the request belonging to another account.

**Older servers** without mobile browser sign-in: in the Sync portal open **Devices → Add device → Pair a phone or tablet**, and in the app choose **Use pairing QR instead**. Scan or paste the pairing code, compare the code with the portal and approve there. This only signs the device in; vault access still needs an approval or a vault link. A pairing QR expires after five minutes and works once.

### Link a device with a vault link

On the device that already has the synced vault, open **Settings → Sync → Advanced → This device → Link another device** and select **Show link code**. On the new device, use the same section to paste the link or scan its QR where supported, then confirm. For an account-backed personal vault, sign in to the same Sync server and account first; the app checks that it can decrypt the vault before replacing the local identity. For other providers, the link is for the existing vault and may carry its provider credentials. Treat the code and QR like a backup key.

A device that already uses a different provider may ask you to move or back up its data before joining. When joining keeps the previous local vault, **Settings → Backup → Keys and restore → Restore the previous local vault** reopens it. Have its previous password available.

### Choose which preferences sync

Under **Settings → Sync → Preferences**, turn on **Sync preferences** to exchange selected settings with the account. The list shows what is eligible on this device. Choose **Keep local** for individual settings, such as a theme you want only on this device. Items marked **Device only** stay local. A cloud beside a setting means it syncs with the account. The Sync portal's **Preferences** page shows and edits the account values.

**Show local values in the Sync portal** separately shares selected local values with the account for display. Turning it off clears those reported values the next time the device checks in. Settings the server does not know yet stay on the device; **Settings → Sync** says when the server needs an update for a feature.

### Sync terminal history

**Settings → Sessions → Sync history with your account** exchanges the commands in Session history with your other devices, phones and tablets included. Recorded output stays on the device that recorded it. The setting is off by default. It is a synced preference, so turning it on on one device turns it on on the others; set it to **Keep local** to choose per device. Personal data must sync with a Reacher CM account. Each command is encrypted with a key derived from the personal vault before it leaves the device, so the server stores only ciphertext. The first sync offers this device's existing history; deleting history on one device deletes it on the others.

### How quickly changes arrive

With a current Sync server, the desktop app (while it runs) and the mobile app (while it is open) get a hint from the server as soon as something changes: preferences, personal and organization vaults, terminal history and new device approval requests. They then sync at once. Without hints (older servers, or a proxy that interrupts the stream), the apps check on a schedule and when they regain focus or network. A local change is sent after about two seconds. **Sync now** forces a check. Phones do not sync in the background yet; they catch up when opened.

### Your account in the Sync portal

The portal at your server's address manages the account itself: **Devices** (rename, or remove a lost device so it can no longer sync), **Account Settings** (passkeys, two-factor authentication, email, portal theme), **Organizations**, **Vaults** and **Preferences**. Two-factor authentication or a passkey is required to approve the web app and to use Reacher Link. **Sign out** in the app signs out this installation only. Details are in the server's [accounts and administration](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/self-hosting.md#accounts-and-administration) guide.

## Share vaults with an organization

One Sync server can host many organizations, and a user can belong to several. Membership alone grants no vault access: vault owners manage grants, editors can change vault contents and viewers can read them. The portal manages membership; Reacher CM opens and edits the vaults.

1. **Create the organization and invite people.** In the portal, open **Organizations** and create one. Owners and admins can invite a specific username; send the one-time link (valid 24 hours) directly to that person. An invite can also create a new account with that username when public registration is closed.
2. **Create a vault.** Each member signs in to the same server in **Settings → Sync** (or **Manage organizations** opens the portal). Open **Organization vaults**, select the organization and choose **Create vault** or **Open vault**.
3. **Grant access.** Ask the recipient for the value under **Settings → Sync → Organization vaults → Your public key** and verify it with them over a trusted channel. Under **Manage access**, enter their username and public key and choose **Viewer** or **Editor**. A member opening a vault should verify the owner's key the same way.
4. **Logins.** **Each person's own login** on a shared session or jump host lets every member pick a personal saved credential. A login stored inside the shared vault is available to everyone who can read it.
5. **Revoke or transfer.** Revoking a grant replaces the vault key and bundle in the same step. Transferring ownership needs the new owner's public key; the new owner then selects **Finish key rotation**. Removing a member (organization owners and admins, in the portal) removes their grants too; vaults they own must be transferred first, and uploads to affected vaults pause until each owner selects **Finish key rotation**. Update every app that uses the vault before rotating; older apps cannot sync a rotated vault.

**Messages to members.** Owners and admins can post a message on the organization's **Messages** page in the portal. It appears in a popup when a member starts Reacher CM on a signed-in device: once per member, on the first device they start, or at every start with **Show at every start**. It ends after its last day (30 days unless changed) or when it is removed. **Settings → About → Show news at start** does not turn these messages off; **Show** next to it lists the current ones again. Unlike vaults, messages are not end-to-end encrypted: the server can read them, so leave out passwords. The web app does not show them yet.

Revoked people keep the copy they already downloaded. When revoking from **Vaults → Manage vault** in the portal, the owner can also ask for that local copy to be deleted: a device acts on it only if **Settings → Sync → Allow managed vault removal** is on (the default for new installations), and the deletion includes unsynced edits. Regranting cancels the request.

In the portal, **Vaults** lists the vaults you own or have a grant for, with the last upload, any paused rotation and the size of the encrypted vault. **Manage vault** shows each of your devices as **Up to date**, **Behind** or **No report yet**, and owners can set a label. Organization owners and admins can open the organization's **Audit log**: creation, invitations, joins, role changes, removals, grants, transfers, rotations, restores, messages and Reacher Link connections, never vault contents or secrets.

## Reacher Link and the web app

**Reacher Link** agents run inside a private network and connect out to the Sync server, so the apps can reach machines there without a VPN or open port. Organization owners and admins add agents in the portal under **Organizations → Reacher Link agents**; in the app, add the *Reacher Link agent* step at the start of a session's *Connect through*. See [Reacher Link](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/reacher-link.md).

The **[web app](web-app.md)** (beta) is Reacher CM in a browser, served by the Sync server under `/web/`. It is approved like a new phone and opens your vaults with your master password.

## Move a vault or upgrade Turso

1. On the device with the most recent edits, run **Sync now** on the old provider and confirm those edits have arrived. Export a full backup before changing providers. Bring any other active device with pending edits online first.
2. In **Settings → Sync → Vaults → Change location**, select and verify the destination. Use the provider's move or setup action. For the account provider, wait for the verified upload before proceeding.
3. Check the new provider and last successful sync in **Vaults**. Move or link your other devices to the same destination and check the vault contents on each. Keep the old provider data until you have verified the move everywhere.
4. For a personal vault moving to Turso, supply the organization, platform API token, and group, then select **Use Turso for personal data**. For the reverse move, select the new provider and verify the personal vault there. If some shared vaults are still on Turso, keep the Turso configuration until they have been moved. **Remove saved Turso setup** clears the saved configuration and leaves the local data and remote databases in place.

If a Turso vault shows **Old format**, update Reacher CM on every device that opens it, then select **Upgrade format** on that vault. New writes use the sealed format after the upgrade. Older clients can no longer follow the vault's changes, and the old table is retained as a backup.

## Check sync and recover data

Start in **Settings → Sync → Vaults** or open the sync indicator in the bottom bar. For a vault that is behind, check its provider, last successful sync, pending changes, and last error. Reconnect the provider and choose **Sync now**. For a vault that reports conflicts, look for entries with **(conflict copy** in their names, compare them with the originals, and keep the edits you need.

| Situation | What to do |
| --- | --- |
| New or replacement device, with another trusted device still available | [Approve it](#add-a-phone-tablet-or-another-computer) from the trusted device or use a [vault link](#link-a-device-with-a-vault-link). |
| Lost access to your Sync account | Ask the server operator for a password reset link. This restores the account only; to open existing vaults on a fresh device you also need a trusted device or your recovery material. |
| The system keychain was lost but the vault files remain | Use the backup key with **Restore identity** on the app's recovery screen. Export the key in advance from **Settings → Backup → Keys and restore**. The key opens the vault data and holds no copy of it. |
| You need a portable copy, or are about to migrate | In **Settings → Backup**, use **Export backup** to save an encrypted `.reachbackup` file. The export password needs at least eight characters. Keep the file and password away from the device. |
| You need to restore a full backup | Under **Settings → Backup**, select the file, enter its export password, choose **Verify**, review the preview, then **Import backup**. This replaces current app data, so export anything you need first. Keep the original vault password available if the app asks for it. |
| An account vault must go back to an earlier revision | See below. |

**Restore a vault snapshot from the Sync server.** The server keeps the last ten replaced revisions of each personal and shared vault and up to three **Before restore** snapshots. In the portal, open **Vaults → Manage vault → Vault history**, check a snapshot's revision and choose **Request restore** (owners only for shared vaults). This pauses uploads; you can cancel it on the same page. Then on an unlocked device open **Settings → Sync → Vaults**, choose **Review portal restore**, check the revision and confirm. The app decrypts the snapshot locally and publishes it as a new revision; the replaced one is kept as **Before restore**, so you can undo it the same way. Unsynced edits that conflict are kept as copies. Update every syncing device first; older apps pause sync for a restored vault. Shared vault snapshots sealed with an earlier key can be seen but not restored.

Terminal history is not part of vault snapshots. A server restored from a database backup rewinds accounts, devices, vaults and history to that point; current apps replay what they missed.

See [Import and migration](import-and-migration.md) for bringing data over from Reach or another connection manager.

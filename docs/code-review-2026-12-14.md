# ReacherCM code review · 14 December 2026

Reviewed [ReacherCM main](https://github.com/rsipka/ReacherCM/tree/ee9fe4745d733b346ca62ddf4956006b445c6486) with [ReacherCM-Sync main](https://github.com/rsipka/ReacherCM-Sync/tree/6d549e381420e232a4d4e29cbef7cb1191ed99e7). The review sampled vault I/O and merge behavior, credential resolution, browser sessions and file transfers, desktop sync and routing, and CI. Workload estimates are relative and include regression coverage.

| Priority | Finding | Workload |
| --- | --- | --- |
| P1 | A browser edit can erase another device’s changes to the same vault item | Medium |
| P1 | An interrupted upload can damage an existing remote file | Medium–large |
| P2 | The browser cannot open a newly restored vault | Small |
| P2 | The browser silently treats an unexpected 404 as an absent bundle | Small |
| P2 | Browser file operations can clear their own failure messages | Small |

## P1 · Reject or merge concurrent changes to the same vault item

The browser builds a complete record from the editor’s original snapshot. The writer fetches the latest vault and uses its ETag, then applies the old complete record. On HTTP 412 it fetches again and submits the same stale record. A remote edit to a session’s notes or login can disappear when the browser saves an unrelated field. A mocked transport check verified that the stale field is submitted again after a 412.

Track the editor’s base record and compare the touched record to the current bundle. Merge disjoint field edits or ask the user to resolve a conflict. Treat changes to record type and deletion as conflicts. Cover same-record edits, independent records, and editing a record moved to Trash. [Session editor](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/SessionEditor.svelte#L154-L207) · [Vault writer](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/lib/edit.ts#L40-L86)

## P1 · Preserve the remote destination until an upload succeeds

Native SFTP opens the final path with `TRUNCATE`. Browser SFTP creates directly at the final path. Disconnects, remote disk exhaustion, or write failures can leave the destination empty or partial after the original has already been lost. The native transfer code finishes an already-started write on cancellation, which does not protect it from I/O failure.

Stage the upload in the target directory and close it before publishing. Use atomic replacement where the server supports it and preserve the original if safe replacement is unavailable. Test a disconnect after bytes have been written and a failed final rename. [Native SFTP writer](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/src-tauri/src/sftp/pipeline.rs#L170-L194) · [Browser SFTP writer](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/src-tauri/crates/web-ssh/src/sftp.rs#L128-L142)

## P2 · Carry the restore capability on ordinary browser vault reads

The browser’s editing client already sends `X-Reacher-Vault-History: 1`. Its initial and reload reads omit the header. Sync responds with 426 for a restored vault, so the browser displays a generic failure and cannot open it while the server’s restore flag is set. Use one bundle request helper and cover opening a restored personal and organization vault. [Browser vault read](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/lib/vault.ts#L174-L179) · [Server gate](https://github.com/rsipka/ReacherCM-Sync/blob/6d549e381420e232a4d4e29cbef7cb1191ed99e7/internal/portal/vault_bundles.go#L115-L118)

## P2 · Show unexpected bundle 404s as errors

Sync now marks a genuinely missing bundle with `X-Reacher-Vault-Missing: 1`. The desktop client distinguishes this from a bare 404. The browser maps both to an empty result, so a proxy or routing problem can silently hide a personal vault or make an organization vault look empty. Honor the marker, preserve the last good view when refreshing where appropriate, and test both types of 404. [Browser vault read](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/lib/vault.ts#L174-L179) · [Server marker](https://github.com/rsipka/ReacherCM-Sync/blob/6d549e381420e232a4d4e29cbef7cb1191ed99e7/internal/portal/vault_bundles.go#L101-L109)

## P2 · Keep file-operation errors visible after a directory refresh

The file panel records errors in `run()` and clears them whenever the next call begins. Upload, rename, delete, and folder creation refresh the listing even after failure. The refresh clears the error, and the same pattern erases the oversized-upload message. Have the caller decide when to clear errors, or refresh through a path that preserves the operation result. [Error handling](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/FilesView.svelte#L45-L65) · [File operations](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/web/src/FilesView.svelte#L120-L156)

Add browser behavioral tests around vault writes and restored-vault loading. Current web CI checks the Wasm crates, Svelte diagnostics, and the production build. [Web CI](https://github.com/rsipka/ReacherCM/blob/ee9fe4745d733b346ca62ddf4956006b445c6486/.github/workflows/build-check.yml#L188-L238)

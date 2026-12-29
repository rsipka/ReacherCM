# Security Policy

## Supported versions

Reacher CM is released often, and fixes go into the next release rather than being
backported. Only the latest release gets security fixes, so please update
before reporting.

| Version        | Supported |
| -------------- | --------- |
| Latest release | Yes       |
| Anything older | No        |

## Reporting a vulnerability

Please don't open a public issue for a security problem.

Report it privately through GitHub instead:
[Report a vulnerability in Reacher CM](https://github.com/rsipka/ReacherCM/security/advisories/new).
If the problem is in Reach too, report it to Reach as well:
[Report a vulnerability in Reach](https://github.com/alexandrosnt/Reach/security/advisories/new).
Only the maintainer can see the report.

Please include:

- what the problem is and what an attacker could do with it,
- the Reacher CM version and platform (Windows, macOS, Linux, Android or iOS),
- steps to reproduce it, or a proof of concept.

## What happens next

- You'll get a reply within 7 days saying whether the report was received and
  can be reproduced.
- If it's accepted, a fix is worked on privately and shipped in a new release,
  usually within 30 days depending on how serious and how complex it is. You'll
  be kept up to date along the way.
- Once the release is out, the advisory is published, crediting you unless you
  would rather not be named.
- If it's declined, you'll be told why.

## Scope

In scope: the Reacher CM app on every platform, its vault and sync, its SSH, SFTP,
RDP and database connections, the MCP server, plugins as run by Reacher CM, and the
release and update process.

Out of scope: problems in servers or services Reacher CM connects to, and issues
that need an attacker to already control your device or your unlocked vault.

## Plugins, recipes and themes

Reacher CM lists plugins, recipes and themes from its own registry,
[`rsipka/ReacherCM-Registry`](https://github.com/rsipka/ReacherCM-Registry),
and downloads the Windows X server (VcXsrv) from its own releases. Each download
is checked against a SHA-256 from the registry or the app, so what you get is
what was merged there. A recipe is a shell script that runs on your server, and
a plugin can be given permission to run commands there, so read what you
install. A different registry address can be set in *Settings > Plugins >
Registries* and in the Marketplace panel.

The news popup reads `news.json` from the same registry at start (unless
*Settings > About > News* is off): one GET of a public file, with no account,
device or version sent. Its text is shown as plain text with links that open
in the browser; nothing in it runs.

When the device is signed in to a Sync server, the same popup shows messages
from the owner and admins of the account's organizations, read with the account's
device token and drawn the same way. Closing the popup tells the server that the
account has seen a message. These messages are not end-to-end encrypted.

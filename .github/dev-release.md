# Reacher CM releases

`release.yml` builds a release for every tag that starts with `v`:

- `vYY.M.N-dev.K` makes **Reacher CM Dev**, published as a GitHub pre-release.
- `vYY.M.N` makes a stable release, published as the latest release. Only a
  stable release signs the apt and dnf repositories (secrets
  `APT_GPG_PRIVATE_KEY`, `APT_GPG_PASSPHRASE`) and then redeploys the website,
  which hosts the dnf repository.

## Version numbers

Versions are `YY.M.N`: the year, the month and a counter of that month's
stable releases (`26.11.1` is the first stable release of November 2026,
`26.11.2` the second). Dev builds lead up to the next stable release:
`26.11.2-dev.1`, `26.11.2-dev.2`, ... Semver allows no leading zeros, so
January 2027 is `27.1.N`. The year has two digits because the Windows
installer allows at most 255 in the first part. Every such version sorts
above the old `0.9.x` ones, so the updaters move on to it. Below, `X.Y.Z`
means such a version.

The script takes the current month on the computer it runs on. `dev` after a
stable release starts the next number's dev builds (`26.11.1` ->
`26.11.2-dev.1`), and `stable` after dev builds releases that number
(`26.11.2-dev.2` -> `26.11.2`). A new month starts again at 1, also when the
previous month's dev builds never got a stable release.

## With the script

`npm run release` does the steps below (run it on an up-to-date, clean main;
`gh` signed in lets it open the pull request and check the Build check):

```sh
npm run release -- dev --dry-run   # show what would change, change nothing
npm run release -- dev             # next dev build: bump, draft notes, open a PR
npm run release -- stable          # stable release (dates the CHANGELOG section)
npm run release -- 26.11.5-dev.1   # any version
# merge the pull request, then:
npm run release -- tag             # checks main, the full Build check, tags and pushes
```

`--direct` commits the bump to main and tags in one go, without a pull
request. `tag --run-ci` starts the full Build check on main when the last
green one is older than the code. `npm run release -- --help` lists all
options. Add new changelog entries immediately under the Reacher CM unreleased
heading. The script drafts release notes from those entries. A dev bump adds
a dated subsection for them when there are entries. A stable bump dates the
whole cycle, including its dev history, and starts a fresh unreleased section.
Edit the release notes when the script asks or in the pull request.

A stable release takes build number 999 for Windows and Android
(`X.Y.Z.999`, `X*10000000 + Y*100000 + Z*1000 + 999`), so it installs over
that version's dev builds; release.yml checks this too.

## Making a dev build by hand


1. Set the version to `X.Y.Z-dev.N` in `package.json`, `package-lock.json`
   (twice), `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` and
   `src-tauri/tauri.conf.json`, and add a `<release version="X.Y.Z-dev.N"
   type="development">` entry at the top of `<releases>` in
   `src-tauri/linux/com.reachercm.client.metainfo.xml` (a Rust test checks it).
2. In `src-tauri/tauri.conf.json` set `bundle.windows.wix.version` to
   `X.Y.Z.N` and `bundle.android.versionCode` to
   `X*10000000 + Y*100000 + Z*1000 + N` (26.11.2-dev.3 is `261102003`). Windows and
   Android refuse to install a build whose number did not go up. The workflow
   stops at once if any of these does not match the tag.
3. If there are unreleased changelog entries, add a dated level-three heading
   for the dev version directly above them.
4. Merge that to main. Pull requests check Linux only, so make sure the
   full Build check (Windows, macOS, Android) is green on main first: the
   night's run if nothing was merged since, otherwise Actions > Build check >
   Run workflow on main. Then tag main and push the tag:
   `git tag vX.Y.Z-dev.N && git push origin vX.Y.Z-dev.N`.

Pushing the tag starts the Windows, macOS, Linux, Android and iOS builds.
The release is published only when every platform is in it, so a failed
build leaves it as a draft: re-run the failed jobs. Do not make the release
by hand on GitHub; the workflow makes it.

The Flatpak job reads the x86-64 Debian asset from the draft and attaches a
sideloadable `.flatpak` and its SHA-256 checksum before publication.

iOS gets the numeric version (`X.Y.Z`) as its marketing version and the dev
number as its build number, since iOS allows only numbers there.

## Update feed

Desktop, Android and iOS check the selected channel under Settings → About. Each
channel offers only its own builds, and the app requires a newer version
than the installed one. A stable install defaults to Release and a Dev
install defaults to Pre-release. The selection is saved per device. The
automatic check switch still controls startup and periodic checks.
On iPhone and iPad, Download opens the unsigned IPA for LiveContainer or
sideloading. The in-app check compares the full build version, including the
Dev or Nightly suffix, even though the iOS bundle's marketing version is numeric.

The manifests live on the `update-feed` branch.

| Channel | Manifest | Publishes |
| --- | --- | --- |
| Release | `release.json` | Stable tags |
| Pre-release | `prerelease.json` | Dev tags |
| Nightly | `nightly.json` | Proposed nightly tags |

The publisher advances the corresponding manifest after its release is public.
During rollout, Release can read the manifest attached to GitHub's latest
stable release, and Pre-release can read a Dev manifest from the legacy feed.
Older app versions still use `latest.json` for stable and Dev builds, and
LiveContainer still uses `apps.json`. The AppImage's own zsync updates
continue to follow GitHub's latest stable release.

### Proposed nightly workflow

1. Add **Nightly Release** with a daily schedule after the existing 01:17 UTC
   Build check and a manual trigger restricted to main. Pin the main commit
   at the start. Skip it if that commit already has a completed nightly.
   Require a successful full Build check for that commit, starting one if
   needed, before granting the packaging job access to signing credentials.
2. Use `X.Y.Z-dev.N.nightly` for that commit. Allocate `N` jointly with Dev
   releases, including versions reserved by drafts and tags. Extend the
   release script and tag validation so both publishers use the same allocator
   and reject duplicate reservations. Use `N` as the native build number and
   retain the existing stable build numbers of 999 on Windows and Android
   and 1000 on iOS. This lets `dev.14.nightly` upgrade to `dev.15` or the
   same base's stable release in both SemVer and native package ordering. Store
   the base, build number and source SHA in the dispatch output, and reuse
   them on retry. On a month change or after stable, allocate from the next
   base as the release script does today.
3. Extract the packaging jobs from `release.yml` into a reusable workflow so
   scheduled builds can call them directly. Stamp versions in each job's
   checkout of the pinned commit. Reuse the desktop signing key, Android
   keystore and existing release asset names. Build Windows, macOS, Linux, and
   Android packages plus an unsigned arm64 IPA using the existing iOS
   packaging job. Stamp the full Nightly version in the app source and use
   `X.Y.Z` and `N` for the IPA's marketing and build versions respectively.
4. Upload to a versioned GitHub draft. Verify all desktop signatures and both
   APKs, and inspect the IPA for its expected bundle ID and version. Publish
   the draft as a GitHub pre-release with `latest=false`, then advance
   `nightly.json` using the same fast-forward feed update. Publish
   `apps-nightly.json` in the same commit as an opt-in LiveContainer source.
   Extend the iOS source generator to keep Nightly entries out of `apps.json`
   and put only Nightly builds in `apps-nightly.json`. A failed build leaves
   the prior nightly available.
5. Verify the first nightly with a manual run. Check an update from the
   previous build on desktop, Android and iOS. Import the IPA in LiveContainer
   and confirm that the next Dev build can replace it. Retain the current
   nightly and the previous seven successful nightlies. Use the source SHA
   and version in the workflow summary to identify each build.

## GitHub Actions setup

Add these under **Settings → Secrets and variables → Actions** in the fork.

| Secret | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Contents of the fork's Tauri updater private key file, generated with `npx tauri signer generate -w /path/outside/the/repo/reach-dev.key`. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Password used when generating the updater key, if set. |
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded Android release keystore with alias `reach`. |
| `ANDROID_KEYSTORE_PASSWORD` | Password shared by the Android keystore and its signing key. |

| Variable | Value |
| --- | --- |
| `TAURI_SIGNING_PUBLIC_KEY` | Contents of the updater key's `.pub` file. |

Keep backups of the Tauri and Android signing keys. Future builds need the
same keys to update existing installs. Reacher CM uses its own application ID
and can be installed alongside upstream Reach.

To create a new Android keystore, run the following with a JDK installed.
Use the same password for both prompts and store the keystore outside the repo.

```sh
keytool -genkeypair -keystore /path/outside/the/repo/reach-dev.jks \
  -storetype JKS -alias reach -keyalg RSA -keysize 2048 -validity 10000
```

The macOS desktop build uses ad-hoc signing by default. For Developer ID
signing and notarization, configure the separate `APPLE_SIGNING_IDENTITY`,
`APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID`,
`APPLE_PASSWORD`, and `APPLE_TEAM_ID` secrets.

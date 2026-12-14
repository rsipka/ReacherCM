# Reacher CM releases

`release.yml` builds a release for every tag that starts with `v`:

- `vYY.M.N-dev.K` makes **Reacher CM Dev**, published as a GitHub pre-release.
- `vYY.M.N` makes a stable release, published as the latest release.

Every release signs its `.rpm` with the repository key (secrets
`APT_GPG_PRIVATE_KEY`, `APT_GPG_PASSPHRASE`; newer Fedora refuses unsigned
packages). Stable and dev releases also sign the apt and dnf repositories and
redeploy the website, which hosts them: stable in `apt/` and `rpm/`, dev builds
in `apt-dev/` and `rpm-dev/`. A missing key or wrong passphrase stops the
release as a draft. Nightly builds leave the repositories alone. Every
release also attaches the web app (`reachercm-web.tar.gz` with `.sha256` and a
`.sig` from the updater key), which Sync servers install; see
[the web app](../docs/web-app.md#releases).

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
| Nightly | `nightly.json` | Nightly tags (`nightly.yml`) |

The publisher advances the corresponding manifest after its release is public.
During rollout, Release can read the manifest attached to GitHub's latest
stable release, and Pre-release can read a Dev manifest from the legacy feed.
Older app versions still use `latest.json` for stable and Dev builds, and
LiveContainer still uses `apps.json`. The AppImage's own zsync updates
continue to follow GitHub's latest stable release.

### Nightly builds

`nightly.yml` runs every day at 03:47 UTC, and by hand from Actions → Nightly
Release → Run workflow on main. It builds main's newest commit when:

- the commit is not already a release and has no nightly yet, and
- a green full Build check (the 01:17 UTC run or Run workflow) covers it.

Otherwise it says why in the run summary and stops. It runs
`npm run release -- nightly`, which:

1. Takes the next dev number for main's version, past every dev and nightly
   tag of that base: after `26.12.1-dev.2` the nightly is
   `26.12.1-dev.3.nightly`. Dev releases skip numbers a nightly took, so
   `npm run release -- dev` then makes `26.12.1-dev.4`. Every build keeps
   its own Windows and Android build number, and a nightly updates to the next
   Dev or stable release.
2. Stamps that version in the version files and the metainfo, and drafts the
   release notes from the unreleased CHANGELOG entries, in a commit on top of
   main's. Only the tag points to that commit; main does not change and the
   CHANGELOG entries stay unreleased.
3. Pushes the tag and starts `release.yml` on it (a tag pushed with the
   workflow's own token starts no workflow by itself).

`release.yml` builds and signs every platform as for a Dev release and
publishes a pre-release named *Reacher CM Nightly*. The feed step advances
only `nightly.json`; `latest.json`, the LiveContainer `apps.json` and the
apt and dnf repositories are left alone, so only installs set to the Nightly
channel are offered it. A failed build leaves a draft, and the previous
nightly stays the offered one.

Each run keeps the newest eight published nightlies and deletes older ones
with their tags. With `MACOS_RUNNER_LABEL` set, the macOS jobs wait for the
self-hosted Mac as they do for other releases.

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

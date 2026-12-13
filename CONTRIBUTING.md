# Contributing to Reacher CM

Open app pull requests against the [Reacher CM fork](https://github.com/rsipka/ReacherCM). If a change is approved for upstream, the maintainer coordinates that separately. Keep fork branding changes separate from features. Add an entry to [CHANGELOG.md](CHANGELOG.md) for each feature PR and use example hosts and accounts in code, tests, and PR descriptions.

## Set up the app

Start with Node.js 22 or newer, npm, Rust via rustup, and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS. The [Build check workflow](.github/workflows/build-check.yml) specifies the Rust toolchain used by CI.

On Ubuntu or Debian, install these project-specific libraries in addition to the Tauri prerequisites. The release workflow also installs `patchelf` and `rpm` for packaging.

```sh
sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev libudev-dev libasound2-dev
```

From the checkout root:

```sh
npm ci
npm run tauri dev
```

For Android, install the Android SDK and NDK and a JDK using the Tauri prerequisites, then use `npm run tauri -- android init` and `npm run tauri -- android dev`. The [Android CI job](.github/workflows/build-check.yml#L363) shows the JDK and targets used by CI. For iPhone and iPad, follow the [iOS build guide](src-tauri/ios/README.md).

## Verify your change

- `npm run check` checks Svelte and TypeScript. Add user-facing strings to the locale files under `src/lib/i18n/locales` and run `npm run i18n:check`.
- `npm run test:scripts` runs the script test suite. The [npm scripts](package.json#L8) also list targeted and live checks.
- `npm run verify` runs the frontend checks, builds the frontend, and runs Rust library tests and Clippy. It needs the native dependencies for your OS.

The default PR tier runs affected frontend and Linux checks. A `full-ci` label or the repository's `CI_FULL_ON_PR` setting can enable the full tier. Dependabot PRs also use it. Individual jobs still filter by changed paths. PR jobs use hosted runners. See [CI runners](.github/ci-runners.md), [Build check](.github/workflows/build-check.yml), and the [release runbook](.github/dev-release.md).

Recipes, plugins and themes are contributed to [rsipka/ReacherCM-Registry](https://github.com/rsipka/ReacherCM-Registry); `registry/` here is only a copy of its recipes for the app's tests.

The Sync server, the Reacher Link hub and agent, and the web app's server side live in [rsipka/ReacherCM-Sync](https://github.com/rsipka/ReacherCM-Sync); its [API](https://github.com/rsipka/ReacherCM-Sync/blob/main/docs/api.md) page describes the endpoints the app uses. When the app starts relying on a new server feature or synced setting, change both repositories (feature name list, preference catalog).

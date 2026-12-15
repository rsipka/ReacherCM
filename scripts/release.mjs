#!/usr/bin/env node
// Cuts a Reacher CM release or dev pre-release. It does the steps in
// .github/dev-release.md; release.yml does the rest once the tag is pushed.
//
// Versions are YY.M.N: the year, the month and a counter of that month's
// stable releases (26.11.1 is the first stable release of November 2026,
// 26.11.2 the second). Dev builds lead up to the next one: 26.11.2-dev.1,
// -dev.2, ... Semver allows no leading zeros, so January 2027 is 27.1.N.
// The month is this computer's current month.
//
//   npm run release -- dev                next dev build (26.11.1 -> 26.11.2-dev.1,
//                                         26.11.2-dev.1 -> 26.11.2-dev.2; in a new
//                                         month -> 26.12.1-dev.1)
//   npm run release -- stable             stable release (26.11.2-dev.2 -> 26.11.2,
//                                         26.11.2 -> 26.11.3; in a new month -> 26.12.1)
//   npm run release -- 26.11.5-dev.1      any version
//   npm run release -- tag                after the release PR is merged: tag main
//                                         and push the tag, which starts the builds
//   npm run release -- nightly            nightly.yml's step: stamp main's commit as
//                                         YY.M.N-dev.K.nightly on a commit of its own
//                                         (never on main), tag it and start release.yml
//
// Nightly builds take the next dev number, shared with dev releases: after
// 26.12.1-dev.2, the nightly is 26.12.1-dev.3.nightly and the next dev release
// skips to dev.4. So every build has its own Windows and Android number, and
// a nightly updates to the next dev or stable release.
//
// Options:
//   --direct           commit the bump straight to main, push it and tag it
//                      (no pull request; needs main to accept pushes)
//   --dry-run          show what would change and which commands would run,
//                      change nothing
//   --yes              do not ask before committing or pushing
//   --no-edit          do not offer to edit the release notes
//   --skip-ci-check    tag even without a green full Build check on main
//   --run-ci           (tag) start the full Build check on main and stop
//   --remote <name>    git remote to use (default origin)
//
// The bump step changes the version in package.json, package-lock.json,
// src-tauri/Cargo.toml, src-tauri/Cargo.lock and src-tauri/tauri.conf.json,
// sets the Windows (wix) and Android version numbers, adds the release to the
// Linux metainfo, and drafts .github/release-notes.md from the unreleased
// CHANGELOG entries. It files those entries under the release version, commits
// the changes on release/vX.Y.Z and opens a pull request.

import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createInterface } from 'node:readline/promises';
import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

export const FILES = {
	packageJson: 'package.json',
	packageLock: 'package-lock.json',
	cargoToml: 'src-tauri/Cargo.toml',
	cargoLock: 'src-tauri/Cargo.lock',
	tauriConf: 'src-tauri/tauri.conf.json',
	metainfo: 'src-tauri/linux/com.reachercm.client.metainfo.xml',
	changelog: 'CHANGELOG.md',
	notes: '.github/release-notes.md',
};
// A green full Build check on an earlier commit still holds when only these
// changed since.
const RELEASE_ONLY = new Set(Object.values(FILES));

// Stable releases take the last build number, so they install over every dev
// build of the same version and under the next version's dev builds.
export const STABLE_BUILD = 999;

const VERSION_RE = /^(\d+)\.(\d+)\.(\d+)(?:-dev\.([1-9]\d*)(\.nightly)?)?$/;

export function parseVersion(v) {
	const m = VERSION_RE.exec(v);
	if (!m) throw new Error(`${v} is not X.Y.Z, X.Y.Z-dev.N or X.Y.Z-dev.N.nightly`);
	const [major, minor, patch] = [m[1], m[2], m[3]].map(Number);
	const dev = m[4] ? Number(m[4]) : null;
	const nightly = !!m[5];
	if (dev !== null && dev >= STABLE_BUILD) throw new Error(`dev number must be below ${STABLE_BUILD}`);
	// Android's versionCode must stay below 2100000000 (the Windows installer allows up to 255).
	if (major > 209) throw new Error('the first part must be at most 209 (Android versionCode)');
	if (minor > 99 || patch > 99) throw new Error('minor and patch must be below 100 (Android versionCode)');
	return { major, minor, patch, dev, nightly };
}

const base = ({ major, minor, patch }) => `${major}.${minor}.${patch}`;

/** The month part of a version made on `date`: YY.M. */
export function monthOf(date) {
	return `${date.getFullYear() % 100}.${date.getMonth() + 1}`;
}

/** The version after `current` for a `dev` or `stable` release made on `date`, or `kind` itself when it is a version. */
export function nextVersion(current, kind, date = new Date()) {
	const v = parseVersion(current);
	if (kind === 'dev' || kind === 'stable') {
		const month = monthOf(date);
		const dev = kind === 'dev' ? '-dev.1' : '';
		if (`${v.major}.${v.minor}` === month) {
			if (v.dev === null) return `${month}.${v.patch + 1}${dev}`;
			return kind === 'dev' ? `${base(v)}-dev.${v.dev + 1}` : base(v);
		}
		if (compareVersions(current, `${month}.1`) < 0) return `${month}.1${dev}`;
		throw new Error(`${current} is from a later month than ${month}; give the version, e.g. npm run release -- ${month}.N`);
	}
	parseVersion(kind);
	return kind;
}

/** Versions compared as release.yml and the updaters see them. */
export function compareVersions(a, b) {
	const x = parseVersion(a);
	const y = parseVersion(b);
	for (const k of ['major', 'minor', 'patch']) if (x[k] !== y[k]) return x[k] - y[k];
	// As SemVer orders them: X.Y.Z-dev.N < X.Y.Z-dev.N.nightly < X.Y.Z-dev.N+1.
	const rank = (v) => (v.dev ?? STABLE_BUILD) * 2 + (v.nightly ? 1 : 0);
	return rank(x) - rank(y);
}

/**
 * The nightly version for a commit whose files say `current`, given every
 * tag there is: the next dev number of that base, past any dev or nightly
 * build that already took it.
 */
export function nightlyVersion(current, tags, date = new Date()) {
	const next = parseVersion(nextVersion(parseVersion(current).nightly ? current.replace(/\.nightly$/, '') : current, 'dev', date));
	let n = next.dev;
	for (const tag of tags) {
		const m = /^v(\d+\.\d+\.\d+)-dev\.([1-9]\d*)(?:\.nightly)?$/.exec(tag);
		if (m && m[1] === base(next)) n = Math.max(n, Number(m[2]) + 1);
	}
	const version = `${base(next)}-dev.${n}.nightly`;
	parseVersion(version);
	return version;
}

/** The dev version to use instead of `version` when nightlies took its number. */
export function skipNightlies(version, tags) {
	const v = parseVersion(version);
	if (v.dev === null || v.nightly) return version;
	let n = v.dev;
	while (tags.includes(`v${base(v)}-dev.${n}.nightly`)) n++;
	return `${base(v)}-dev.${n}`;
}

export function platformNumbers(version) {
	const v = parseVersion(version);
	const build = v.dev ?? STABLE_BUILD;
	return {
		wix: `${base(v)}.${build}`,
		versionCode: v.major * 10000000 + v.minor * 100000 + v.patch * 1000 + build,
	};
}

function replaceOnce(text, re, replacement, what) {
	if (!re.test(text)) throw new Error(`could not find ${what}`);
	return text.replace(re, replacement);
}

function unreleasedChangelog(text) {
	const heading = /^## Reacher CM \(unreleased(?:, ([^)]*))?\)$/m.exec(text);
	if (!heading) throw new Error('could not find "## Reacher CM (unreleased...)" in CHANGELOG.md');
	const body = text.slice(heading.index + heading[0].length);
	const pending = body.split(/^#{1,3} /m, 1)[0].trim();
	return { heading, pending };
}

export const edit = {
	packageJson: (t, v) => replaceOnce(t, /^(  "version": ")[^"]+(")/m, `$1${v}$2`, 'version in package.json'),
	packageLock: (t, v) => {
		const out = replaceOnce(t, /^(  "version": ")[^"]+(")/m, `$1${v}$2`, 'version in package-lock.json');
		return replaceOnce(out, /("packages": \{\s*"": \{\s*"name": "[^"]+",\s*"version": ")[^"]+(")/, `$1${v}$2`, 'root package in package-lock.json');
	},
	cargoToml: (t, v) => replaceOnce(t, /^(\[package\][^[]*?\nversion = ")[^"]+(")/, `$1${v}$2`, '[package] version in Cargo.toml'),
	cargoLock: (t, v) => replaceOnce(t, /(\nname = "reacher-cm"\nversion = ")[^"]+(")/, `$1${v}$2`, 'reacher-cm in Cargo.lock'),
	tauriConf: (t, v) => {
		const { wix, versionCode } = platformNumbers(v);
		let out = replaceOnce(t, /^(  "version": ")[^"]+(")/m, `$1${v}$2`, 'version in tauri.conf.json');
		out = replaceOnce(out, /("wix": \{\s*"version": ")[^"]+(")/, `$1${wix}$2`, 'bundle.windows.wix.version in tauri.conf.json');
		return replaceOnce(out, /("versionCode": )\d+/, `$1${versionCode}`, 'bundle.android.versionCode in tauri.conf.json');
	},
	metainfo: (t, v, { date, repo }) => {
		if (t.includes(`<release version="${v}"`)) {
			throw new Error(`the metainfo already lists ${v} (a release of that number exists, maybe Reach's own); pick a newer version, e.g. npm run release -- X.Y.Z`);
		}
		const type = parseVersion(v).dev !== null ? ' type="development"' : '';
		const entry =
			`    <release version="${v}" date="${date}"${type}>\n` +
			`      <url type="details">https://github.com/${repo}/releases/tag/v${v}</url>\n` +
			`    </release>\n`;
		return replaceOnce(t, /(<releases>\n)/, `$1${entry}`, '<releases> in the metainfo');
	},
	changelog: (t, v, { date }) => {
		const { heading, pending } = unreleasedChangelog(t);
		if (parseVersion(v).dev !== null) {
			return pending ? t.replace(heading[0], `${heading[0]}\n\n### v${v} · ${date}`) : t;
		}
		const stableHeading = `## Reacher CM v${v} (${date}${heading[1] ? `, ${heading[1]}` : ''})`;
		return t.replace(heading[0], `## Reacher CM (unreleased)\n\n${stableHeading}`);
	},
};

/** Every place the version lives, read from file contents. */
export function readVersions(read) {
	const tauri = JSON.parse(read(FILES.tauriConf));
	const lock = JSON.parse(read(FILES.packageLock));
	return {
		'package.json': JSON.parse(read(FILES.packageJson)).version,
		'package-lock.json': lock.version,
		'package-lock.json (packages[""])': lock.packages[''].version,
		'Cargo.toml': /^\[package\][^[]*?\nversion = "([^"]+)"/.exec(read(FILES.cargoToml))?.[1],
		'Cargo.lock': /\nname = "reacher-cm"\nversion = "([^"]+)"/.exec(read(FILES.cargoLock))?.[1],
		'tauri.conf.json': tauri.version,
		wix: tauri.bundle?.windows?.wix?.version,
		versionCode: tauri.bundle?.android?.versionCode,
	};
}

/** Problems that would make release.yml, the Rust tests or the installers refuse the version. */
export function checkVersions(read) {
	const found = readVersions(read);
	const version = found['tauri.conf.json'];
	const problems = [];
	for (const [where, v] of Object.entries(found)) {
		if (where === 'wix' || where === 'versionCode') continue;
		if (v !== version) problems.push(`${where} has ${v}, tauri.conf.json has ${version}`);
	}
	try {
		const want = platformNumbers(version);
		if (found.wix !== want.wix) problems.push(`bundle.windows.wix.version is ${found.wix}, should be ${want.wix}`);
		if (found.versionCode !== want.versionCode) problems.push(`bundle.android.versionCode is ${found.versionCode}, should be ${want.versionCode}`);
	} catch (e) {
		problems.push(e.message);
	}
	if (!read(FILES.metainfo).includes(`<release version="${version}"`)) problems.push(`the metainfo has no <release version="${version}">`);
	return { version, problems };
}

/** Titles of entries before the first dev release or older release heading. */
export function unreleasedEntryTitles(changelog) {
	const { pending } = unreleasedChangelog(changelog);
	return Array.from(pending.matchAll(/^- \*\*(.+?)\*\*/gm), (match) => match[1]);
}

export function draftNotes(version, previousTag, titles, sha = '') {
	const { dev: devNumber, nightly } = parseVersion(version);
	const dev = devNumber !== null;
	const lines = [
		nightly
			? `Reacher CM Nightly ${version}, built automatically from the fork's main${sha ? ` at ${sha.slice(0, 10)}` : ''}. Choose Nightly under Settings → About to get these.`
			: dev ? `Reacher CM Dev ${version}, a pre-release built from the fork's main.` : `Reacher CM ${version}.`,
		'',
	];
	if (titles.length) {
		lines.push(previousTag ? `New since ${previousTag}:` : 'New in this release:', '');
		for (const t of titles) lines.push(`- ${t}`);
	} else {
		lines.push('Fixes and small changes; see CHANGELOG.md.');
	}
	lines.push(
		'',
		'iPhone and iPad: add https://raw.githubusercontent.com/rsipka/ReacherCM/update-feed/apps.json as a source in LiveContainer to get updates.',
		'Full list of changes: https://github.com/rsipka/ReacherCM/blob/main/CHANGELOG.md',
	);
	return lines.join('\n') + '\n';
}

// ---------------------------------------------------------------------------
// The command line part.

class Abort extends Error {}

function parseArgs(argv) {
	const opts = { remote: 'origin' };
	const rest = [];
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i];
		if (a === '--dry-run' || a === '-n') opts.dryRun = true;
		else if (a === '--yes' || a === '-y') opts.yes = true;
		else if (a === '--direct') opts.direct = true;
		else if (a === '--no-edit') opts.noEdit = true;
		else if (a === '--skip-ci-check') opts.skipCi = true;
		else if (a === '--run-ci') opts.runCi = true;
		else if (a === '--remote') opts.remote = argv[++i];
		else if (a === '--help' || a === '-h') opts.help = true;
		else if (a.startsWith('-')) throw new Abort(`unknown option ${a}`);
		else rest.push(a);
	}
	if (rest.length !== 1 && !opts.help) throw new Abort('say what to release: dev, stable, YY.M.N[-dev.N], tag or nightly (--help for more)');
	opts.what = rest[0];
	return opts;
}

function git(args, { allowFail = false } = {}) {
	try {
		return execFileSync('git', args, { cwd: ROOT, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();
	} catch (e) {
		if (allowFail) return null;
		throw new Abort(`git ${args.join(' ')} failed:\n${e.stderr || e.message}`);
	}
}

function hasGh() {
	return spawnSync('gh', ['--version'], { stdio: 'ignore', shell: process.platform === 'win32' }).status === 0;
}

function gh(args, { allowFail = false } = {}) {
	const r = spawnSync('gh', args, { cwd: ROOT, encoding: 'utf8', shell: process.platform === 'win32' });
	if (r.status !== 0) {
		if (allowFail) return null;
		throw new Abort(`gh ${args.join(' ')} failed:\n${r.stderr}`);
	}
	return r.stdout.trim();
}

function repoSlug(remote) {
	const url = git(['config', '--get', `remote.${remote}.url`]);
	const m = /github\.com[:/]([^/]+\/[^/]+?)(?:\.git)?\/?$/.exec(url);
	if (!m) throw new Abort(`${remote} (${url}) is not a GitHub remote`);
	return m[1];
}

function today() {
	const d = new Date();
	return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
}

async function confirm(opts, question) {
	if (opts.yes || opts.dryRun) return true;
	if (!process.stdin.isTTY) throw new Abort(`${question} Run with --yes to go ahead without asking.`);
	const rl = createInterface({ input: process.stdin, output: process.stdout });
	const answer = (await rl.question(`${question} [y/N] `)).trim().toLowerCase();
	rl.close();
	return answer === 'y' || answer === 'yes';
}

/** Runs a command that changes something, or only prints it in a dry run. */
function act(opts, cmd, args) {
	console.log(`${opts.dryRun ? '[dry run] would run' : '$'} ${cmd} ${args.join(' ')}`);
	if (opts.dryRun) return '';
	return cmd === 'git' ? git(args) : gh(args);
}

/** Every v* tag, here and on the remote. */
function allTags(remote) {
	const local = (git(['tag', '--list', 'v*'], { allowFail: true }) ?? '').split('\n');
	const remoteTags = (git(['ls-remote', '--tags', '--refs', remote, 'refs/tags/v*'], { allowFail: true }) ?? '')
		.split('\n')
		.map((line) => line.split('refs/tags/')[1]);
	return [...new Set([...local, ...remoteTags].filter(Boolean))];
}

function tagExists(remote, tag) {
	return !!git(['ls-remote', '--tags', remote, `refs/tags/${tag}`]) || git(['tag', '--list', tag]) !== '';
}

function showChange(file, before, after) {
	const a = before.split('\n');
	const b = after.split('\n');
	console.log(`\n--- ${file}`);
	// The edits only replace or insert lines near each other, so a plain
	// line-by-line walk with resync is enough to show them.
	let i = 0;
	let j = 0;
	let shown = 0;
	while ((i < a.length || j < b.length) && shown < 40) {
		if (a[i] === b[j]) {
			i++;
			j++;
			continue;
		}
		const k = b.indexOf(a[i], j);
		if (k !== -1 && k - j <= 6) {
			while (j < k) console.log(`+ ${b[j++]}`), shown++;
			continue;
		}
		if (i < a.length) console.log(`- ${a[i++]}`), shown++;
		if (j < b.length) console.log(`+ ${b[j++]}`), shown++;
	}
}

function openEditor(path) {
	const editor = process.env.VISUAL || process.env.EDITOR || (process.platform === 'win32' ? 'notepad' : 'vi');
	const r = spawnSync(editor, [path], { stdio: 'inherit', shell: true });
	if (r.status !== 0) console.log(`(${editor} exited with ${r.status}; keeping the notes as they are)`);
}

async function bump(opts) {
	const { remote } = opts;
	const read = (f) => readFileSync(join(ROOT, f), 'utf8');
	const { version: current, problems } = checkVersions(read);
	let version;
	try {
		version = nextVersion(current, opts.what);
	} catch (e) {
		throw new Abort(e.message);
	}
	if (parseVersion(version).nightly) throw new Abort('nightly versions are made by nightly.yml (npm run release -- nightly)');
	// Nightly builds share the dev numbers: take the next free one.
	if (opts.what === 'dev') {
		git(['fetch', '--quiet', '--tags', remote], { allowFail: true });
		const skipped = skipNightlies(version, allTags(remote));
		if (skipped !== version) console.log(`${version} was taken by a nightly build; using ${skipped}.`);
		version = skipped;
	}
	const tag = `v${version}`;
	if (compareVersions(version, current) <= 0) throw new Abort(`${version} is not newer than the current ${current}`);
	const stable = parseVersion(version).dev === null;
	console.log(`Release ${current} -> ${version} (${stable ? 'stable release' : 'dev pre-release'})`);
	if (problems.length) console.log(`Note, the current version files disagree (fixed by this bump):\n  ${problems.join('\n  ')}`);

	// Start from an up-to-date, clean main.
	// A dry run only warns, so it can be tried from any branch.
	const need = (ok, msg) => {
		if (ok) return;
		if (!opts.dryRun) throw new Abort(msg);
		console.log(`[dry run] a real run would stop here: ${msg}`);
	};
	const branch = git(['rev-parse', '--abbrev-ref', 'HEAD']);
	need(branch === 'main', `switch to main first (on ${branch})`);
	need(!git(['status', '--porcelain']), 'the working tree has uncommitted changes; commit or stash them first');
	git(['fetch', '--quiet', '--tags', remote, 'main']);
	need(git(['rev-parse', 'HEAD']) === git(['rev-parse', `${remote}/main`]), `main is not the same as ${remote}/main; run git pull (or push) first`);
	if (tagExists(remote, tag)) throw new Abort(`tag ${tag} already exists`);
	const releaseBranch = `release/${tag}`;
	if (!opts.direct && git(['ls-remote', '--heads', remote, releaseBranch])) throw new Abort(`branch ${releaseBranch} already exists on ${remote}`);

	const repo = repoSlug(remote);
	const ctx = { date: today(), repo };
	const changes = new Map();
	for (const key of ['packageJson', 'packageLock', 'cargoToml', 'cargoLock', 'tauriConf', 'metainfo']) {
		changes.set(FILES[key], edit[key](read(FILES[key]), version, ctx));
	}
	const changelog = read(FILES.changelog);
	const releasedChangelog = edit.changelog(changelog, version, ctx);
	if (releasedChangelog !== changelog) changes.set(FILES.changelog, releasedChangelog);

	const previousTag = git(['describe', '--tags', '--abbrev=0', '--match', 'v*'], { allowFail: true });
	changes.set(FILES.notes, draftNotes(version, previousTag, unreleasedEntryTitles(changelog)));

	// Same checks release.yml and the Rust metainfo test make.
	const after = checkVersions((f) => changes.get(f) ?? read(f));
	if (after.problems.length) throw new Abort(`the bump left problems:\n  ${after.problems.join('\n  ')}`);

	for (const [file, text] of changes) {
		if (file === FILES.notes) console.log(`\n--- ${file} (new draft)\n${text.replace(/^/gm, '  ')}`);
		else showChange(file, read(file), text);
	}
	console.log('');

	if (opts.dryRun) {
		console.log('[dry run] no files written.');
	} else {
		for (const [file, text] of changes) writeFileSync(join(ROOT, file), text);
		console.log(`Release notes drafted in ${FILES.notes} (the release description and what the updater shows; keep it short: "- " lists, plain text and links).`);
		if (!opts.noEdit && !opts.yes && process.stdin.isTTY && (await confirm({}, 'Edit the release notes now?'))) openEditor(join(ROOT, FILES.notes));
	}

	const files = [...changes.keys()];
	const message = stable ? `Release Reacher CM ${tag}` : `Release Reacher CM Dev ${tag}`;
	if (opts.direct) {
		// Before main changes, so a stale check does not leave main bumped but untagged.
		if (!opts.dryRun) await ciCheck(opts, repo, git(['rev-parse', 'HEAD']));
		if (!(await confirm(opts, `Commit ${tag} on main, push main and the tag to ${remote}?`))) return restore(files);
		act(opts, 'git', ['add', ...files]);
		act(opts, 'git', ['commit', '-m', message]);
		act(opts, 'git', ['push', remote, 'main']);
		return tagAndPush(opts, { expect: version });
	}

	if (!(await confirm(opts, `Commit on ${releaseBranch}, push it and open a pull request?`))) return restore(files);
	act(opts, 'git', ['switch', '-c', releaseBranch]);
	act(opts, 'git', ['add', ...files]);
	act(opts, 'git', ['commit', '-m', message]);
	act(opts, 'git', ['push', '-u', remote, releaseBranch]);
	const body = `Bumps the version to ${version} and drafts the release notes. After merging, run \`npm run release -- tag\` to tag main, which starts release.yml.`;
	if (hasGh()) {
		const url = act(opts, 'gh', ['pr', 'create', '--repo', repo, '--base', 'main', '--head', releaseBranch, '--title', message, '--body', body]);
		if (url) console.log(url);
	} else {
		console.log(`Open the pull request: https://github.com/${repo}/compare/main...${releaseBranch}?expand=1`);
	}
	if (!opts.dryRun) act(opts, 'git', ['switch', 'main']);
	console.log(`\nNext: merge the pull request, then run  npm run release -- tag`);
}

function restore(files) {
	git(['checkout', '--', ...files]);
	console.log('Stopped; the files are back as they were.');
}

// An idle scheduled run succeeds with all builds skipped. Verify the jobs
// themselves before either the tag or nightly path can use a green run.
export function fullBuildPassed(jobs) {
	const required = [
		'frontend', 'web', 'test (ubuntu-22.04)', 'test (macos)',
		'test (windows-latest)', 'android', 'android-apk', 'Build check result',
	];
	return required.every((name) => jobs.some((job) => job.name === name && job.conclusion === 'success'));
}

export function latestFullBuild(runs, jobsFor) {
	return runs.find((run) => run.conclusion === 'success' && fullBuildPassed(jobsFor(run)));
}

function lastFullBuildCheck(repo) {
	const out = gh(['run', 'list', '--repo', repo, '--workflow', 'build-check.yml', '--branch', 'main', '--limit', '30', '--json', 'databaseId,event,headSha,conclusion,status,url,createdAt'], { allowFail: true });
	if (out === null) return null;
	const runs = JSON.parse(out).filter((r) => r.event === 'schedule' || r.event === 'workflow_dispatch');
	const green = latestFullBuild(runs, (run) => {
		const details = gh(['run', 'view', String(run.databaseId), '--repo', repo, '--json', 'jobs']);
		return JSON.parse(details).jobs;
	});
	return { green, running: runs.find((r) => r.status !== 'completed') };
}

async function ciCheck(opts, repo, sha) {
	if (opts.skipCi) return console.log('Skipping the Build check check (--skip-ci-check).');
	if (!hasGh()) throw new Abort('gh (GitHub CLI) is needed to check that the full Build check is green on main. Install it and run gh auth login, or pass --skip-ci-check if you checked it yourself.');
	const runs = lastFullBuildCheck(repo);
	if (!runs) throw new Abort('could not list Build check runs (gh auth login?); pass --skip-ci-check to tag anyway');
	const green = runs.green;
	if (green && git(['cat-file', '-e', `${green.headSha}^{commit}`], { allowFail: true }) !== null) {
		const changed = git(['diff', '--name-only', green.headSha, sha]).split('\n').filter(Boolean);
		const other = changed.filter((f) => !RELEASE_ONLY.has(f));
		if (other.length === 0) return console.log(`Full Build check is green for this code: ${green.url}`);
		console.log(`The last green full Build check (${green.url}) is older than ${other.length} changed file(s), e.g. ${other.slice(0, 3).join(', ')}.`);
	} else {
		console.log('No green full Build check (nightly or Run workflow) on main found.');
	}
	if (runs.running) throw new Abort(`a full Build check is running now: ${runs.running.url}\nTag once it is green.`);
	if (opts.runCi) {
		act(opts, 'gh', ['workflow', 'run', 'build-check.yml', '--repo', repo, '--ref', 'main']);
		throw new Abort(`started the full Build check on main: https://github.com/${repo}/actions/workflows/build-check.yml\nRun npm run release -- tag again once it is green (about 45 minutes).`);
	}
	throw new Abort('run it first with  npm run release -- tag --run-ci  (or pass --skip-ci-check)');
}

async function tagAndPush(opts, { expect } = {}) {
	const { remote } = opts;
	const repo = repoSlug(remote);
	let ref = `${remote}/main`;
	if (opts.dryRun && expect) {
		ref = 'HEAD';
		console.log('[dry run] checking the working tree as it would be after the bump is skipped; the bump above already passed the same checks.');
	} else {
		git(['fetch', '--quiet', '--tags', remote, 'main']);
	}
	const sha = git(['rev-parse', ref]);
	if (!(opts.dryRun && expect)) {
		const { version, problems } = checkVersions((f) => git(['show', `${ref}:${f}`]));
		if (problems.length) throw new Abort(`${ref} is not ready to tag:\n  ${problems.join('\n  ')}\nMerge the release pull request first.`);
		if (expect && version !== expect) throw new Abort(`${ref} has ${version}, expected ${expect}`);
		expect = version;
	}
	const tag = `v${expect}`;
	if (tagExists(remote, tag)) throw new Abort(`tag ${tag} already exists. Merge the release pull request first, or bump with  npm run release -- dev  (or stable).`);
	const notes = git(['show', `${ref}:${FILES.notes}`], { allowFail: true }) ?? '';
	console.log(`\nTag ${tag} on ${ref} (${sha.slice(0, 10)}), ${parseVersion(expect).dev !== null ? 'dev pre-release' : 'stable release'}.`);
	if (notes && !opts.dryRun) console.log(`Release notes:\n${notes.replace(/^/gm, '  ')}`);
	await ciCheck(opts, repo, sha);
	if (!(await confirm(opts, `Push tag ${tag}? This starts the release builds.`))) return console.log('Stopped; nothing tagged.');
	act(opts, 'git', ['tag', '-a', tag, '-m', `Reacher CM ${tag}`, sha]);
	act(opts, 'git', ['push', remote, `refs/tags/${tag}`]);
	if (opts.dryRun) return console.log('\n[dry run] nothing tagged or pushed.');
	console.log(`\nBuilds started: https://github.com/${repo}/actions/workflows/release.yml`);
	console.log('The release is published when every platform has built; a failed job leaves it as a draft, re-run that job.');
}

/**
 * nightly.yml's step. Builds main's current commit as a nightly when it is
 * new and its full Build check is green: stamps the version on a commit of
 * its own (a child of main, never pushed to a branch), tags it, and starts
 * release.yml on the tag, which publishes it to nightly.json.
 */
async function nightly(opts) {
	const { remote } = opts;
	const repo = repoSlug(remote);
	git(['fetch', '--quiet', '--tags', remote, 'main']);
	const sha = git(['rev-parse', `${remote}/main`]);
	const tags = allTags(remote);
	const skip = (why) => console.log(`No nightly build: ${why}`);
	// A commit that is already a release, or already has its nightly.
	const pointing = git(['tag', '--points-at', sha, '-l', 'v*']);
	if (pointing) return skip(`${sha.slice(0, 10)} is already released as ${pointing.split('\n')[0]}.`);
	for (const tag of tags.filter((t) => t.endsWith('.nightly'))) {
		if (git(['rev-parse', `${tag}^{commit}^`], { allowFail: true }) === sha) return skip(`${tag} already builds ${sha.slice(0, 10)}.`);
	}
	if (!opts.skipCi) {
		const runs = lastFullBuildCheck(repo);
		if (!runs) throw new Abort('could not list Build check runs');
		const green = runs.green;
		const ok = green && git(['cat-file', '-e', `${green.headSha}^{commit}`], { allowFail: true }) !== null
			&& git(['diff', '--name-only', green.headSha, sha]).split('\n').filter((f) => f && !RELEASE_ONLY.has(f)).length === 0;
		if (!ok) return skip(`no green full Build check covers ${sha.slice(0, 10)} yet.`);
		console.log(`Full Build check is green for this code: ${green.url}`);
	}

	const read = (f) => git(['show', `${sha}:${f}`]);
	const { version: current } = checkVersions(read);
	const version = nightlyVersion(current, tags);
	const tag = `v${version}`;
	console.log(`Nightly ${tag} from ${sha.slice(0, 10)} (main has ${current}).`);

	const ctx = { date: today(), repo };
	const changes = new Map();
	for (const key of ['packageJson', 'packageLock', 'cargoToml', 'cargoLock', 'tauriConf', 'metainfo']) {
		changes.set(FILES[key], edit[key](read(FILES[key]), version, ctx));
	}
	const previous = tags.filter((t) => VERSION_RE.test(t.slice(1)) && !t.endsWith('.nightly') && compareVersions(t.slice(1), version) < 0)
		.sort((a, b) => compareVersions(a.slice(1), b.slice(1))).pop() ?? '';
	changes.set(FILES.notes, draftNotes(version, previous, unreleasedEntryTitles(read(FILES.changelog)), sha));
	const after = checkVersions((f) => changes.get(f) ?? read(f));
	if (after.problems.length) throw new Abort(`the stamp left problems:\n  ${after.problems.join('\n  ')}`);
	if (opts.dryRun) {
		for (const [file, text] of changes) showChange(file, read(file), text);
		return console.log('\n[dry run] nothing committed, tagged or pushed.');
	}

	// The stamped files go into a commit on top of main's, built without
	// touching the working tree: a temporary index from main's tree.
	const env = { ...process.env, GIT_INDEX_FILE: resolve(ROOT, git(['rev-parse', '--git-path', 'nightly-index'])) };
	const run = (args, input) => execFileSync('git', args, { cwd: ROOT, encoding: 'utf8', env, input }).trim();
	try {
		run(['read-tree', sha]);
		for (const [file, text] of changes) {
			const blob = run(['hash-object', '-w', '--stdin'], text);
			run(['update-index', '--add', '--cacheinfo', `100644,${blob},${file}`]);
		}
		const tree = run(['write-tree']);
		const commit = run(['-c', 'user.name=github-actions[bot]', '-c', 'user.email=41898282+github-actions[bot]@users.noreply.github.com',
			'commit-tree', tree, '-p', sha, '-m', `Reacher CM Nightly ${tag}`]);
		run(['-c', 'user.name=github-actions[bot]', '-c', 'user.email=41898282+github-actions[bot]@users.noreply.github.com',
			'tag', '-a', tag, '-m', `Reacher CM Nightly ${tag} (main at ${sha})`, commit]);
	} finally {
		rmSync(env.GIT_INDEX_FILE, { force: true });
	}
	act(opts, 'git', ['push', remote, `refs/tags/${tag}`]);
	// A tag pushed with the workflow's own token starts no workflow, so ask
	// for the release run directly (workflow_dispatch is exempt). Pushed by a
	// person, the tag starts release.yml itself.
	if (process.env.GITHUB_ACTIONS === 'true') act(opts, 'gh', ['workflow', 'run', 'release.yml', '--repo', repo, '--ref', tag]);
	console.log(`Builds started: https://github.com/${repo}/actions/workflows/release.yml`);
}

async function main() {
	const opts = parseArgs(process.argv.slice(2));
	if (opts.help) {
		const head = readFileSync(fileURLToPath(import.meta.url), 'utf8').split('\n').slice(1);
		console.log(head.slice(0, head.findIndex((l) => !l.startsWith('//'))).map((l) => l.replace(/^\/\/ ?/, '')).join('\n'));
		return;
	}
	if (opts.what === 'tag') return tagAndPush(opts);
	if (opts.what === 'nightly') return nightly(opts);
	if (opts.what !== 'dev' && opts.what !== 'stable' && !VERSION_RE.test(opts.what)) throw new Abort(`unknown release ${opts.what}: use dev, stable, YY.M.N[-dev.N] or tag`);
	return bump(opts);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === realpathSync(process.argv[1])) {
	main().catch((e) => {
		console.error(`release: ${e instanceof Abort || !process.env.DEBUG ? e.message : e.stack}`);
		process.exit(1);
	});
}

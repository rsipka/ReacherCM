import type { WebSsh } from './ssh';
import { isBmcOs } from '#lib/data/distro-icons.js';

/** Match desktop monitoringWanted, including the explicit session override. */
export function monitoringWanted(os: string, override: unknown, serverMonitoring: boolean) {
	if (typeof override === 'boolean') return override;
	return serverMonitoring && os !== 'windows' && !isBmcOs(os);
}

// One fixed exec request per sample. The final marker distinguishes a valid
// empty user list from a missing utility or a truncated response.
const linux = [
	'head -1 /proc/stat',
	'cat /proc/net/dev',
	'cat /proc/meminfo',
	'df -P /',
	'(w -hs 2>/dev/null || who) && echo REACH_USERS_OK'
].join('; echo REACH_SECTION; ') + '; echo REACH_END';

// Same running physical interfaces as the desktop RouterOS collector.
const router = [
	':put ("cpu=".[/system resource get cpu-load])',
	':put ("mem=".[/system resource get free-memory]."/".[/system resource get total-memory])',
	':put ("hdd=".[/system resource get free-hdd-space]."/".[/system resource get total-hdd-space])',
	':put ("uptime=".[/system resource get uptime])',
	':do {:foreach i in=[/interface find where running && (type="ether" || type="wlan" || type="wifi" || type="wifiwave2" || type="lte")] do={:put ("if=".[/interface get $i rx-byte]."/".[/interface get $i tx-byte])}} on-error={}',
	':do {:foreach u in=[/user active find] do={:put ("user=".[/user active get $u name]."|".[/user active get $u via]."|".[/user active get $u address])}; :put "REACH_USERS_OK"} on-error={}',
	':put "REACH_END"'
].join('; ');

interface Sample {
	time: number;
	total?: number;
	idle?: number;
	rx?: number;
	tx?: number;
	cpu?: number;
	ram?: number;
	disk?: number;
	users?: string[];
	uptime?: string;
}

export interface Reading extends Sample {
	down?: number;
	up?: number;
}

function used(free: number, total: number) {
	if (total > 0 && free >= 0 && free <= total) return Math.round(100 * (total - free) / total);
}

function traffic(sample: Sample, rx: number, tx: number) {
	sample.rx = (sample.rx ?? 0) + rx;
	sample.tx = (sample.tx ?? 0) + tx;
}

class UnsupportedHost extends Error {}

function parseLinux(output: string, time: number): Sample {
	const sections = output.split(/^REACH_SECTION$/m);
	if (sections.length !== 5) throw new UnsupportedHost('Missing Linux stats');
	const [stat, network, memory, disk, users] = sections;
	const sample: Sample = { time };
	const cpu = /^cpu\s+([\d \t]+)$/m.exec(stat)?.[1].trim().split(/\s+/).map(Number);
	if (cpu && cpu.length >= 5) {
		// Linux already counts guest and guest_nice in user and nice.
		sample.total = cpu.slice(0, 8).reduce((sum, value) => sum + value, 0);
		sample.idle = cpu[3] + cpu[4];
	}
	for (const line of network.split('\n')) {
		const match = /^\s*([^:\s]+):\s*([\d \t]+)$/.exec(line);
		if (!match || match[1] === 'lo') continue;
		const fields = match[2].trim().split(/\s+/).map(Number);
		if (fields.length >= 10) traffic(sample, fields[0], fields[8]);
	}
	const mem: Record<string, number> = {};
	for (const [, key, value] of memory.matchAll(/^(\w+):\s+(\d+) kB/gm)) mem[key] = Number(value);
	sample.ram = used(mem.MemAvailable ?? mem.MemFree + mem.Buffers + mem.Cached, mem.MemTotal);
	const percent = Number(/\s(\d+)%\s+\/\s*$/m.exec(disk)?.[1]);
	if (percent <= 100) sample.disk = percent;
	if (/^REACH_USERS_OK$/m.test(users)) {
		sample.users = [];
		for (const line of users.split('\n')) {
			const [name, tty, source] = line.trim().split(/\s+/);
			if (!tty) continue;
			const host = /\(([^()]+)\)\s*$/.exec(line)?.[1] ?? (/[.:]/.test(source ?? '') ? source : '');
			sample.users.push(name + '@' + tty + (host ? ' (' + host + ')' : ''));
		}
	}
	return sample;
}

function parseRouter(output: string, time: number): Sample {
	const sample: Sample = { time };
	const cpu = Number(/^cpu=(\d+)%?$/m.exec(output)?.[1]);
	if (cpu <= 100) sample.cpu = cpu;
	sample.uptime = /^uptime=(.+)$/m.exec(output)?.[1];
	for (const [, key, left, right] of output.matchAll(/^(mem|hdd|if)=(\d+)\/(\d+)$/gm)) {
		if (key === 'if') traffic(sample, Number(left), Number(right));
		else sample[key === 'mem' ? 'ram' : 'disk'] = used(Number(left), Number(right));
	}
	if (/^REACH_USERS_OK$/m.test(output)) {
		sample.users = Array.from(output.matchAll(/^user=([^|\n]+)\|([^|\n]*)\|(.*)$/gm),
			([, name, via, address]) => name + '@' + via + (address ? ' (' + address + ')' : ''));
	}
	return sample;
}

export function readStats(output: string, routerOS: boolean, time: number, previous?: Reading): Reading {
	const text = output.replaceAll('\r', '').trimEnd();
	if (text.length > 65536 || !text.endsWith('\nREACH_END')) throw new Error('Incomplete monitoring output');
	const next: Reading = routerOS ? parseRouter(text, time) : parseLinux(text, time);
	// A valid memory pair is the desktop collector's RouterOS success check.
	if (routerOS && next.ram === undefined) throw new Error('Missing RouterOS memory');
	if (!routerOS && next.total === undefined && next.ram === undefined && next.rx === undefined) {
		throw new UnsupportedHost('Missing Linux counters');
	}
	if (!previous || time <= previous.time) return next;
	if (next.total !== undefined && next.idle !== undefined && previous.total !== undefined && previous.idle !== undefined) {
		next.cpu = used(next.idle - previous.idle, next.total - previous.total);
	}
	const seconds = (time - previous.time) / 1000;
	if (next.rx !== undefined && previous.rx !== undefined && next.rx >= previous.rx) next.down = Math.round((next.rx - previous.rx) / seconds);
	if (next.tx !== undefined && previous.tx !== undefined && next.tx >= previous.tx) next.up = Math.round((next.tx - previous.tx) / seconds);
	return next;
}

// Only one request per visible pane, and at most four across the page.
// WebSsh.exec caps each stream at 64 KiB and drops its channel on stop.
const interval = 3000;
const linuxRetryDelays = [3000, 6000, 12000, 24000];
const routerFailureLimit = 3;
let running = 0;
export function monitor(ssh: Pick<WebSsh, 'exec'>, routerOS: boolean, publish: (reading: Reading | 'retrying' | null) => void) {
	let stopped = false;
	let failures = 0;
	let timer: ReturnType<typeof setTimeout>;
	let cancel: ((reason: string) => void) | undefined;
	let previous: Reading | undefined;

	async function poll() {
		if (running >= 4) {
			timer = setTimeout(poll, 1000);
			return;
		}
		running++;
		const stop = new Promise<string>(resolve => (cancel = resolve));
		const deadline = setTimeout(() => cancel?.('timeout'), 8000);
		try {
			const result = JSON.parse(await ssh.exec(routerOS ? router : linux, stop));
			if (stopped) return;
			if (!routerOS && (result.exitCode === 127 || /bad command name|syntax error|not recognized as an internal or external command/i.test(result.stderr))) {
				throw new UnsupportedHost('Unsupported command');
			}
			if (result.exitCode !== 0 || result.exitSignal) throw new Error('Probe failed');
			previous = readStats(result.stdout, routerOS, performance.now(), previous);
			failures = 0;
			publish(previous);
			if (!stopped) timer = setTimeout(poll, interval);
		} catch (error) {
			if (stopped) return;
			failures++;
			// Stay on the selected protocol. RouterOS gives up on the third
			// consecutive failure. Linux backs off only for transient errors.
			if (routerOS) {
				if (failures >= routerFailureLimit) return publish(null);
				timer = setTimeout(poll, interval);
			} else {
				const delay = linuxRetryDelays[failures - 1];
				if (error instanceof UnsupportedHost || delay === undefined) return publish(null);
				timer = setTimeout(poll, delay);
			}
			publish('retrying');
		} finally {
			clearTimeout(deadline);
			cancel = undefined;
			running--;
		}
	}
	void poll();
	return () => {
		stopped = true;
		clearTimeout(timer);
		cancel?.('cancelled');
	};
}

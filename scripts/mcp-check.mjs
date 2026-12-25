// A real MCP client over stdin and stdout, through the connector, against the real engine and agent server on a fake
// Google. Everything lives in a temporary folder. Usage: node scripts/mcp-check.mjs
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync } from 'node:fs';
import http from 'node:http';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const tauri = join(root, 'src-tauri');
const target = process.env.CARGO_TARGET_DIR ?? join(tauri, 'target');
const data = realpathSync(mkdtempSync(join(tmpdir(), 'nana-mcp-check-')));
const children = [];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failed = 0;
function check(what, ok, detail = '') {
	console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok || !detail ? '' : `\n     ${detail}`}`);
	if (!ok) failed++;
}

function start(command, args, env = {}) {
	const child = spawn(command, args, { env: { ...process.env, ...env }, stdio: ['pipe', 'pipe', 'inherit'] });
	children.push(child);
	child.lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
	return child;
}
const nextLine = async (child) => (await child.lines.next()).value ?? '';
const gone = (child) => (child.exitCode !== null ? Promise.resolve() : new Promise((r) => child.once('exit', r)));

const freePort = () =>
	new Promise((r) => {
		const s = createServer().listen(0, '127.0.0.1', () => {
			const { port } = s.address();
			s.close(() => r(port));
		});
	});

/** One MCP client, as an agent would run it. */
function client(env) {
	const child = start(join(target, 'debug/nanobanana-studio'), ['mcp', '--agent', 'claude_code'], env);
	const waiting = new Map();
	let id = 0;
	(async () => {
		for await (const line of child.lines) {
			const m = JSON.parse(line);
			waiting.get(m.id)?.(m);
			waiting.delete(m.id);
		}
	})();
	const send = (m) => child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...m }) + '\n');
	const ask = (method, params) =>
		new Promise((resolve, reject) => {
			const mine = ++id;
			const timer = setTimeout(() => reject(new Error(`${method} did not answer in 30 seconds`)), 30_000);
			waiting.set(mine, (m) => (clearTimeout(timer), resolve(m)));
			send({ id: mine, method, params });
		});
	return {
		child,
		ask,
		tell: (method) => send({ method }),
		async call(name, args = {}) {
			const m = await ask('tools/call', { name, arguments: args });
			const content = m.result?.content ?? [];
			return { text: content[0]?.text ?? JSON.stringify(m.error), error: m.result?.isError === true, image: content.find((c) => c.type === 'image') };
		},
	};
}

/** A bare request to the server, for the things a good client never does. */
const raw = (port, headers) =>
	new Promise((resolve, reject) => {
		const body = JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list' });
		const r = http.request(
			{ host: '127.0.0.1', port, path: '/mcp', method: 'POST', headers: { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body), ...headers } },
			(res) => (res.resume(), resolve(res.statusCode)),
		);
		r.on('error', reject);
		r.end(body);
	});

async function until(what, look, ok) {
	let last;
	for (let i = 0; i < 120; i++) {
		last = await look();
		if (ok(last.text)) return last;
		await sleep(500);
	}
	check(what, false, last.text);
	return last;
}
const cardIds = (text) => [...text.matchAll(/^Card ([^\s:]+):/gm)].map((m) => m[1]);
const jobId = (text) => text.match(/^Job ([^\s:]+):/m)?.[1];

async function main() {
	execFileSync('cargo', ['build', '--quiet', '--bin', 'nanobanana-studio', '--example', 'mcp-host'], { cwd: tauri, stdio: 'inherit' });

	const googlePort = await freePort();
	const google = `http://127.0.0.1:${googlePort}`;
	start('node', [join(root, 'scripts/fake-google.mjs'), String(googlePort)]);
	const env = { NANA_DATA_DIR: data, NANA_GOOGLE_URL: google };

	const host = start(join(target, 'debug/examples/mcp-host'), [], env);
	const person = async (line) => (host.stdin.write(line + '\n'), nextLine(host));
	const port = Number((await nextLine(host)).split(' ')[1]);
	check('the server listens', port > 0);

	check('connecting writes the config', (await person('connect claude_code')) === 'ok');
	const entry = JSON.parse(readFileSync(join(data, 'home/.claude.json'), 'utf8')).mcpServers.nanastudio;
	check('the config starts the connector', entry.args.join(' ') === 'mcp --agent claude_code', JSON.stringify(entry.args));
	check('the skill is installed', existsSync(join(data, 'home/.claude/skills/nana-studio/SKILL.md')));
	const tokenFile = join(data, 'agents/claude_code.token');
	check('the token file is private', (statSync(tokenFile).mode & 0o777) === 0o600);

	const c = client(env);
	const hello = await c.ask('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'mcp-check', version: '1' } });
	c.tell('notifications/initialized');
	check('initialize', hello.result?.protocolVersion === '2025-06-18');
	const modern = await c.ask('server/discover', { _meta: { 'io.modelcontextprotocol/protocolVersion': '2026-07-28', 'io.modelcontextprotocol/clientCapabilities': {} } });
	check('discover, the 2026-07-28 way', modern.result?.supportedVersions?.includes('2026-07-28'), JSON.stringify(modern));
	check('20 tools', (await c.ask('tools/list', {})).result.tools.length === 20);

	const status = await c.call('get_status');
	check('get_status', !status.error && status.text.includes('Google key: set'), status.text);

	const made = await c.call('save_workflow', { call_id: 'check-workflow', name: 'Check', write_prompts: false, when: 'now', size: '1K', approve: 'yes', upscale: 'no', export: true });
	const workflow = made.text.match(/Workflow ([^\s:]+):/)?.[1];
	check('save_workflow', !made.error && Boolean(workflow), made.text);

	const job = { workflow_id: workflow, ideas: ['A red kite over a hill', 'A green boat at dawn'] };
	const price = await c.call('estimate_job', job);
	check('estimate_job', price.text.includes('This makes 2 pictures') && price.text.includes('about $0.07'), price.text);

	const began = performance.now();
	const started = await c.call('start_job', { call_id: 'job-1', ...job });
	check('start_job returns an id at once', !started.error && Boolean(jobId(started.text)) && performance.now() - began < 2000, started.text);
	const again = await c.call('start_job', { call_id: 'job-1', ...job });
	check('the same call_id does not start it twice', jobId(again.text) === jobId(started.text), again.text);

	const id = jobId(started.text);
	const ready = await until('progress', () => c.call('get_job', { job_id: id }), (t) => t.includes('2 pictures wait for a decision'));
	check('progress', ready.text.includes('2 of 2 made'), ready.text);
	const cards = cardIds(ready.text);

	const card = await c.call('get_card', { card_id: cards[0] });
	const jpeg = Buffer.from(card.image?.data ?? '', 'base64');
	check('get_card gives a state and a file path', card.text.includes('needs a decision') && card.text.includes(join(data, '')), card.text);
	check('get_card gives a small JPEG', card.image?.mimeType === 'image/jpeg' && jpeg[0] === 0xff && jpeg[1] === 0xd8 && jpeg.length <= 75_000, `${jpeg.length} bytes`);

	const decided = await c.call('decide_cards', { call_id: 'decide-1', card_ids: cards, decision: 'approve', reason: 'Both match the idea.' });
	const wish = decided.text.match(/^Request: (\S+)$/m)?.[1];
	check('decide_cards waits for a person, as agents may not approve at first', !decided.error && Boolean(wish), decided.text);
	check('the person allows that too', (await person(`allow ${wish}`)) === 'ok');
	const done = await until('export', () => c.call('get_job', { job_id: id }), (t) => t.includes('State: done'));
	const exported = execFileSync('find', [data, '-type', 'f', '-path', '*A red kite*'], { encoding: 'utf8' });
	check('export', exported.trim().length > 0, `${done.text}\n${exported}`);

	const many = { call_id: 'job-2', workflow_id: workflow, ideas: Array.from({ length: 40 }, (_, i) => `Bird number ${i + 1}`) };
	const over = await c.call('start_job', many);
	check('over the limit it waits for a person', !over.error && over.text.includes('Waiting for a person'), over.text);
	const pending = await c.call('list_requests');
	const request = pending.text.match(/^Request ([^\s:]+):/m)?.[1];
	check('list_requests shows it', Boolean(request), pending.text);
	check('the person allows it', (await person(`allow ${request}`)) === 'ok');
	const allowed = await c.call('list_requests', { request_id: request });
	check('and the job is there', Boolean(jobId(allowed.text)), allowed.text);
	const stopped = await c.call('cancel_job', { job_id: jobId(allowed.text) ?? '' });
	check('cancel_job', !stopped.error, stopped.text);

	check('the socket folder is private', (statSync(join(data, 'agents')).mode & 0o777) === 0o700 && statSync(join(data, 'agents/app.sock')).isSocket());
	check('another agent connects', (await person('connect other')) === 'ok');
	const bearer = (id) => ({ Authorization: `Bearer ${readFileSync(join(data, `agents/${id}.token`), 'utf8').trim()}` });
	const good = bearer('other');
	const hosted = { Host: `127.0.0.1:${port}` };
	check('the right token and host get in', (await raw(port, { ...good, ...hosted })) === 200);
	check('the token of a named agent opens nothing by address', (await raw(port, { ...hosted, ...bearer('claude_code') })) === 401);
	check('a wrong token is refused', (await raw(port, { ...hosted, Authorization: 'Bearer wrong' })) === 401);
	check('a wrong host is refused', (await raw(port, { ...good, Host: 'evil.example' })) === 403);

	host.stdin.end();
	await gone(host);
	// A stranger takes the port the app had. It must hear nothing.
	let heard = 0;
	const stranger = createServer(() => heard++);
	await new Promise((r) => stranger.listen(port, '127.0.0.1', r));
	const closed = await c.call('get_status');
	check('with the app closed it says to open it', closed.error && closed.text.startsWith('Open Nana Studio'), closed.text);
	check('and sends nothing to whoever has the old port', heard === 0);
	stranger.close();
	c.child.stdin.end();
	await gone(c.child);
	check('the connector ends when the agent does', c.child.exitCode === 0);
}

try {
	await main();
} catch (e) {
	check('the run finished', false, e.stack);
} finally {
	for (const child of children) if (child.exitCode === null) child.kill();
	rmSync(data, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'All passed');
process.exit(failed ? 1 : 0);

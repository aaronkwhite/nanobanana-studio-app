// A stand-in for Google's image API, for development. It costs nothing and answers like the real one.
//
//   node scripts/fake-google.mjs [port] [folder of sample jpgs]
//
// Start the app with NANA_GOOGLE_URL=http://127.0.0.1:<port> and NANA_DATA_DIR=<a test folder>.
// Without a folder every picture is a plain color. Waits, in milliseconds:
//   FAKE_BATCH_MS  how long a batch takes (default 20000)
//   FAKE_LIVE_MS   how long one picture takes (default 1500)
// Words in a prompt that make it go wrong:
//   FAIL_SAFETY   blocked
//   FAIL_DROP     the connection drops before the answer (in a batch: right after the batch was made)
//   FAIL_429      too busy
//   FAIL_MISSING  an answer without a picture (in a batch: no answer for that picture)

import { createServer } from 'node:http';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { crc32, deflateSync } from 'node:zlib';

const port = Number(process.argv[2] ?? 8787);
const folder = process.argv[3];
const batchMs = Number(process.env.FAKE_BATCH_MS ?? 20000);
const liveMs = Number(process.env.FAKE_LIVE_MS ?? 1500);
const samples = folder ? readdirSync(folder).filter((f) => /\.jpe?g$/i.test(f)).sort().map((f) => join(folder, f)) : [];

const url = `http://127.0.0.1:${port}`;
const files = new Map();
const batches = new Map();
let count = 0;

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

/** A PNG of one color, with the size and shape that were asked for. */
function plainPng({ imageSize = '1K', aspectRatio = '1:1' } = {}) {
	const [w, h] = aspectRatio.split(':').map(Number);
	const side = (Number(imageSize.replace('K', '')) || 1) * 1024;
	const width = Math.round(side * Math.sqrt(w / h));
	const height = Math.round(side * Math.sqrt(h / w));
	const color = [80 + ((count * 53) % 150), 80 + ((count * 97) % 150), 80 + ((count * 31) % 150)];
	const row = Buffer.concat([Buffer.from([0]), Buffer.alloc(width * 3, Buffer.from(color))]);
	const part = (name, data) => {
		const body = Buffer.concat([Buffer.from(name), data]);
		const out = Buffer.alloc(body.length + 8);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), body.length + 4);
		return out;
	};
	const head = Buffer.alloc(13);
	head.writeUInt32BE(width, 0);
	head.writeUInt32BE(height, 4);
	head.set([8, 2, 0, 0, 0], 8);
	return Buffer.concat([
		Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
		part('IHDR', head),
		part('IDAT', deflateSync(Buffer.alloc(row.length * height, row))),
		part('IEND', Buffer.alloc(0))
	]);
}

const textOf = (request) => (request.contents ?? []).flatMap((c) => c.parts ?? []).map((p) => p.text ?? '').join('\n');
const usage = { promptTokenCount: 200, candidatesTokenCount: 1120, totalTokenCount: 1320 };

/** The answer to one request, the same alone or in a batch. */
function answer(request) {
	const text = textOf(request);
	const config = request.generationConfig ?? request.generation_config ?? {};
	if (text.includes('FAIL_SAFETY')) return { promptFeedback: { blockReason: 'SAFETY' }, usageMetadata: usage };
	const say = (parts) => ({ candidates: [{ content: { role: 'model', parts }, finishReason: 'STOP' }], usageMetadata: usage });
	if (config.responseMimeType === 'application/json') {
		const n = config.responseJsonSchema?.properties?.prompts?.minItems ?? 1;
		const idea = text.split('Idea:\n').pop().trim();
		const prompts = Array.from({ length: n }, (_, i) => `${idea}, close up on wet river stones, soft morning light, take ${i + 1}`);
		return say([{ text: JSON.stringify({ prompts }) }]);
	}
	if (text.includes('FAIL_MISSING')) return say([{ text: 'I cannot make a picture of that.' }]);
	count += 1;
	const sample = samples[count % samples.length];
	const [mimeType, bytes] = sample ? ['image/jpeg', readFileSync(sample)] : ['image/png', plainPng(config.imageConfig)];
	return say([{ inlineData: { mimeType, data: bytes.toString('base64') } }]);
}

function result({ key, request }) {
	const text = textOf(request);
	if (text.includes('FAIL_MISSING')) return [];
	if (text.includes('FAIL_429')) return [{ key, error: { code: 429, message: 'Resource has been exhausted.', status: 'RESOURCE_EXHAUSTED' } }];
	return [{ key, response: answer(request) }];
}

function show(batch) {
	const now = Date.now();
	const ended = batch.cancelled || now >= batch.ready;
	const state = batch.cancelled ? 'CANCELLED' : ended ? 'SUCCEEDED' : now < batch.ready - batchMs / 2 ? 'PENDING' : 'RUNNING';
	return {
		name: batch.name,
		metadata: { '@type': 'type.googleapis.com/google.ai.generativelanguage.v1main.GenerateContentBatch', name: batch.name, displayName: batch.displayName, model: batch.model, state: `BATCH_STATE_${state}` },
		done: ended,
		...(state === 'SUCCEEDED' && { response: { responsesFile: batch.results } })
	};
}

const server = createServer(async (req, res) => {
	const { pathname, searchParams } = new URL(req.url, url);
	const chunks = [];
	for await (const chunk of req) chunks.push(chunk);
	const body = Buffer.concat(chunks);
	const json = (value, status = 200, headers = {}) => {
		res.writeHead(status, { 'content-type': 'application/json', ...headers });
		res.end(JSON.stringify(value));
	};
	const no = (code, message, status) => json({ error: { code, message, status } }, code);
	// Only the path: the key is in a header and stays there.
	console.log(new Date().toTimeString().slice(0, 8), req.method, pathname);
	if (!req.headers['x-goog-api-key']) return no(403, 'Method doesn\'t allow unregistered callers.', 'PERMISSION_DENIED');

	const call = pathname.match(/^\/v1beta\/models\/([^/:]+):(\w+)$/);
	const batch = batches.get(pathname.match(/^\/v1beta\/(batches\/[\w-]+)(:cancel)?$/)?.[1]);
	if (req.method === 'GET' && pathname === '/v1beta/models') return json({ models: [{ name: 'models/fake' }] });

	if (req.method === 'POST' && call?.[2] === 'generateContent') {
		const request = JSON.parse(body);
		const text = textOf(request);
		if (text.includes('FAIL_429')) return no(429, 'Resource has been exhausted.', 'RESOURCE_EXHAUSTED');
		await wait(liveMs);
		if (text.includes('FAIL_DROP')) return req.socket.destroy();
		return json(answer(request));
	}

	if (req.method === 'POST' && pathname === '/upload/v1beta/files') {
		const name = `files/up${files.size + 1}`;
		files.set(name, Buffer.alloc(0));
		return json({}, 200, { 'x-goog-upload-url': `${url}/upload/put/${name}` });
	}
	if (req.method === 'POST' && pathname.startsWith('/upload/put/')) {
		const name = pathname.slice('/upload/put/'.length);
		files.set(name, body);
		return json({ file: { name, sizeBytes: String(body.length), state: 'ACTIVE' } });
	}

	if (req.method === 'POST' && call?.[2] === 'batchGenerateContent') {
		const { display_name: displayName, input_config: input } = JSON.parse(body).batch;
		const lines = String(files.get(input.file_name) ?? '').split('\n').filter(Boolean).map((l) => JSON.parse(l));
		if (!lines.length) return no(400, 'The input file is empty.', 'INVALID_ARGUMENT');
		const id = batches.size + 1;
		const made = { name: `batches/fake${id}`, displayName, model: `models/${call[1]}`, ready: Date.now() + batchMs, results: `files/out${id}`, lines };
		batches.set(made.name, made);
		console.log(`         a batch of ${lines.length}, ready in ${batchMs} ms`);
		if (lines.some((l) => textOf(l.request).includes('FAIL_DROP'))) return req.socket.destroy();
		return json(show(made));
	}
	if (req.method === 'GET' && pathname === '/v1beta/batches') return json({ operations: [...batches.values()].reverse().map(show) });
	if (batch && req.method === 'GET') return json(show(batch));
	if (batch && req.method === 'POST' && pathname.endsWith(':cancel')) {
		if (Date.now() < batch.ready) batch.cancelled = true;
		return json({});
	}
	const out = pathname.match(/^\/download\/v1beta\/(files\/\w+):download$/)?.[1];
	const done = [...batches.values()].find((b) => b.results === out);
	if (req.method === 'GET' && done && searchParams.get('alt') === 'media') {
		// Made once, so a second download gives the same pictures.
		done.answers ??= done.lines.flatMap(result).map((l) => JSON.stringify(l) + '\n').join('');
		res.writeHead(200, { 'content-type': 'application/octet-stream' });
		return res.end(done.answers);
	}
	return no(404, 'Requested entity was not found.', 'NOT_FOUND');
});

server.listen(port, '127.0.0.1', () => console.log(`Fake Google on ${url}, ${samples.length ? `${samples.length} sample pictures` : 'plain colors'}`));

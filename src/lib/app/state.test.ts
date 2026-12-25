import { beforeEach, describe, expect, it, vi } from 'vitest';
import { app } from './state.svelte';
import { call, connect } from './backend';
import { createMock } from '$lib/dev/mock';
import { about, amount, price, usd } from './format';
import type { Card, MakeRequest, Reference } from '$lib/types/engine';

vi.mock('./backend', () => ({ call: vi.fn(), connect: vi.fn(), setWindowTheme: vi.fn(), fileUrl: (p: string) => p }));

const sent = (cmd: string) => vi.mocked(call).mock.calls.filter((c) => c[0] === cmd);
const request = () => sent('make_picture').at(-1)![1]!.request as MakeRequest;

beforeEach(async () => {
	vi.clearAllMocks();
	const engine = createMock();
	vi.mocked(call).mockImplementation((cmd, args = {}) => engine.call(cmd, args) as Promise<never>);
	vi.mocked(connect).mockImplementation(async () => (await engine.call('snapshot', {})) as never);
	await app.start();
	app.freshPicture();
	app.message = null;
});

describe('making a picture', () => {
	it('sends the prompt, then asks what should change', async () => {
		app.create.prompt = ' A red canoe ';
		await app.make();
		expect(request()).toMatchObject({ card_id: null, mode: 'new', base_version: null, text: 'A red canoe' });
		expect(app.create.mode).toBe('change');
	});

	it('sends nothing without words', async () => {
		app.create.prompt = '   ';
		await app.make();
		expect(sent('make_picture')).toHaveLength(0);
	});

	it('pays once when Make it is pressed twice', async () => {
		app.create.prompt = 'A red canoe';
		await Promise.all([app.make(), app.make()]);
		expect(sent('make_picture')).toHaveLength(1);
	});

	it('does not send a change while the picture it changes is still being made', async () => {
		app.create.prompt = 'A red canoe';
		await app.make();
		app.create.change = 'At night';
		await app.make();
		expect(sent('make_picture')).toHaveLength(1);
		expect(app.create.change).toBe('At night');
	});

	it('changes the try that is on screen, not the newest', async () => {
		app.openSession(app.sessions.find((j) => j.cards[0].versions.length === 3)!);
		app.create.viewing = app.tries[0].id;
		app.create.change = 'Warmer';
		await app.make();
		expect(request()).toMatchObject({ mode: 'change', base_version: app.tries[0].id, text: 'Warmer' });
	});

	it('keeps at most 14 references and says so', () => {
		const refs = Array.from({ length: 16 }, (_, i): Reference => ({ id: `r${i}`, name: '', path: '', thumb: '' }));
		app.addReferences(refs);
		app.addReferences(refs.slice(0, 2));
		expect(app.create.references).toHaveLength(14);
		expect(app.message?.text).toMatch(/14/);
	});

	it('adds the same picture once when it is picked twice', () => {
		const r = (id: string): Reference => ({ id, name: '', path: '', thumb: '' });
		app.addReferences([r('a'), r('a'), r('b')]);
		expect(app.create.references.map((x) => x.id)).toEqual(['a', 'b']);
	});

	it('keeps the good files when one cannot be opened', async () => {
		const engine = vi.mocked(call).getMockImplementation()!;
		vi.mocked(call).mockImplementation(((cmd: string, args: { paths: string[] }) =>
			cmd === 'add_references' && args.paths[0] === 'bad.txt' ? Promise.reject({ code: 'bad_reference', message: 'No.' }) : engine(cmd, args)) as never);
		await app.addFiles(['one.png', 'bad.txt', 'two.png']);
		expect(app.create.references).toHaveLength(2);
		expect(app.message?.text).toBe('No.');
	});
});

describe('decisions', () => {
	const waiting = (): Card[] => app.board.flatMap((j) => j.cards).filter((c) => c.state === 'needs_you');

	it('undoes the latest decision first, then the one before', async () => {
		const [a, b] = waiting();
		await app.decide([a.id], 'approve', a.name);
		await app.decide([b.id], 'reject', b.name);
		await app.undo();
		await app.undo();
		expect(sent('undo').map((c) => c[1]!.card_ids)).toEqual([[b.id], [a.id]]);
	});

	it('says why in plain words when the engine refuses', async () => {
		vi.mocked(call).mockRejectedValueOnce('This is over today’s limit.');
		expect(await app.decide(['x'], 'approve', 'X')).toBe(false);
		expect(app.message?.text).toBe('This is over today’s limit.');
	});

	it('counts jobs and requests that wait for a person', () => {
		const jobs = app.board.filter((j) => j.column === 'needs_you').length;
		expect(app.needsYou).toBe(jobs + app.snap!.requests.length);
	});
});

describe('money in words', () => {
	it('reads amounts the way people type them', () => {
		const typed = ['2.50', '$2.50', '2,50', '1,000', '$1,234.5', '.5', '20', ' 5 '];
		expect(typed.map(amount)).toEqual([2.5, 2.5, 2.5, 1000, 1234.5, 0.5, 20, 5]);
		expect(['', '$', 'five', '1,2,3', '-1', '1.2.3', '2,5000', '0,500'].map(amount)).toEqual(Array(8).fill(null));
	});
	it('never shows a small cost as zero', () => {
		expect(usd(0.0004)).toBe('under $0.01');
		expect(about(0.0004)).toBe('under $0.01');
		expect(usd(0)).toBe('$0.00');
	});
	it('batch is half price', () => {
		const m = app.snap!.models;
		const o = { ...app.snap!.settings.defaults, size: '1K' };
		expect(price(m, { ...o, when: 'batch' })! * 2).toBeCloseTo(price(m, { ...o, when: 'now' })!);
	});
});

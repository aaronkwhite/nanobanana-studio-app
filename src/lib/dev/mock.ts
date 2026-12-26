// A stand-in engine with sample data, for working on the screens. Never part of a build.
// ?test=<scene> picks what it holds. TestBar.svelte switches between them.
import type {
	Actor, Batch, Card, CardState, Column, Job, MakeRequest, Reference, Request, Settings, Snapshot,
	StartRequest, Step, Version, Workflow
} from '$lib/types/engine';

const P: Record<string, [number, number]> = { '1K': [0.0336, 0.0168], '2K': [0.0504, 0.0252], '4K': [0.113, 0.0567] };
const you: Actor = { kind: 'you' };
const ag = (id: string, name: string): Actor => ({ kind: 'agent', id, name });
const claude = ag('claude_code', 'Claude Code'), codex = ag('codex', 'Codex'), gemini = ag('gemini_cli', 'Gemini CLI');
/** Read straight from the dev server, so a build never picks them up. A name without a file shows a lost picture. */
const pic = (n: string) => `/src/lib/dev/samples/${n}.jpg`;
let n = 0;
const id = (p: string) => `${p}${++n}`;
const at = (mins: number) => new Date(Date.now() - mins * 60000).toISOString();
const options = (when: 'now' | 'batch' = 'now', shape = '16:9', size = '1K') => ({ model: 'gemini-nano-banana-3', size, shape, when });

const DROPPED = 'The connection dropped before Google answered. This may have been charged.';
const MAYBE = 'May have been charged. Try again only if you want to risk paying twice.';
const BLOCKED = 'Google blocked this picture. Change the prompt to try again.';

export const SCENES = {
	all: 'Everything', first: 'First run', none: 'No jobs yet', paused: 'Paused', offline: 'No connection', off: 'Agents turned off', stop: 'Could not start'
};

export function createMock(scene = new URLSearchParams(location.search).get('test') ?? 'all') {
	const first = scene === 'first';
	const empty = first || scene === 'none';
	const RULES = ['No text', 'No hands', 'Keep the hook visible'];
	const PROMPT = 'Macro photograph of a tied fishing fly on a dark studio background. Side view, every fiber sharp.';
	const steps: Step[] = [
		{ kind: 'write_prompts', instructions: 'Describe one photograph of the idea. Name the light, the angle and the background.', per_idea: 1 },
		{ kind: 'generate', guardrails: RULES, options: options('batch'), references: [] },
		{ kind: 'approve', person_only: false },
		{ kind: 'upscale', size: '4K', when: 'batch' },
		{ kind: 'export', folder: null, name_pattern: '{number} {name}' }
	];
	const workflows: Workflow[] = [
		{ id: 'ideas', name: 'Ideas to export', description: 'Turns a list of ideas into finished files. Nothing is enlarged until it is approved.', steps, built_in: true, made_by: you, updated_at: at(9000) },
		{ id: 'drafts', name: 'Quick drafts', description: 'Makes small pictures right away for trying things out.', steps: [{ kind: 'generate', guardrails: [], options: options(), references: [] }, { kind: 'approve', person_only: false }], built_in: true, made_by: you, updated_at: at(9000) },
		...(empty ? [] : [
			{ id: 'phone', name: 'Phone wallpapers', description: 'Tall pictures, saved to their own folder.', steps: [{ kind: 'generate', guardrails: ['No text'], options: options('now', '9:16', '2K'), references: [] }, { kind: 'approve', person_only: true }, { kind: 'export', folder: '~/Pictures/Wallpapers', name_pattern: '{name}' }], built_in: false, made_by: you, updated_at: at(300) },
			{ id: 'logos', name: 'Client logos', description: '', steps, built_in: false, made_by: claude, updated_at: at(90) }
		] as Workflow[])
	];
	const version = (img: string | null, ask: string, number = 1, extra: Partial<Version> = {}): Version => ({
		id: id('v'), number, kind: 'image', base: null, ask, state: img ? 'ready' : 'making', error: null, path: img && pic(img), thumb: img && pic(img),
		width: null, height: null, options: options(), cost: P['1K'][0], batch_id: null, asked_by: you, created_at: at(12), ...extra
	});
	const card = (name: string, img: string | null, state: CardState, extra: Partial<Card> = {}): Card => {
		const v = img ? [version(img, PROMPT)] : [];
		return { id: id('c'), job_id: '', name, idea: name, prompt: PROMPT, guardrails: RULES, options: options(), references: [], state, step: 'approve', say: '', error: null, current: v[0]?.id ?? null, versions: v, notes: [], with_agent: null, follow_cost: 0, next_cost: state === 'needs_you' ? 0.0567 : state === 'failed' || state === 'unclear' ? P['1K'][0] : null, history: [], ...extra };
	};
	const job = (name: string, by: Actor, column: Column, cards: Card[], extra: Partial<Job> = {}): Job => {
		const j: Job = { id: id('j'), name, kind: 'board', workflow_id: 'ideas', workflow_name: 'Ideas to export', steps, started_by: by, column, say: '', total: cards.length, made: cards.length, cost_so_far: 0.05, cost_max: 0.31, created_at: at(40), finished_at: column === 'done' ? at(30) : null, cards, ...extra };
		cards.forEach((c) => (c.job_id = j.id));
		return j;
	};
	const tall = { options: options('now', '9:16') };
	const tries = card('Krystal Bugger', null, 'done', { prompt: 'A Krystal Bugger fishing fly in a vise, side view, dark studio background, every fiber sharp.' });
	tries.versions = [version('rqjif3', tries.prompt), version('k-close', 'Come in closer', 2), version('k-flip', 'Turn it to face the other way', 3)];
	tries.versions[1].base = tries.versions[0].id;
	tries.versions[2].base = tries.versions[1].id;
	tries.current = tries.versions[2].id;
	const older = (name: string, img: string) => job(name, you, 'done', [card(name, img, 'done')], { kind: 'create' });
	/** One picture on Create, stopped in a given state. */
	const session = (name: string, state: CardState, versions: Version[], extra: Partial<Card> = {}) =>
		job(name, you, state === 'working' ? 'making' : state === 'done' ? 'done' : 'needs_you', [
			card(name, null, state, { prompt: versions[0]?.ask ?? PROMPT, step: 'generate', versions, current: versions.findLast((v) => v.state === 'ready')?.id ?? null, ...extra })
		], { kind: 'create' });
	const refs = (...names: string[]): Reference[] => names.map((x) => ({ id: id('ref'), name: x, path: pic(x), thumb: pic(x) }));
	/** The states a normal day rarely shows. */
	const rest = (): Job[] => [
		job('Trout streamers', claude, 'todo', [card('Zonker', 'mitq9u', 'needs_agent', { with_agent: { name: 'Claude Code', since: at(6) }, notes: [{ id: id('n'), by: you, text: 'The tail is too short. Make it as long as the body.', created_at: at(6) }] })], { say: 'With Claude Code since 4:31' }),
		job('Every fly in the winter box, photographed on river stones for the new catalog', gemini, 'needs_you', [
			card('Stonefly nymph with rubber legs and a gold tungsten bead', 'msuhrw', 'needs_you', { references: refs('so0xav', 'qr24hh', 'm5ri62'), notes: [{ id: id('n'), by: gemini, text: 'I matched the light of the first reference.', created_at: at(9) }, { id: id('n'), by: you, text: 'Better. Keep this angle for the rest.', created_at: at(5) }] }),
			card('Lost picture', 'gone', 'needs_you'), card('Woolly Bugger', 'uptk4u', 'needs_you'), card('Square one', 'k-square', 'needs_you', { options: options('now', '1:1') }), card('Tall one', 'tall3', 'needs_you', tall)
		]),
		job('Dry flies in 4K', gemini, 'enlarging', [card('Adams', 'lig4xf', 'working', { step: 'upscale' }), card('Royal Wulff', 'qgtklw', 'working', { step: 'upscale' })], { say: 'Stopping. Google may still finish it.' }),
		job('Carp flies', you, 'done', [card('Carp Bitter', 'p47mpt', 'done'), card('Backstabber', 't6ec1n', 'rejected'), card('Hybrid Worm', null, 'cancelled', { step: 'generate' })], { say: '1 done, 1 rejected, 1 cancelled' }),
		job('Bass poppers', codex, 'done', [card('Bass popper', 'qnsh6j', 'rejected')], { say: 'Rejected' }),
		session('Being made', 'working', [version(null, 'A dry fly floating on dark water, seen from just above the surface.')]),
		session('Change being made', 'working', [version('uuqewa', 'A fox hair streamer on slate.'), version(null, 'Make the background lighter', 2)]),
		session('Blocked by Google', 'failed', [version(null, 'A fly that Google will not make.', 1, { state: 'failed', error: BLOCKED, cost: 0 })], { error: BLOCKED, next_cost: null }),
		session('Google was busy', 'failed', [version('n71s3v', 'A large pike fly on wet wood.'), version(null, 'Move it to the left', 2, { state: 'failed', error: 'Google is busy. Nothing was charged.', cost: 0 })], { next_cost: 0.0353 }),
		session('No clear answer', 'unclear', [version(null, 'A midge on a fingertip.', 1, { state: 'unclear', error: DROPPED })], { error: DROPPED }),
		session('Over the limit', 'needs_you', [], { prompt: 'A box of forty flies, seen from above.', error: 'This goes over the $20.00 that everyone can spend each day.', next_cost: 0.0336 })
	];
	let jobs: Job[] = empty ? [] : [
		job('Winter fly set', claude, 'needs_you', [card('Balanced $ Minnow', 'qr24hh', 'needs_you'), card('BWO Nymph', 'so0xav', 'needs_you'), card('Chan’s Straggle Leech', 'nhf59g', 'needs_you')]),
		job('Mouse fly for night fishing', codex, 'needs_you', [card('FurFace Seducer Mouse', 'm5ri62', 'needs_you')]),
		job('Glow Tube Streamer', codex, 'needs_you', [card('Glow Tube Streamer', null, 'failed', { error: BLOCKED, say: BLOCKED, step: 'generate', next_cost: null })]),
		job('Autumn streamers', claude, 'needs_you', [card('Olive Streamer', 'so0xav', 'needs_you', { step: 'upscale', error: 'This goes over the $20.00 that everyone can spend each day.', next_cost: 0.0567 })]),
		job('River set', codex, 'needs_you', [card('Hare’s Ear', null, 'failed', { say: 'Google is busy. Nothing was charged.', error: 'Google is busy. Nothing was charged.', step: 'generate' }), card('Prince Nymph', null, 'unclear', { say: MAYBE, error: DROPPED, step: 'generate' }), card('Copper John', null, 'needs_you', { step: 'generate', error: 'This would go over the $0.10 this job was started with.', next_cost: 0.0336 })]),
		job('Pike eyes', you, 'needs_you', [card('Pike eyes', null, 'unclear', { error: DROPPED, say: MAYBE, step: 'generate' })]),
		job('Phone wallpapers', gemini, 'needs_you', [card('Bunny Brush Sculpin, tall', 'tall1', 'needs_you', tall), card('Buford, tall', 'tall2', 'needs_you', tall)]),
		job('Caddis on cork, eight angles', claude, 'todo', [], { total: 8, made: 0, cost_max: 0.13 }),
		job('Pike flies, white background', you, 'todo', [], { total: 4, made: 0, cost_max: 0.13 }),
		job('Spring nymphs', claude, 'making', [card('Easy Cased Caddis', 'lig4xf', 'waiting')], { total: 12, made: 5, say: 'Making Zebra Midge' }),
		job('Sculpin set', codex, 'making', [], { total: 6, made: 0, say: 'Batch sent 9:31. Next check 10:01.' }),
		job('Midge close-up', claude, 'enlarging', [card('Two Bit Midge', 'wyi8q8', 'working')], { say: 'Making 1 picture in 4K' }),
		job('Krystal Bugger', claude, 'done', [card('Krystal Bugger', 'rqjif3', 'done')], { say: 'Saved, 4K' }),
		job('Hot Head Foxie', codex, 'done', [card('Hot Head Foxie', 'uuqewa', 'done')], { say: 'Saved, 4K' }),
		job('Buford', you, 'done', [card('Buford', 'n71s3v', 'done')], { say: 'Saved, 4K' }),
		job('Krystal Bugger', you, 'done', [tries], { kind: 'create' }),
		older('October Caddis', 't6ec1n'), older('Dragon Tail Pike Fly', 'p47mpt'), older('Jig-A-Lid', 'qnsh6j'),
		...rest()
	];
	let requests: Request[] = empty ? [] : [{ id: 'r1', agent: 'Codex', action: 'start_job', title: 'Spring hatch', card_ids: [], text: 'Codex wants to start this: 8 pictures, up to $1.78. That is over the $1 it can spend without asking.\nIdeas:\n"Blue Winged Olive on wet slate"\n"Hendrickson at first light"\n"March Brown on a cedar rail"\n"Quill Gordon, close up"\n"Sulphur dun in tall grass"\n"Light Cahill over still water"\n"Green Drake on river stones"\n"Caddis pupa in the film"', max_cost: 1.78, created_at: at(2), expires_at: at(-9000) }, { id: 'r2', agent: 'Claude Code', action: 'save_workflow', title: 'Client logos', card_ids: [], text: 'Claude Code wants to change this workflow:\nRemove the approval step\nRemove the guardrail "No text"\nMake pictures in 4K, not 1K\nSend them now, not as a batch\nRename it to "Tidy up"', max_cost: 0, created_at: at(1), expires_at: at(-9000) }, { id: 'r3', agent: 'Codex', action: 'make_picture', title: 'FurFace Seducer Mouse', card_ids: jobs.filter((j) => j.name === 'Mouse fly for night fishing').flatMap((j) => j.cards.map((c) => c.id)), text: 'Codex wants to change this picture, for up to $0.04.\nChange: "Turn it to face left and make the tail longer"', max_cost: 0.04, created_at: at(1), expires_at: at(-9000) }];
	const batches: Batch[] = empty ? [] : [{ id: 'b1', kind: 'image', state: 'at_google', stopping: false, google_state: 'Running', count: 6, saved: 0, names: ['Sculpin set'], job_ids: jobs.filter((j) => j.name === 'Sculpin set').map((j) => j.id), sent_at: at(24), last_checked: at(5), next_check: at(-10), cost: 0.1 },
		{ id: 'b2', kind: 'upscale', state: 'at_google', stopping: true, google_state: 'Running', count: 2, saved: 0, names: ['Dry flies in 4K'], job_ids: jobs.filter((j) => j.name === 'Dry flies in 4K').map((j) => j.id), sent_at: at(51), last_checked: at(2), next_check: at(-8), cost: 0.1134 }];
	let settings: Settings = {
		appearance: new URLSearchParams(location.search).get('theme') ?? 'auto', image_folder: '~/Pictures/Nana Studio', shortcuts: true, defaults: options(), default_guardrails: empty ? [] : [...RULES], agents_enabled: !empty && scene !== 'off',
		permissions: { look: 'allow', make: 'allow', start: 'allow', approve: 'ask', edit_workflow: 'ask' }, limits: { agent_start: 1, agents_day: 5, everyone_day: 20 },
		notify: { needs_you: true, agent_asks: true, finished: true, limit: true }, paused: scene === 'paused'
	};
	let key = !first;
	const conn: Record<string, boolean> = { claude_code: !empty, codex: !empty, gemini_cli: !empty };
	let changed = () => {};
	const touch = () => changed();
	const all = () => jobs.flatMap((j) => j.cards);
	const find = (c: string) => all().find((x) => x.id === c)!;
	const POOL = ['k-close', 't6ec1n', 'k-flip', 'm5ri62', 'rqjif3', 'qgtklw'];
	const wait = (ms: number, f: () => void) => setTimeout(() => (settings.paused ? wait(400, f) : (f(), touch())), ms);
	const settle = (j: Job) => {
		if (j.cards.some((c) => ['needs_you', 'failed', 'unclear'].includes(c.state))) return void (j.column = 'needs_you');
		const kept = j.cards.filter((c) => c.state === 'waiting');
		if (!kept.length) return void ((j.column = 'done'), (j.finished_at = at(0)), (j.say = 'Nothing kept'));
		j.column = 'enlarging';
		j.say = `Making ${kept.length} picture${kept.length > 1 ? 's' : ''} in 4K`;
		wait(7000, () => {
			if (j.column !== 'enlarging') return;
			kept.forEach((c) => (c.state = 'done'));
			j.column = 'done'; j.finished_at = at(0); j.say = 'Saved, 4K';
		});
	};
	const run = (j: Job) => {
		j.column = 'making'; j.say = 'Writing prompts';
		const next = () => {
			if (j.column !== 'making') return;
			if (j.made < j.total) { j.made++; j.say = 'Making the next picture'; wait(900, next); }
			else { const c = card(j.name, POOL[n % 6], 'needs_you', { job_id: j.id }); j.cards = [c]; settle(j); }
		};
		wait(1400, next);
	};
	const col = (s: Snapshot['agents'][number]['name']) => jobs.filter((j) => j.started_by.kind === 'agent' && j.started_by.name === s);
	const snapshot = (): Snapshot => structuredClone({
		jobs, workflows, requests, batches, settings, offline: scene === 'offline', key: { has_key: key, last_worked: key ? at(14) : null }, spend: { today: empty ? 0 : 0.59, agents_today: 0.41 },
		agents: [['claude_code', 'Claude Code'], ['codex', 'Codex'], ['gemini_cli', 'Gemini CLI'], ['claude_desktop', 'Claude Desktop'], ['antigravity', 'Antigravity'], ['cursor', 'Cursor'], ['vs_code', 'VS Code'], ['devin', 'Devin Desktop'], ['opencode', 'OpenCode'], ['other', 'Another agent']].map(([i, name]) => ({ id: i, name, connected: !!conn[i], installed: i !== 'devin', last_active: conn[i] ? at(4) : null, running: col(name).filter((j) => ['making', 'enlarging'].includes(j.column)).length, waiting: col(name).filter((j) => j.column === 'needs_you').length })),
		models: [{ id: 'gemini-nano-banana-3', name: 'Nano Banana 3', can_upscale: true }, { id: 'gemini-nano-banana-2.1', name: 'Nano Banana 2.1', can_upscale: false }].map((m) => ({ ...m, shapes: ['16:9', '3:2', '4:3', '1:1', '4:5', '2:3', '9:16'], prices: Object.entries(P).map(([size, [now, batch]]) => ({ size, now, batch })), reference: { now: 0.00168, batch: 0.00084 } }))
	});
	const held = new Map<string, CardState>();
	const C: Record<string, (a: any) => unknown> = {
		snapshot: () => {
			if (scene === 'stop') throw { code: 'storage', message: 'The app’s data could not be opened. The disk may be full.' };
			return snapshot();
		},
		get_card: ({ card_id }) => ({ ...find(card_id), history: [{ at: at(12), by: you, text: 'Picture made, 1K', cost: 0.0336 }, { at: at(13), by: claude, text: 'Prompt written', cost: 0.0004 }] }),
		make_picture: ({ request: r }: { request: MakeRequest }) => {
			let c = r.card_id ? find(r.card_id) : null;
			if (!c) { c = card(r.text.split(/[.,]/)[0].slice(0, 48), null, 'working', { prompt: r.text, guardrails: r.guardrails, options: r.options, step: 'generate' }); jobs.unshift(job(c.name, you, 'making', [c], { kind: 'create' })); }
			if (r.mode === 'new') c.prompt = r.text;
			if (/limit/i.test(r.text)) { c.state = 'needs_you'; c.step = 'generate'; c.error = 'This goes over the $20.00 that everyone can spend each day.'; c.next_cost = P[r.options.size][0]; if (!c.versions.length || !r.base_version) return c; }
			const v = version(null, r.text, c.versions.length + 1, { base: r.base_version, options: r.options, cost: P[r.options.size][r.options.when === 'now' ? 0 : 1], created_at: at(0), batch_id: r.options.when === 'batch' ? 'b1' : null });
			c.versions.push(v);
			const c2 = c;
			wait(r.options.when === 'now' ? 3200 : 9000, () => {
				if (/fail/i.test(r.text)) { v.state = c2.state = 'failed'; v.cost = 0; c2.next_cost = null; v.error = 'Google blocked this picture. Change the prompt to try again.'; return; }
				if (/busy/i.test(r.text)) { v.state = c2.state = 'failed'; v.cost = 0; c2.next_cost = v.base ? 0.0353 : 0.0336; v.error = 'Google is busy. Nothing was charged.'; return; }
				v.path = v.thumb = pic(r.options.shape === '9:16' ? 'tall3' : r.options.shape === '1:1' ? 'k-square' : POOL[v.number % 6]); v.state = 'ready'; c2.current = v.id;
				const j = jobs.find((j) => j.id === c2.job_id)!; if (j.kind === 'board') { c2.state = 'needs_you'; settle(j); }
			});
			return c;
		},
		select_version: ({ card_id, version_id }) => { find(card_id).current = version_id; return find(card_id); },
		decide: ({ card_ids, decision }) => card_ids.map((i: string) => { const c = find(i); held.set(i, c.state); c.state = decision === 'approve' ? 'waiting' : decision === 'reject' ? 'rejected' : 'needs_you'; settle(jobs.find((j) => j.id === c.job_id)!); return c; }),
		undo: ({ card_ids }) => card_ids.map((i: string) => { const c = find(i); c.state = held.get(i) ?? c.state; settle(jobs.find((j) => j.id === c.job_id)!); return c; }),
		retry_cards: ({ card_ids, prompt }) => card_ids.map((i: string) => { const c = find(i); if (prompt) c.prompt = prompt; const j = jobs.find((j) => j.id === c.job_id)!, last = c.versions.at(-1); c.state = 'working'; c.error = null; if (j.kind === 'create') { C.make_picture({ request: { card_id: c.id, mode: 'change', base_version: last?.base ?? null, text: last?.ask ?? c.prompt, guardrails: c.guardrails, references: [], options: last?.options ?? c.options } }); return c; } c.state = 'working'; c.error = null; j.made = 0; run(j); return c; }),
		estimate: ({ request: r }: { request: StartRequest }) => { const k = r.ideas.length, w = r.when === 'now' ? 0 : 1; const up = workflows.find((x) => x.id === r.workflow_id)!.steps.some((s) => s.kind === 'upscale'); return { pictures: k, until_approval: k * P['1K'][w], if_all_approved: k * (P['1K'][w] + (up ? P['4K'][w] : 0)) }; },
		start_job: ({ request: r }: { request: StartRequest }) => { const j = job(r.name ?? (r.ideas.length > 1 ? `${r.ideas[0].split(',')[0]} and ${r.ideas.length - 1} more` : r.ideas[0]), you, 'todo', [], { total: r.ideas.length, made: 0, cost_max: r.ideas.length * 0.07 }); jobs.unshift(j); if (r.start) run(j); return j; },
		begin_job: ({ job_id }) => { const j = jobs.find((j) => j.id === job_id)!; run(j); return j; },
		cancel_job: ({ job_id }) => { const j = jobs.find((j) => j.id === job_id)!; j.column = 'done'; j.say = 'Cancelled'; j.finished_at = at(0); j.cards.forEach((c) => { if (!['done', 'rejected'].includes(c.state)) c.state = 'cancelled'; }); return j; },
		delete_job: ({ job_id }) => { jobs = jobs.filter((j) => j.id !== job_id); },
		answer_request: ({ request_id, allow }) => { const r = requests.find((x) => x.id === request_id)!; requests = requests.filter((x) => x !== r); if (allow) { const j = job(r.title, codex, 'making', [], { total: 24, made: 0 }); jobs.unshift(j); run(j); } },
		add_note: ({ card_id, text, to_agent }) => { const c = find(card_id); c.notes.push({ id: id('n'), by: you, text, created_at: at(0) }); if (to_agent) { c.state = 'needs_agent'; c.with_agent = { name: 'Claude Code', since: at(0) }; } return c; },
		take_back: ({ card_id }) => { const c = find(card_id); c.state = 'needs_you'; c.with_agent = null; return c; },
		add_references: () => { const x = ['so0xav', 'm5ri62', 'uuqewa', 'qr24hh'][n % 4]; return [{ id: id('ref'), name: x, path: pic(x), thumb: pic(x) } as Reference]; },
		reference_from_version: ({ version_id }) => { const v = all().flatMap((c) => c.versions).find((v) => v.id === version_id)!; return { id: 'ref-' + v.id, name: 'Picture', path: v.path, thumb: v.thumb }; },
		save_workflow: ({ workflow: w }: { workflow: Workflow }) => { const x = { ...w, id: w.id || id('w'), updated_at: at(0) }, i = workflows.findIndex((y) => y.id === x.id); if (i < 0) workflows.push(x); else workflows[i] = x; return x; },
		duplicate_workflow: ({ workflow_id }) => { const w = workflows.find((x) => x.id === workflow_id)!, x = { ...structuredClone(w), id: id('w'), name: `${w.name} copy`, built_in: false }; workflows.push(x); return x; },
		delete_workflow: ({ workflow_id }) => { workflows.splice(workflows.findIndex((w) => w.id === workflow_id), 1); },
		save_settings: ({ settings: s }) => { settings = s; }, set_paused: ({ paused }) => { settings.paused = paused; },
		save_key: ({ confirm }) => { ask(confirm); key = true; }, delete_key: ({ confirm }) => { ask(confirm); key = false; }, test_key: () => true,
		connect_preview: ({ id: i }) => ({ path: '~/.codex/config.toml', change: `[mcp_servers.nanastudio]\ncommand = "/Applications/Nana Studio.app/Contents/MacOS/nanobanana-studio"\nargs = ["mcp", "--agent", "${i}"]`, restart_needed: true, note: '' }),
		connect_agent: ({ id: i }) => { conn[i] = true; }, disconnect_agent: ({ id: i }) => { conn[i] = false; },
		check_batch() {}, cancel_batch: ({ batch_id }) => { batches.find((b) => b.id === batch_id)!.stopping = true; }, send_batch_now() {}, show_in_finder() {}, copy_image() {}, show_saved() {}, drag_out() {},
		export_pictures: ({ version_ids, name, folder }) => version_ids.map((_: string, i: number) => `${folder ?? '~/Downloads'}/${name}${version_ids.length > 1 ? ` ${i + 1}` : ''}.jpg`), open_link() {}
	};
	function ask(confirm: boolean) {
		if (key && !confirm && batches.length) throw { code: 'batch_running', message: '6 pictures are at Google. They can only be collected with the key that sent them.' };
	}
	return {
		onChange: (f: () => void) => (changed = f),
		call: async (cmd: string, args: Record<string, unknown>) => {
			if (!C[cmd]) throw `The stand-in engine does not know "${cmd}".`;
			await new Promise((r) => setTimeout(r, 30));
			const r = C[cmd](args);
			return r === undefined ? r : structuredClone(r);
		}
	};
}

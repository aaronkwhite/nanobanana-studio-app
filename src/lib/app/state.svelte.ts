import { tick } from 'svelte';
import { call, connect, followTransparency, setWindowTheme } from './backend';
import { canDecide, currentOf, isHeld, needsYou, price, reason } from './format';
import type {
	Card,
	Decision,
	ImageOptions,
	Job,
	MakeRequest,
	Reference,
	Settings,
	Snapshot,
	Version
} from '$lib/types/engine';

export type Screen = 'create' | 'board' | 'workflows' | 'settings';
export type SettingsPage = 'General' | 'Google' | 'Agents' | 'Limits' | 'Notifications';

class Create {
	cardId = $state<string | null>(null);
	/** The try on screen. */
	viewing = $state<string | null>(null);
	mode = $state<'new' | 'change'>('new');
	prompt = $state('');
	change = $state('');
	guardrails = $state<string[]>([]);
	references = $state<Reference[]>([]);
	options = $state<ImageOptions>({ model: '', size: '1K', shape: '16:9', when: 'now' });
	sending = $state(false);
}

class App {
	snap = $state.raw<Snapshot | null>(null);
	problem = $state('');
	screen = $state<Screen>('create');
	page = $state<SettingsPage>('General');
	/** Shows only jobs started by this agent, or by "you". */
	agent = $state('');
	/** On Create: your pictures with their names, and the tries. Null follows whether a picture is open. */
	list = $state<boolean | null>(null);
	thread = $state(true);
	/** The card in the large view, and the cards the arrows move through. */
	open = $state<string | null>(null);
	around = $state<string[]>([]);
	/** The large view opens with the prompt ready to be changed. */
	editing = $state(false);
	newJob = $state(false);
	/** The workflow New job opens with. */
	flow = $state('');
	/** The list in New job, kept if it is closed. */
	ideas = $state('');
	dragging = $state(false);
	message = $state<{ id: number; text: string; undo?: () => void } | null>(null);
	create = new Create();
	#undo: string[][] = [];
	#loading: Promise<void> | null = null;
	#again = false;
	#saving: Promise<void> = Promise.resolve();

	async start() {
		try {
			this.snap = await connect({
				changed: () => this.reload(),
				menu: (id) => this.menu(id),
				files: (paths) => this.addFiles(paths),
				dragging: (over) => (this.dragging = over)
			});
			this.#defaults();
			this.applyTheme();
			await followTransparency();
		} catch (e) {
			this.problem = reason(e);
		}
	}

	/** Everyone who asks gets a snapshot that was taken after they asked. */
	reload(): Promise<void> {
		this.#again = true;
		return (this.#loading ??= this.#load());
	}
	async #load() {
		try {
			while (this.#again) {
				this.#again = false;
				this.snap = await call<Snapshot>('snapshot');
			}
		} catch (e) {
			this.say(reason(e));
		} finally {
			this.#loading = null;
		}
	}

	#defaults() {
		this.create.options = { ...this.snap!.settings.defaults };
		this.create.guardrails = [...this.snap!.settings.default_guardrails];
	}

	applyTheme() {
		const a = this.snap?.settings.appearance;
		const fixed = a === 'light' || a === 'dark' ? a : null;
		if (fixed) document.documentElement.dataset.theme = fixed;
		else delete document.documentElement.dataset.theme;
		setWindowTheme(fixed);
	}

	/** Runs a command, reloads, and says so in plain words if it fails. Only a failure gives undefined. */
	async run<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T | undefined> {
		try {
			const r = await call<T>(cmd, args);
			await this.reload();
			return (r ?? null) as T;
		} catch (e) {
			this.say(reason(e));
		}
	}

	say(text: string, undo?: () => void) {
		this.message = { id: Date.now() + Math.random(), text, undo };
	}

	board = $derived((this.snap?.jobs ?? []).filter((j) => j.kind === 'board'));
	sessions = $derived((this.snap?.jobs ?? []).filter((j) => j.kind === 'create'));
	needsYou = $derived(
		this.board.filter((j) => j.column === 'needs_you' && j.cards.some(needsYou)).length + (this.snap?.requests.length ?? 0)
	);

	/** Everything waiting for you, in the order the Board shows it: requests, pictures to judge, then what stopped. */
	queue = $derived.by(() => {
		const cards = this.board.filter((j) => j.column === 'needs_you').flatMap((j) => j.cards.filter(needsYou));
		return [
			...(this.snap?.requests ?? []).map((r) => r.id),
			...cards.filter(canDecide).map((c) => c.id),
			...cards.filter((c) => !canDecide(c)).map((c) => c.id)
		];
	});

	request(id: string | null) {
		return this.snap?.requests.find((r) => r.id === id);
	}
	card(id: string | null): Card | undefined {
		if (id) for (const j of this.snap?.jobs ?? []) for (const c of j.cards) if (c.id === id) return c;
	}
	job(id: string): Job | undefined {
		return this.snap?.jobs.find((j) => j.id === id);
	}

	go(screen: Screen) {
		this.screen = screen;
		this.agent = '';
		this.open = null;
	}

	startJob(flow = '') {
		this.flow = flow;
		this.newJob = true;
	}

	menu(id: string) {
		if (id === 'new_picture') this.freshPicture();
		else if (id === 'new_job') {
			this.go('board');
			this.startJob();
		} else this.go(id as Screen);
	}

	/* Create */
	session = $derived(this.card(this.create.cardId));
	tries = $derived(this.session?.versions.filter((v) => v.kind === 'image') ?? []);
	viewed = $derived<Version | undefined>(
		this.tries.find((v) => v.id === this.create.viewing) ?? this.tries.at(-1)
	);
	/** The try a change starts from. After a failure that is the one the failed change started from. */
	base = $derived.by<Version | undefined>(() => {
		const v = this.viewed;
		if (!v || v.state === 'ready' || v.state === 'making') return v;
		return this.tries.find((x) => x.id === v.base && x.state === 'ready') ?? this.tries.findLast((x) => x.state === 'ready' && x.number < v.number);
	});
	/** Asked for in Create, but not sent: stopped at a limit, paused, or waiting for something. */
	waiting = $derived(
		this.session && !this.tries.some((v) => v.state === 'making') && (isHeld(this.session) || this.session.state === 'waiting')
			? this.session
			: undefined
	);
	/** Pictures Google gets with the prompt. The one being changed counts too. */
	sent = $derived(
		this.create.references.length + (this.create.mode === 'change' && this.base ? 1 : 0)
	);
	makeCost = $derived(this.snap ? price(this.snap.models, this.create.options, this.sent) : null);

	freshPicture() {
		this.go('create');
		const c = this.create;
		c.cardId = c.viewing = null;
		c.mode = 'new';
		c.prompt = c.change = '';
		c.references = [];
		if (this.snap) this.#defaults();
		this.focusPrompt();
	}

	openSession(job: Job) {
		const card = job.cards[0];
		if (!card) return;
		const c = this.create;
		this.go('create');
		c.cardId = card.id;
		c.viewing = card.current ?? card.versions.at(-1)?.id ?? null;
		c.mode = currentOf(card) ? 'change' : 'new';
		c.prompt = card.prompt;
		c.change = '';
		c.guardrails = [...card.guardrails];
		c.references = [...card.references];
		c.options = { ...card.options };
		this.focusPrompt();
	}

	async focusPrompt() {
		await tick();
		document.querySelector<HTMLTextAreaElement>('[data-prompt]')?.focus({ preventScroll: true });
	}

	async make() {
		const c = this.create;
		if (!this.snap?.key.has_key) {
			this.go('settings');
			this.page = 'Google';
			return;
		}
		const base = this.base?.state === 'ready' ? this.base.id : null;
		if (this.waiting || (c.mode === 'change' && this.viewed?.state === 'making')) return;
		const change = c.mode === 'change' && !!base;
		const text = (change ? c.change : c.prompt).trim();
		if (!text || c.sending) return this.focusPrompt();
		if (this.sent > 14) return this.say('Google takes 14 pictures at most, and the one you are changing counts. Remove a reference first.');
		c.sending = true;
		const request: MakeRequest = {
			card_id: c.cardId,
			mode: change ? 'change' : 'new',
			base_version: change ? base : null,
			text,
			guardrails: $state.snapshot(c.guardrails),
			references: c.references.map((r) => r.id),
			options: $state.snapshot(c.options)
		};
		const before = c.cardId;
		const card = await this.run<Card>('make_picture', { request });
		c.sending = false;
		if (!card || c.cardId !== before) return;
		c.cardId = card.id;
		c.viewing = null;
		c.change = '';
		c.mode = 'change';
	}

	/** Asks for the same thing once more, as a new try. */
	async anotherTry(card: Card, v: Version) {
		const request: MakeRequest = {
			card_id: card.id,
			mode: v.base ? 'change' : 'new',
			base_version: v.base,
			text: v.ask,
			guardrails: card.guardrails,
			references: card.references.map((r) => r.id),
			options: v.options
		};
		const made = await this.run<Card>('make_picture', { request });
		if (made && this.create.cardId === card.id) this.create.viewing = null;
		return !!made;
	}

	async addFiles(paths: string[]) {
		if (!paths.length) return;
		/* One at a time, so a file that is not a picture does not hold back the others. */
		const added: Reference[] = [];
		const failed: string[] = [];
		for (const path of paths) {
			if (added.length > 14) break;
			try {
				added.push(...(await call<Reference[]>('add_references', { paths: [path] })));
			} catch (e) {
				failed.push(reason(e));
			}
		}
		if (added.length) this.addReferences(added);
		if (failed.length) this.say(failed.length === 1 ? failed[0] : `${failed.length} files could not be opened as pictures. Use JPEG, PNG or WebP files.`);
	}

	addReferences(list: Reference[]) {
		const c = this.create;
		const fresh = list.filter((r, i) => ![...c.references, ...list.slice(0, i)].some((x) => x.id === r.id));
		const room = Math.max(0, 14 - this.sent);
		c.references = [...c.references, ...fresh.slice(0, room)];
		if (fresh.length > room) this.say('Google takes 14 pictures at most.');
		if (this.screen !== 'create' || this.open) this.go('create');
		this.focusPrompt();
	}

	/** Attaches this one to a new picture, or to the one being written. */
	async useAsReference(versionId: string) {
		const r = await this.run<Reference>('reference_from_version', { version_id: versionId });
		if (!r) return;
		if (this.create.cardId) this.freshPicture();
		this.message = null;
		this.addReferences([r]);
		if (!this.message) this.say('Added as a reference');
	}

	/** A picture from Create goes back to its prompt there. One on the board stays in its job, so it is changed in place. */
	editPrompt(card: Card) {
		const job = this.job(card.job_id);
		if (job?.kind === 'create') {
			this.openSession(job);
			this.create.mode = 'new';
			return;
		}
		this.editing = true;
		this.openCard(card.id);
	}

	/* Board */
	async answer(id: string, allow: boolean) {
		const done = (await this.run('answer_request', { request_id: id, allow })) !== undefined;
		if (done) this.say(allow ? 'Allowed' : 'Declined');
		return done;
	}

	openCard(id: string, around?: string[]) {
		this.around = around ?? [id];
		this.open = id;
	}

	async decide(ids: string[], decision: Decision, name: string) {
		const done = await this.run<Card[]>('decide', { card_ids: ids, decision, reason: null });
		if (!done) return false;
		const word = { approve: 'approved', reject: 'rejected', restore: 'restored' }[decision];
		if (decision === 'restore') this.say(`${name} ${word}`);
		else {
			this.#undo.push(ids);
			this.say(`${name} ${word}`, () => this.undo());
			setTimeout(() => (this.#undo = this.#undo.filter((x) => x !== ids)), 6000);
		}
		return true;
	}

	async undo() {
		const ids = this.#undo.pop();
		if (!ids) return;
		const back = await this.run<Card[]>('undo', { card_ids: ids });
		if (!back) return;
		if (this.open) this.open = ids[0];
		this.say('Undone', this.#undo.length ? () => this.undo() : undefined);
	}

	/** One at a time, each built on the one before, so two quick changes both count. */
	saveSettings(change: (s: Settings) => Partial<Settings>): Promise<void> {
		return (this.#saving = this.#saving.then(async () => {
			if (!this.snap) return;
			const c = change(this.snap.settings);
			await this.run('save_settings', { settings: { ...this.snap.settings, ...c } });
			this.applyTheme();
			if ((c.defaults || c.default_guardrails) && !this.create.cardId) this.#defaults();
		}));
	}
}

export const app = new App();

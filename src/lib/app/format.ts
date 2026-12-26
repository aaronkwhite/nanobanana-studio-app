import type { Actor, Card, ImageOptions, ModelInfo, Step, StepKind, Version } from '$lib/types/engine';

export const usd = (x: number) => (x > 0 && x < 0.005 ? 'under $0.01' : `$${x.toFixed(2)}`);
export const about = (x: number) => (x > 0 && x < 0.005 ? 'under $0.01' : `about ${usd(x)}`);
export const pics = (n: number) => `${n} picture${n === 1 ? '' : 's'}`;
export const jobsWord = (n: number) => `${n} job${n === 1 ? '' : 's'}`;
export const who = (a: Actor) => (a.kind === 'you' ? 'you' : a.name);

/** A name as it ends up on disk, the same as in rules.rs. */
export const fileName = (text: string) =>
	[...text.replace(/[/\\:*?"<>|\p{Cc}]/gu, ' ').split(/\s+/).filter(Boolean).join(' ').replace(/^[. ]+|[. ]+$/g, '')].slice(0, 80).join('').trim() || 'Picture';

export function clock(iso: string | null): string {
	if (!iso) return '';
	const d = new Date(iso);
	const t = d.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
	return d.toDateString() === new Date().toDateString()
		? t
		: `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })}, ${t}`;
}

/** Dollars as a person types them: 2.50, $1,000 or 2,50. Null when it is not an amount. */
export function amount(text: string): number | null {
	let t = text.replace(/[$\s]/g, '');
	if (/^[1-9]\d{0,2}(,\d{3})+(\.\d*)?$/.test(t)) t = t.replaceAll(',', '');
	else if (/^\d+,\d{1,2}$/.test(t)) t = t.replace(',', '.');
	return /^(\d+\.?\d*|\.\d+)$/.test(t) ? Number(t) : null;
}

/** `sent` counts the pictures sent along: references, and the one being changed. */
export function price(models: ModelInfo[], o: ImageOptions, sent = 0): number | null {
	const m = models.find((m) => m.id === o.model);
	const p = m?.prices.find((x) => x.size === o.size);
	return m && p ? p[o.when] + sent * m.reference[o.when] : null;
}

export const modelName = (models: ModelInfo[], id: string) =>
	models.find((m) => m.id === id)?.name ?? id;

export const currentOf = (c: Card): Version | undefined =>
	c.versions.find((v) => v.id === c.current) ?? c.versions.findLast((v) => v.state === 'ready');

/** A picture waiting for a yes or no. */
export const canDecide = (c: Card) => c.state === 'needs_you' && c.step === 'approve';
/** Work that stopped at a limit. Only a person can let it go on. */
export const isHeld = (c: Card) => c.state === 'needs_you' && c.step !== 'approve';

/** Stopped by a failure, so a person has to choose what happens next. */
export const isStuck = (c: Card) => c.state === 'failed' || c.state === 'unclear';
export const needsYou = (c: Card) => canDecide(c) || isHeld(c) || isStuck(c);

/** What the same words cost again. */
export const repeatCost = (models: ModelInfo[], c: Card, v: Version): number | null => {
	const one = price(models, v.options, c.references.length + (v.base ? 1 : 0));
	return one == null ? null : one + c.follow_cost;
};

export const STEPS: Record<StepKind, string> = {
	write_prompts: 'Write prompts',
	generate: 'Make picture',
	approve: 'Approve',
	upscale: 'Enlarge',
	export: 'Save to folder'
};
/** What a step costs for one picture. Null when nothing is paid for. Writing prompts is as in catalog.rs, shared by the pictures of one idea. */
export const stepCost = (models: ModelInfo[], s: Step): number | null =>
	s.kind === 'write_prompts'
		? (300 + 2560 * s.per_idea) / s.per_idea / 1e6
		: s.kind === 'generate'
			? price(models, s.options, s.references.length)
			: s.kind === 'upscale'
				? price(models, { model: models.find((m) => m.can_upscale)?.id ?? '', size: s.size, shape: '', when: s.when }, 1)
				: null;

export function day(iso: string): string {
	const d = new Date(iso);
	const back = new Date();
	if (d.toDateString() === back.toDateString()) return 'Today';
	back.setDate(back.getDate() - 1);
	if (d.toDateString() === back.toDateString()) return 'Yesterday';
	return d.toLocaleDateString([], { month: 'long', day: 'numeric' });
}

export const ratio = (shape: string) => {
	const [w, h] = shape.split(':').map(Number);
	return w && h ? w / h : 1;
};

export const code = (e: unknown) => (e && typeof e === 'object' && 'code' in e ? e.code : null);

/** Turns whatever a command threw into a sentence. */
export const reason = (e: unknown): string =>
	typeof e === 'string'
		? e
		: e && typeof e === 'object' && 'message' in e
			? String(e.message)
			: 'That did not work. Try again.';

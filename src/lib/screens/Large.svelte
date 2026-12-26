<script lang="ts">
	import { tick, untrack } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import X from 'lucide-svelte/icons/x';
	import Left from 'lucide-svelte/icons/chevron-left';
	import Right from 'lucide-svelte/icons/chevron-right';
	import Pencil from 'lucide-svelte/icons/pencil';
	import Again from 'lucide-svelte/icons/refresh-cw';
	import Type from 'lucide-svelte/icons/type';
	import Send from 'lucide-svelte/icons/send';
	import Note from 'lucide-svelte/icons/message-square';
	import ImagePlus from 'lucide-svelte/icons/image-plus';
	import Folder from 'lucide-svelte/icons/folder-open';
	import Hand from 'lucide-svelte/icons/hand';
	import { app } from '$lib/app/state.svelte';
	import { call, fileUrl } from '$lib/app/backend';
	import { canDecide, isHeld, isStuck, needsYou, about, clock, currentOf, price, ratio, repeatCost, usd } from '$lib/app/format';
	import { morph, ms } from '$lib/ui/motion';
	import { picture } from '$lib/ui/picture';
	import Seg from '$lib/ui/Seg.svelte';
	import Hex from '$lib/ui/Hex.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import Thread from './Thread.svelte';
	import PictureTools from './PictureTools.svelte';
	import type { Card, HistoryEvent, Request, Version, When } from '$lib/types/engine';

	const card = $derived(app.card(app.open));
	const job = $derived(card && app.job(card.job_id));
	const create = $derived(job?.kind === 'create');
	/** An agent that asks for something stands in the same row as the pictures. */
	const request = $derived(app.request(app.open));
	type Item = { id: string; name: string; card?: Card; request?: Request };
	const list = $derived(
		app.around.flatMap((id): Item[] => {
			const c = app.card(id);
			const r = app.request(id);
			return c ? [{ id, name: c.name, card: c }] : r ? [{ id, name: r.title, request: r }] : [];
		})
	);
	const at = $derived(list.findIndex((x) => x.id === app.open));
	const waits = (x: Item) => !!x.request || (!!x.card && needsYou(x.card));
	/** The next thing that waits for you, onwards first. */
	const following = () => list.slice(at + 1).find(waits) ?? list.slice(0, Math.max(0, at)).findLast(waits);
	const caption = ({ card: c }: Item) =>
		!c
			? 'Asking'
			: c.versions.some((x) => x.state === 'making')
				? 'Making'
				: canDecide(c)
					? 'Waiting'
					: isHeld(c) || isStuck(c)
						? 'Stopped'
						: { rejected: 'Rejected', cancelled: 'Cancelled', needs_agent: 'With agent', done: create ? 'Made' : 'Saved' }[c.state as string] ?? 'Approved';
	let picked = $state<string | null>(untrack(() => (app.card(app.open)?.id === app.create.cardId ? app.create.viewing : null)));
	const ready = $derived((card?.versions ?? []).filter((v) => v.state === 'ready'));
	const v = $derived<Version | undefined>(ready.find((x) => x.id === picked) ?? (card && currentOf(card)));
	/** Stopped at a limit or not sent yet. A new request would replace the one that waits. */
	const parked = $derived(!!card && (isHeld(card) || (create && card.state === 'waiting')));
	const before = $derived(v && ready.findLast((x) => x.number < v.number));
	const making = $derived(card?.versions.find((x) => x.state === 'making'));
	const agent = $derived(job?.started_by.kind === 'agent' ? job.started_by.name : '');
	const deciding = $derived(!!card && canDecide(card));

	let history = $state<HistoryEvent[]>([]);
	type Mode = 'change' | 'note' | 'prompt' | 'agent';
	let mode = $state<'' | Mode>('');
	const drafts = $state<Record<string, string>>({});
	let when = $state<When>('now');
	let zoom = $state(false);
	let details = $state(true);
	let comparing = $state(false);
	let loaded = $state('');
	/** A picture whose file would not open. */
	let broken = $state('');
	let sending = false;
	let dir = $state(0);
	let closing = false;
	let dialog = $state<HTMLElement>();
	let title = $state<HTMLElement>();
	const slot = $derived(`${mode}:${card?.id}`);
	/** A new picture, and what follows it before anyone is asked again. */
	const newCost = (c: Card, w: When, sent: number) => {
		const one = app.snap && price(app.snap.models, { ...c.options, when: w }, sent);
		return one == null ? null : one + c.follow_cost;
	};
	const changeCost = $derived(card ? newCost(card, when, 1 + card.references.length) : null);
	const promptCost = $derived(card ? newCost(card, card.options.when, card.references.length) : null);
	/** On its way, so nothing else can be asked of it. */
	const busy = $derived(!!making || (!create && (card?.state === 'working' || card?.state === 'waiting')));

	$effect(() => {
		const id = app.open;
		void app.snap;
		let left = false;
		if (id) call<Card>('get_card', { card_id: id }).then((c) => left || (history = c.history), () => {});
		return () => (left = true);
	});
	$effect(() => {
		title?.focus({ preventScroll: true });
	});
	$effect(() => {
		if (!app.editing) return;
		app.editing = false;
		untrack(() => start('prompt'));
	});
	$effect(() => {
		if (!app.open || !app.snap || card || request) return;
		app.open = null;
		tick().then(() => document.querySelector<HTMLElement>('[data-lane=needs_you], [data-prompt]')?.focus({ preventScroll: true }));
	});
	$effect(() => {
		if (app.open) dialog?.querySelector('.film [aria-current]')?.scrollIntoView?.({ block: 'nearest', inline: 'center' });
	});
	/** The try that "Another try" repeats. An enlarged picture stands for the one it was made from, when only one is possible. */
	const source = $derived.by(() => {
		if (v?.kind !== 'upscale') return v;
		const from = ready.filter((x) => x.kind === 'image' && x.number < v.number);
		return from.length === 1 ? from[0] : undefined;
	});
	const again = $derived(card && source && app.snap ? repeatCost(app.snap.models, card, source) : null);
	const bigger = $derived(job?.steps.find((x) => x.kind === 'upscale')?.size);

	const status = $derived(
		!card
			? ''
			: making
				? `Making try ${making.number}`
				: ({
						needs_you: 'Waiting for you',
						rejected: 'Rejected',
						cancelled: 'Cancelled',
						failed: 'Failed',
						unclear: 'No clear answer from Google',
						needs_agent: `With ${card.with_agent?.name ?? 'an agent'} since ${clock(card.with_agent?.since ?? null)}`,
						done: create ? 'Made' : 'Saved',
						working: 'In progress',
						waiting: 'Approved'
					}[card.state] ?? '')
	);

	function close() {
		if (closing || !app.open || !dialog) return;
		closing = true;
		const id = app.open;
		const own = create;
		if (own && v) app.create.viewing = v.id;
		const place = () =>
			document.querySelector<HTMLElement>(own ? '.shot img' : `[data-card="${id}"] img`);
		morph('picture', zoom ? null : dialog.querySelector<HTMLElement>('[data-large]'), place, () => {
			app.open = null;
			tick().then(() => (place()?.closest('button') ?? document.querySelector<HTMLElement>('[data-lane=needs_you]'))?.focus({ preventScroll: true }));
		});
	}
	/** Up to its full size, and at least twice as large as it fits. The point under the mouse stays where it is. */
	async function toggleZoom(e?: MouseEvent) {
		const area = dialog?.querySelector<HTMLElement>('.area');
		const img = area?.querySelector<HTMLElement>('[data-large]');
		if (!area || !img) return;
		const a = area.getBoundingClientRect();
		const was = img.getBoundingClientRect();
		const x = e?.clientX ?? a.left + a.width / 2;
		const y = e?.clientY ?? a.top + a.height / 2;
		zoom = !zoom;
		await tick();
		if (!zoom) return;
		const is = img.getBoundingClientRect();
		area.scrollLeft += is.left + ((x - was.left) / was.width) * is.width - x;
		area.scrollTop += is.top + ((y - was.top) / was.height) * is.height - y;
	}
	let pressed: EventTarget | null = null;
	let moved = false;
	/** Zoomed in, holding the picture moves it around. */
	function press(e: PointerEvent) {
		pressed = e.target;
		moved = false;
		const area = (e.target as HTMLElement).closest?.('.area');
		if (!zoom || e.button || !area || !(e.target as HTMLElement).matches('[data-large]')) return;
		const from = { x: e.clientX + area.scrollLeft, y: e.clientY + area.scrollTop };
		const stop = new AbortController();
		addEventListener('pointermove', (m) => {
			if (!moved && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 4) return;
			moved = true;
			area.scrollTo(from.x - m.clientX, from.y - m.clientY);
		}, { signal: stop.signal });
		for (const end of ['pointerup', 'pointercancel']) addEventListener(end, () => stop.abort(), { signal: stop.signal });
	}
	/** On the picture: zoom in or out. Beside it: close. The second half of a double click does nothing. */
	function click(e: MouseEvent) {
		const on = e.target as HTMLElement;
		if (on !== pressed || moved || e.detail > 1) return;
		if (on.matches('[data-large]')) toggleZoom(e);
		else if (!mode && on.matches('.area:not(.words), .do, .film, .gap')) close();
	}
	function move(by: number) {
		const next = list[at + by];
		if (next) show(next.id, by);
	}
	function show(id: string, by = 0) {
		dir = by;
		picked = null;
		mode = '';
		zoom = false;
		app.open = id;
		title?.focus({ preventScroll: true });
	}
	async function decide(yes: boolean) {
		/* A decision counts only for a picture that is on screen. */
		if (!card || !v || !deciding || closing) return;
		if (broken === v.id && yes) return app.say('This picture’s file could not be opened, so it was not approved.');
		if (loaded !== v.id && broken !== v.id) return;
		const id = card.id;
		const shown = v.id;
		const next = following();
		loaded = '';
		/* A yes is for the version on screen, which may be an older one. */
		if (yes && card.current !== shown) {
			const cost = card.next_cost;
			if (!(await app.run('select_version', { card_id: id, version_id: shown }))) return void (loaded = shown);
			/* An older try can have paid steps ahead of it again. The new price has to be seen first. */
			const now = app.card(id)?.next_cost;
			if (now !== cost) {
				loaded = shown;
				return app.say(`Approving this try ${now ? `costs ${about(now)}` : 'costs nothing more'}. Press Approve again if that is right.`);
			}
		}
		if (!(await app.decide([id], yes ? 'approve' : 'reject', card.name))) return void (loaded = shown);
		if (app.open !== id) return;
		if (next) show(next.id, 1);
		else close();
	}
	/** Sends a stopped picture on its way, or drops it, and goes to the next one that waits. */
	async function settle(how: 'go' | 'drop') {
		if (!card || closing) return;
		const id = card.id;
		const next = following();
		const done = how === 'go' ? await app.run('retry_cards', { card_ids: [id], prompt: null }) : await app.decide([id], 'reject', card.name);
		if (!done || app.open !== id) return;
		if (next) show(next.id, 1);
		else if (how === 'drop') close();
	}
	async function answer(allow: boolean) {
		if (!request || closing) return;
		const id = request.id;
		const next = following();
		if (next) show(next.id, 1);
		if (await app.answer(id, allow)) return;
		/* Back to it, unless it is gone or something else has been started meanwhile. */
		if (next && app.request(id) && app.open === next.id && !mode) show(id, -1);
	}
	async function repeat() {
		if (!card || !source || sending) return;
		const { id, name } = card;
		const own = create;
		sending = true;
		const done = await app.anotherTry(card, source);
		sending = false;
		if (!done) return;
		if (!own) app.say(`Making another try of ${name}`);
		else if (app.open === id) app.open = null;
	}
	async function send() {
		const text = drafts[slot]?.trim();
		if (!card || !text || sending || (mode === 'change' && !v)) return;
		const key = slot;
		sending = true;
		const done =
			mode === 'note' || mode === 'agent'
				? await app.run<Card>('add_note', { card_id: card.id, text, to_agent: mode === 'agent' })
				: mode === 'prompt'
				? await app.run<Card[]>('retry_cards', { card_ids: [card.id], prompt: text })
				: await app.run<Card>('make_picture', {
						request: {
							card_id: card.id,
							mode: 'change',
							base_version: v!.id,
							text,
							guardrails: card.guardrails,
							references: card.references.map((r) => r.id),
							options: { ...card.options, when }
						}
					});
		sending = false;
		if (!done) return;
		delete drafts[key];
		mode = '';
		if (key.startsWith('change') && create) {
			app.create.viewing = null;
			picked = null;
			app.open = null;
		} else app.say(key.startsWith('note') ? 'Note added' : key.startsWith('agent') ? `Sent back to ${agent}` : key.startsWith('prompt') ? 'Making it with the new prompt' : `Making a new try of ${card.name}`);
	}
	async function start(m: Mode) {
		mode = m;
		if (m === 'prompt' && card) drafts[slot] ??= card.prompt || card.idea;
		await tick();
		dialog!.querySelector<HTMLTextAreaElement>('.do textarea')?.focus();
	}
	const edit = () => card && (create ? app.editPrompt(card) : start('prompt'));

	function keys(e: KeyboardEvent) {
		if ((!card && !request) || closing || app.exporting || app.settings) return;
		const typing = (e.target as HTMLElement).matches('textarea, input, select');
		const k = e.key.toLowerCase();
		if (e.type === 'keyup') {
			if (k === 'v') comparing = false;
			return;
		}
		if (e.key === 'Escape') {
			if (mode) mode = '';
			else close();
			return;
		}
		if (e.key === 'Tab') {
			const all = [...dialog!.querySelectorAll<HTMLElement>('button:not(:disabled), textarea, select, summary')].filter((x) => x.getClientRects().length);
			const i = all.indexOf(document.activeElement as HTMLElement);
			e.preventDefault();
			all[e.shiftKey ? (i > 0 ? i : all.length) - 1 : (i + 1) % all.length]?.focus();
			return;
		}
		if (e.metaKey && k === 'enter' && mode) return void send();
		if (typing || e.metaKey || e.ctrlKey || e.altKey) return;
		const pan = zoom && { arrowright: [1, 0], arrowleft: [-1, 0], arrowdown: [0, 1], arrowup: [0, -1] }[k];
		if (pan) {
			e.preventDefault();
			dialog!.querySelector('.area')?.scrollBy(pan[0] * 120, pan[1] * 120);
		} else if (k === 'arrowright') move(1);
		else if (k === 'arrowleft') move(-1);
		else if (k === ' ' && document.activeElement === title) {
			e.preventDefault();
			close();
		} else if (app.snap?.settings.shortcuts && !e.repeat) {
			if (k === 'a') decide(true);
			else if (k === 'r') decide(false);
			else if (k === 'f') (e.preventDefault(), v && !making && !(create && parked) && start('change'));
			else if (k === 'n') (e.preventDefault(), card && start('note'));
			else if (k === 'z' && card) toggleZoom();
			else if (k === 'v') comparing = true;
		}
	}
</script>

<svelte:window onkeydown={keys} onkeyup={keys} />

{#snippet heading(name: string, state: string)}
	{@const where = list.length > 1 ? `, ${at + 1} of ${list.length}` : ''}
	<h1 class:sr={!details} tabindex="-1" bind:this={title} aria-label="{name}, {state}{where}">{name}</h1>
{/snippet}

{#if (card && job) || request}
	<div class="lb" class:wide={!details} role="dialog" aria-modal="true" aria-label={card?.name ?? request?.title} data-home="h1" bind:this={dialog} inert={!!app.exporting || app.settings}>
		<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (Z and Escape do the same) -->
		<div class="view" data-theme="dark" onpointerdown={press} onclick={click}>
			<div class="top" data-tauri-drag-region>
				<button class="b ic" aria-label="Close" title="Close" onclick={close}><X size={16} strokeWidth={1.75} /></button>
				<span class="sp" data-tauri-drag-region></span>
				{#if card && v}<PictureTools {card} {v} />{/if}
				{#if card}<button class="b" disabled={!v} onclick={() => toggleZoom()}>{zoom ? 'Fit' : 'Zoom in'}</button>{/if}
				<button class="b" onclick={() => (details = !details)}>{details ? 'Hide details' : 'Show details'}</button>
			</div>
			{#if request}
				<div class="area words">
					<div class="paper">
						{#if request.card_ids.some((id) => app.card(id))}
							<div class="about" class:many={request.card_ids.length > 3}>
								{#each request.card_ids.flatMap((id) => app.card(id) ?? []) as c (c.id)}<span><Thumb path={currentOf(c)?.thumb} alt={c.name} fit="contain" /></span>{/each}
							</div>
						{/if}
						<p class="copy">{request.text}</p>
					</div>
				</div>
			{:else if card}
				<div class="area frame" class:zoom>
					{#if v}
						{@const now = comparing && before ? before : v}
						{@const wide = now.width && now.height ? now.width / now.height : ratio(now.options.shape)}
						{#key now.id}
							<img
								data-large
								src={fileUrl(now.path)}
								style:--ratio={wide}
								style:--full="{now.width ?? 0}px"
								style:background-image={zoom ? undefined : `url("${fileUrl(now.thumb)}")`}
								alt={now.ask}
								onload={() => (loaded = now.id)}
								onerror={() => (broken = now.id)}
								use:picture={{ card, v: now, held: zoom }}
								in:fly={{ x: dir * 24, duration: dir ? ms(160) : 0, easing: cubicOut }}
							/>
						{/key}
						{#if broken === now.id}<span class="tag">This picture’s file could not be opened.</span>{/if}
						{#if comparing && before}<span class="tag">Try {before.number}, the one before</span>{/if}
					{:else}
						<p class="nothing">{card.error ?? card.say}</p>
					{/if}
					{#if making}<span class="tag" in:fade={{ duration: ms(200) }}><Hex size={16} />Making try {making.number}</span>{/if}
				</div>
				<div class="do" data-home="[data-change]">
					{#if mode}
						<div class="write glass float">
							<label class="field">
								<span>{{ prompt: 'Prompt', change: `What should change in try ${v?.number}?`, agent: `What should ${agent} do next?`, note: 'Note' }[mode]}</span>
								<textarea
									rows={mode === 'prompt' ? 5 : 2}
									placeholder={{ prompt: 'What should the picture show?', change: 'Make the tail longer', agent: 'Try this from a lower angle', note: 'Something to remember' }[mode]}
									bind:value={drafts[slot]}
								></textarea>
							</label>
							<div class="foot">
								{#if mode === 'change'}
									<Seg label="When" value={when} options={[['now', 'Now'], ['batch', 'Batch']]} pick={(x) => (when = x)} />
								{/if}
								<span class="m n">
									{#if mode === 'change'}{changeCost != null ? about(changeCost) : ''}
									{:else if mode === 'prompt'}Makes a new try here{card.options.when === 'batch' ? ', in a batch' : ''}{promptCost != null ? `, ${about(promptCost)}` : ''}.
									{:else if mode === 'agent'}{agent} sees it the next time it checks in.{/if}
								</span>
								<button class="b" onclick={() => (mode = '')}>Cancel</button>
								<button class="b p" disabled={!drafts[slot]?.trim()} onclick={send}>{mode === 'note' ? 'Add note' : mode === 'agent' ? 'Send back' : 'Make a new try'}</button>
							</div>
						</div>
					{:else}
						<div class="tools glass float" role="group" aria-label="Actions">
							<button class="b q" data-change disabled={!v || !!making || (create && parked)} title="Fix it (F)" onclick={() => start('change')}><Pencil size={16} strokeWidth={1.75} />Fix <kbd>F</kbd></button>
							<button class="b q" aria-label="Another try{source?.options.when === 'batch' ? ' in a batch' : ''}{again != null ? `, ${about(again)}` : ''}" title={again == null ? 'Choose one of the tries first' : `The same words once more${source?.options.when === 'batch' ? ', in a batch' : ''}`} disabled={again == null || busy || parked} onclick={(e) => e.detail < 2 && repeat()}><Again size={16} strokeWidth={1.75} /><span class="t2">Another try{source?.options.when === 'batch' ? ' in a batch' : ''}</span>{#if again != null}<span class="m n">{usd(again)}</span>{/if}</button>
							<button class="b q" aria-label="Back to the prompt" title="Back to the prompt" disabled={busy} onclick={edit}><Type size={16} strokeWidth={1.75} /><span class="t2">Back to the prompt</span></button>
							{#if agent}
								<button class="b q" aria-label="Back to {agent}" title="Back to {agent}" disabled={busy || parked || card.state === 'needs_agent'} onclick={() => start('agent')}><Send size={16} strokeWidth={1.75} /><span class="t2">Back to {agent}</span></button>
							{/if}
							<i></i>
							<button class="b q" aria-label="Note" title="Add a note (N)" onclick={() => start('note')}><Note size={16} strokeWidth={1.75} /><span class="t1">Note <kbd>N</kbd></span></button>
							<button class="b q" aria-label="Use as reference" title="Use as reference" disabled={!v} onclick={() => v && app.useAsReference(v.id)}><ImagePlus size={16} strokeWidth={1.75} /><span class="t1">Use as reference</span></button>
							<button class="b q ic" aria-label="Show in Finder" title="Show in Finder" disabled={!v} onclick={() => app.run('show_in_finder', { version_id: v!.id })}><Folder size={16} strokeWidth={1.75} /></button>
						</div>
					{/if}
				</div>
			{/if}
			{#if list.length > 1}
				<div class="film" role="group" aria-label="Pictures">
					{#each list as x (x.id)}
						<button aria-current={x.id === app.open ? 'true' : undefined} aria-label="Show {x.name}, {caption(x)}" title={x.name} onclick={() => show(x.id)}>
							<span class="pic">
								{#if x.request}<Hand size={18} strokeWidth={1.75} />{:else if x.card && currentOf(x.card)?.thumb}<Thumb path={currentOf(x.card)?.thumb} />{:else}<ImagePlus size={18} strokeWidth={1.75} />{/if}
							</span>
							<span class="small">{caption(x)}</span>
						</button>
					{/each}
				</div>
			{:else}<div class="gap"></div>{/if}
		</div>
		<aside>
			{#if request}
				{#if details}
					<div class="info">
						<div>
							{@render heading(request.title, 'asking')}
							<p class="m n">{request.agent} is asking. Open until {clock(request.expires_at)}.</p>
						</div>
					</div>
				{:else}{@render heading(request.title, 'asking')}{/if}
			{:else if card && job}
				{#if details}
					<div class="info">
						<div>
							{@render heading(card.name, status)}
							<p class="m">
								{#if !create && job.name !== card.name}{job.name}.{/if}
								{#if agent}Started by {agent}.{/if}
								{status}.
							</p>
						</div>
						<Thread {card} tries={card.versions} current={v} readyOnly pick={(x) => (picked = x.id)} />
						{#if v && card.current !== v.id && !create}
							<button class="b sm use" onclick={() => app.run('select_version', { card_id: card.id, version_id: v.id })}>Use try {v.number}</button>
						{/if}
						{#if history.length}
							<details class="hist">
								<summary>History</summary>
								{#each history as h (h.at + h.text)}
									<p>
										<span>{h.text}{h.by.kind === 'agent' ? `, asked by ${h.by.name}` : ''}, {clock(h.at)}</span>
										{#if h.cost != null}<span class="m n cost">{usd(h.cost)}</span>{/if}
									</p>
								{/each}
								{#if v?.width}<p class="m n">Try {v.number} is {v.width} by {v.height} pixels.</p>{/if}
							</details>
						{/if}
					</div>
				{:else}{@render heading(card.name, status)}{/if}
			{/if}
			<div class="end" class:bare={list.length < 2 && (create || (card && !needsYou(card) && !['rejected', 'cancelled', 'needs_agent'].includes(card.state)))}>
				{#if list.length > 1}
					<div class="line">
						<span class="m n">{at + 1} of {list.length}</span>
						<span class="pair">
							<button class="b ic" aria-label="Previous" disabled={at <= 0} onclick={() => move(-1)}><Left size={16} strokeWidth={1.75} /></button>
							<button class="b ic" aria-label="Next" disabled={at >= list.length - 1} onclick={() => move(1)}><Right size={16} strokeWidth={1.75} /></button>
						</span>
					</div>
				{/if}
				{#if request}
					{#if request.max_cost}<p class="n">Allowing it can cost up to {usd(request.max_cost)}.</p>{/if}
					<div class="two">
						<button class="b lg" onclick={(e) => e.detail < 2 && answer(false)}>Decline</button>
						<button class="b lg p" onclick={(e) => e.detail < 2 && answer(true)}>Allow once</button>
					</div>
				{:else if card}
					{#if deciding}
						<p class="n">{card.next_cost ? `Approving enlarges ${v ? `try ${v.number}` : 'it'}${bigger ? ` to ${bigger}` : ''}, ${about(card.next_cost)}.` : 'Approving keeps it.'}</p>
						<div class="two">
							<button class="b lg" onclick={(e) => e.detail < 2 && decide(false)}>Reject <kbd>R</kbd></button>
							<button class="b lg p" onclick={(e) => e.detail < 2 && decide(true)}>Approve <kbd>A</kbd></button>
						</div>
					{:else if isHeld(card)}
						<p>{card.error}</p>
						<button class="b lg p" onclick={(e) => e.detail < 2 && settle('go')}>Go ahead{card.next_cost ? `, ${about(card.next_cost)}` : ''}</button>
					{:else if card.state === 'rejected' || card.state === 'cancelled'}
						<button class="b lg" onclick={() => app.decide([card.id], 'restore', card.name)}>{card.state === 'rejected' ? 'Restore' : 'Resume'}</button>
					{:else if card.state === 'needs_agent'}
						<button class="b lg" onclick={() => app.run('take_back', { card_id: card.id })}>Take it back</button>
					{:else if isStuck(card)}
						<p class="bad">{card.error}</p>
						{#if card.state === 'unclear' && card.say !== card.error}<p>{card.say}</p>{/if}
						<div class:two={!create}>
							{#if !create}<button class="b lg" onclick={(e) => e.detail < 2 && settle('drop')}>Drop it</button>{/if}
							{#if card.next_cost != null}
								<button class="b lg" onclick={(e) => e.detail < 2 && settle('go')}>Try again<span class="n">{usd(card.next_cost)}</span></button>
							{:else}
								<button class="b lg" onclick={edit}>Edit prompt</button>
							{/if}
						</div>
					{/if}
				{/if}
			</div>
		</aside>
	</div>
{/if}

<style>
	.lb {
		position: fixed;
		inset: 0;
		z-index: 40;
		display: grid;
		grid-template-columns: minmax(0, 1fr) 340px;
		background: var(--bg);
	}
	.view {
		--ring: #fff;
		min-width: 0;
		min-height: 0;
		background: var(--stage);
		color: var(--text);
		color-scheme: dark;
		container-type: inline-size;
		display: flex;
		flex-direction: column;
	}
	.top {
		height: 52px;
		flex: none;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 0 14px 0 88px;
	}
	.sp {
		flex: 1;
		height: 100%;
	}
	.top .b {
		background: rgb(255 255 255 / 0.1);
		border-color: rgb(255 255 255 / 0.16);
	}
	.top .b:hover {
		background: rgb(255 255 255 / 0.18);
	}
	.area {
		flex: 1;
		min-height: 0;
		position: relative;
		margin: 0 20px;
		overflow: hidden;
		display: grid;
		place-items: center;
	}
	.area img {
		--fit: min(100cqw, 100cqh * var(--ratio));
		position: absolute;
		inset: 0;
		margin: auto;
		width: var(--fit);
		aspect-ratio: var(--ratio);
		object-fit: contain;
		background: center/contain no-repeat;
		cursor: zoom-in;
	}
	.frame {
		container-type: size;
	}
	.area.zoom {
		overflow: auto;
		grid-template: minmax(100%, max-content) / minmax(100%, max-content);
	}
	.area.zoom img {
		position: static;
		width: max(var(--full), 2 * var(--fit));
		max-width: none;
		cursor: zoom-out;
	}
	.area.zoom img:active {
		cursor: grabbing;
	}
	.tag {
		position: absolute;
		bottom: 14px;
		display: flex;
		gap: 8px;
		align-items: center;
		padding: 7px 12px;
		border-radius: 9px;
		background: var(--note);
		-webkit-backdrop-filter: blur(20px);
		backdrop-filter: blur(20px);
		box-shadow: 0 0 0 1px rgb(255 255 255 / 0.16);
	}
	.nothing {
		max-width: 420px;
		padding: 20px;
		text-align: center;
	}
	.words {
		overflow: auto;
		padding: 20px 0;
	}
	.paper {
		width: min(560px, 100%);
		display: grid;
		gap: 20px;
		font-size: 15px;
		line-height: 24px;
	}
	.paper p {
		white-space: pre-line;
		overflow-wrap: anywhere;
	}
	.about {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
		gap: 8px;
	}
	.about span {
		min-width: 0;
		height: 260px;
	}
	.about.many span {
		height: 96px;
	}
	.do {
		flex: none;
		display: grid;
		justify-items: center;
		padding: 14px 20px 6px;
	}
	.tools {
		display: flex;
		align-items: center;
		gap: 2px;
		padding: 6px;
	}
	.tools .b {
		padding: 0 10px;
	}
	.tools .b:disabled {
		background: none;
	}
	.tools i {
		width: 1px;
		height: 20px;
		margin: 0 4px;
		background: var(--glass-edge);
	}
	.write {
		width: min(680px, 100%);
		display: grid;
		gap: 10px;
		padding: 14px;
	}
	.foot {
		display: flex;
		align-items: center;
		gap: 8px;
	}
	.foot > .m {
		flex: 1;
		min-width: 0;
	}
	.gap {
		height: 14px;
	}
	.film {
		flex: none;
		display: flex;
		gap: 8px;
		padding: 10px 20px 12px;
		overflow-x: auto;
	}
	.film::before,
	.film::after {
		content: '';
		margin: auto;
	}
	.film button {
		width: 88px;
		padding: 3px;
		border: 0;
		border-radius: 9px;
		background: none;
		flex: none;
		display: grid;
		gap: 3px;
		text-align: center;
		color: var(--muted);
	}
	.film .pic {
		height: 50px;
		border-radius: 6px;
		overflow: hidden;
		display: grid;
		place-items: center;
		background: #2c2c2c;
	}
	.film button[aria-current] {
		color: var(--text);
	}
	.film button[aria-current] .pic {
		box-shadow: 0 0 0 2px #fff;
	}
	@container (max-width: 1000px) {
		.t1 {
			display: none;
		}
	}
	@container (max-width: 780px) {
		.t2 {
			display: none;
		}
	}
	aside {
		min-width: 0;
		min-height: 0;
		border-left: 1px solid var(--line);
		display: flex;
		flex-direction: column;
	}
	.info {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 18px 20px;
		display: grid;
		gap: 18px;
		align-content: start;
	}
	.info > div {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.use {
		justify-self: start;
	}
	.hist summary {
		color: var(--muted);
	}
	.hist p {
		display: flex;
		justify-content: space-between;
		gap: 12px;
		padding-top: 4px;
	}
	.end {
		flex: none;
		border-top: 1px solid var(--line);
		padding: 14px 20px 18px;
		display: grid;
		gap: 10px;
	}
	.pair {
		display: flex;
		gap: 6px;
	}
	.end.bare {
		display: none;
	}
	.end .b {
		width: 100%;
	}
	.end .b.ic {
		width: 32px;
	}
	.wide {
		grid-template: minmax(0, 1fr) auto / minmax(0, 1fr);
	}
	.wide aside {
		border: 0;
	}
	.wide .end {
		display: flex;
		align-items: center;
		justify-content: flex-end;
		gap: 14px;
		padding: 10px 20px;
	}
	.wide .end > .line:first-child {
		margin-right: auto;
	}
	.wide .end .b.lg {
		width: auto;
		min-width: 120px;
	}
	@media (max-width: 1100px) {
		.lb:not(.wide) {
			grid-template-columns: minmax(0, 1fr) 300px;
		}
	}
	.cost {
		white-space: nowrap;
		flex: none;
	}
</style>

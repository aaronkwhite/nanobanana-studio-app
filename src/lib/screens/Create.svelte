<script lang="ts">
	import { untrack } from 'svelte';
	import { fade } from 'svelte/transition';
	import Expand from 'lucide-svelte/icons/maximize-2';
	import Right from 'lucide-svelte/icons/panel-right-close';
	import ImagePlus from 'lucide-svelte/icons/image-plus';
	import Alert from 'lucide-svelte/icons/triangle-alert';
	import { app } from '$lib/app/state.svelte';
	import { fileUrl } from '$lib/app/backend';
	import { about, clock, currentOf, isHeld, ratio, usd } from '$lib/app/format';
	import { ms, morph } from '$lib/ui/motion';
	import { picture } from '$lib/ui/picture';
	import Hex from '$lib/ui/Hex.svelte';
	import Mark from '$lib/ui/Mark.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import PictureList from './PictureList.svelte';
	import Thread from './Thread.svelte';
	import PictureTools from './PictureTools.svelte';
	import PromptBox from './PromptBox.svelte';
	import KeyForm from './KeyForm.svelte';
	import type { Version } from '$lib/types/engine';

	const v = $derived(app.viewed);
	/** What stands behind a try that is still being made. */
	const behind = $derived(
		v && v.state !== 'ready'
			? (app.tries.find((x) => x.id === v.base && x.state === 'ready') ?? app.tries.findLast((x) => x.state === 'ready' && x.number < v.number))
			: undefined
	);
	const shown = $derived(v?.state === 'ready' ? v : behind);
	const batch = $derived(app.snap?.batches.find((b) => b.id === v?.batch_id));
	/** Names show while nothing is open. With a picture open it gets the room. */
	const listOpen = $derived(app.list ?? !app.session);
	const light = $derived(shown ?? (app.session ? undefined : currentOf(app.sessions.find((j) => j.cards[0] && currentOf(j.cards[0])?.thumb)?.cards[0] ?? ({ versions: [] } as never))));
	const spent = $derived(app.tries.reduce((a, x) => a + x.cost, 0));
	/** One for each picture, so a note never ends up on another one. */
	const notes = $state<Record<string, string>>({});
	/** How much room the prompt takes, so the picture stays clear of it. */
	let dock = $state(138);
	const waiting = $derived(app.waiting);
	const others = $derived(
		app.board
			.flatMap((j) => j.cards)
			.map((c) => ({ c, v: currentOf(c) }))
			.filter((x) => x.v?.thumb)
			.slice(0, 6)
	);
	let comparing = $state(false);
	const before = $derived(v ? app.tries.findLast((x) => x.state === 'ready' && x.number < v.number) : undefined);

	const pick = (x: Version) => {
		app.create.viewing = x.id;
		if (app.create.mode === 'new' && x.state === 'ready') app.create.mode = 'change';
	};
	/** The picture grows or shrinks into the room it gets. */
	const make = (change: () => void) => {
		const img = () => document.querySelector<HTMLElement>('.shot img');
		morph('picture', img(), img, change);
	};
	async function addNote(e: SubmitEvent) {
		e.preventDefault();
		const id = app.session?.id;
		const text = id && notes[id]?.trim();
		if (!text) return;
		notes[id] = '';
		if (!(await app.run('add_note', { card_id: id, text, to_agent: false }))) notes[id] ||= text;
	}
	const enlarge = () => {
		const img = document.querySelector<HTMLElement>('.shot img');
		morph('picture', img, () => document.querySelector<HTMLElement>('[data-large]'), () =>
			app.openCard(app.session!.id)
		);
	};
	/** Sends exactly what was asked before. The engine knows the picture and settings it was for. */
	async function again() {
		const ask = v?.ask;
		if (!(await app.run('retry_cards', { card_ids: [app.session!.id], prompt: null }))) return;
		app.create.viewing = null;
		if (app.create.change === ask) app.create.change = '';
	}
	/** Puts what failed back in the box, as what it was: a change to a try, or a whole prompt. */
	function putBack() {
		if (v!.base && behind) {
			app.create.mode = 'change';
			app.create.change = v!.ask;
		} else {
			app.create.mode = 'new';
			app.create.prompt = v!.ask;
		}
	}
	function edit() {
		putBack();
		app.focusPrompt();
	}
	const failed = $derived(!app.create.sending && (v?.state === 'failed' || v?.state === 'unclear') ? v.id : '');
	$effect(() => {
		if (failed) untrack(() => app.create.change.trim() || putBack());
	});
	function key(e: KeyboardEvent) {
		if ((e.target as HTMLElement).matches('textarea, input') || e.metaKey || e.ctrlKey || app.open || app.exporting || app.settings) return;
		if (e.key.toLowerCase() === 'v' && (app.snap?.settings.shortcuts || e.type === 'keyup')) comparing = e.type === 'keydown';
		if (e.type !== 'keydown') return;
		const at = app.tries.findIndex((x) => x.id === v?.id);
		const step = { ArrowUp: -1, ArrowLeft: -1, ArrowDown: 1, ArrowRight: 1 }[e.key];
		if (step && app.tries[at + step] && !(e.target as HTMLElement).closest('.pop')) pick(app.tries[at + step]);
	}
</script>

<svelte:window onkeydown={key} onkeyup={key} />

<p class="sr" role="status">{v?.state === 'making' ? `Making try ${v.number}` : v?.state === 'ready' ? `Try ${v.number} is ready` : ''}</p>
<div class="room" class:list={listOpen} class:thread={app.session && app.thread} class:tucked={app.session && !app.thread} class:solo={!app.sessions.length}>
	{#key light?.id}
		{#if light}
			<div class="air" style:background-image="url('{fileUrl(light.thumb)}')" transition:fade={{ duration: ms(500) }}></div>
		{/if}
	{/key}
	{#if app.sessions.length}<PictureList open={listOpen} toggle={() => make(() => (app.list = !listOpen))} />{/if}
	{#if !app.session}
		<div class="blank">
			<div class="mid">
				<div class="hello">
					<Mark size={56} />
					<h1>{app.snap?.key.has_key ? 'What do you want to make?' : 'Welcome to Nana Studio'}</h1>
					{#if !app.snap?.key.has_key}
						<p class="m">
							Make pictures with Google’s Nano Banana, one at a time or in big batches. Your agents can start jobs too,
							and you decide what gets kept.
						</p>
					{/if}
				</div>
				{#if app.snap?.key.has_key}<PromptBox up={false} />{:else}<KeyForm />{/if}
				{#if others.length && app.snap?.key.has_key}
					<section>
						<h2>Use one from the Board as a reference</h2>
						<div class="shelf">
							{#each others as { c, v } (c.id)}
								<button aria-label="Use {c.name} as a reference" title={c.name} onclick={() => app.useAsReference(v!.id)}><Thumb path={v!.thumb} /></button>
							{/each}
						</div>
					</section>
				{/if}
			</div>
		</div>
	{:else}
		<div class="stage" style:--d="{dock || 138}px">
			{#if shown}
				{@const now = comparing && before ? before : shown}
				{@const wide = shown.width && shown.height ? shown.width / shown.height : ratio(shown.options.shape)}
				<button
					class="shot"
					style:--ratio={wide}
					class:busy={v?.state !== 'ready'}
					disabled={v?.state !== 'ready'}
					aria-label="Open try {shown.number} large"
					onclick={enlarge}
					use:picture={{ card: app.session, v: shown }}
				>
					{#key now.id}
						<img src={fileUrl(now.path)} alt={now.ask} in:fade={{ duration: comparing ? 0 : ms(400) }} />
					{/key}
				</button>
				<div class="over" style:--ratio={wide}>
					<div class="tools glass float" role="group" aria-label="This picture"><PictureTools card={app.session} v={shown} off={!!app.open} button="b q sm" /></div>
				</div>
			{:else}
				{@const shape = ratio((v ?? app.session).options.shape)}
				<div class="frame" style:aspect-ratio={shape} style:--ratio={shape}></div>
			{/if}
			{#if waiting}
				<div class="say wide glass float" role="status" in:fade={{ duration: ms(200) }}>
					<div>
						<p class="b6">{isHeld(waiting) ? 'Waiting for you' : 'Not sent yet'}</p>
						<p>{waiting.error ?? waiting.say}</p>
						{#if isHeld(waiting)}
							<div class="acts">
								<button class="b sm p" onclick={(e) => e.detail < 2 && again()}>Go ahead{waiting.next_cost ? `, ${about(waiting.next_cost)}` : ''}</button>
							</div>
						{/if}
					</div>
				</div>
			{:else if v?.state === 'making'}
				<div class="say strong glass float" in:fade={{ duration: ms(200) }}>
					<Hex size={22} />
					<div>
						<p class="b6">Making try {v.number}</p>
						{#if v.ask !== app.session.prompt}<p class="ask">{v.ask}</p>{/if}
						<p class="m n">
							{#if batch?.sent_at}Batch sent {clock(batch.sent_at)}. Next check {clock(batch.next_check)}.
							{:else if v.batch_id}Going out as a batch, half price{:else}Since {clock(v.created_at)}{/if}
						</p>
					</div>
				</div>
			{:else if v?.state === 'failed' || v?.state === 'unclear'}
				<div class="say wide glass float" role="alert">
					<Alert size={18} strokeWidth={1.75} class="bad" />
					<div>
						<p class="b6">{v.state === 'failed' ? 'This one failed' : 'No clear answer from Google'}</p>
						<p>{v.error ?? 'The connection dropped before Google answered. This may have been charged.'}</p>
						<div class="acts">
							<button class="b sm" onclick={edit}>Edit it</button>
							{#if v === app.tries.at(-1) && app.session.next_cost != null}
								<button class="b sm" onclick={(e) => e.detail < 2 && again()}>Try again, {about(app.session.next_cost)}</button>
							{/if}
						</div>
					</div>
				</div>
			{/if}
			{#if comparing && before}<span class="was glass float">Try {before.number}, the one before</span>{/if}
		</div>
		{#if app.thread}
			<aside class="side glass float" aria-label="Prompt and tries">
				<header>
					<h1 title={app.session.name}>{app.session.name}</h1>
					{#if v?.state === 'ready'}
						<button class="b sm ic q" aria-label="Use as reference" title="Use as reference" onclick={() => app.useAsReference(v.id)}><ImagePlus size={16} strokeWidth={1.75} /></button>
						<button class="b sm ic q" aria-label="Open large" title="Open large" onclick={enlarge}><Expand size={16} strokeWidth={1.75} /></button>
					{/if}
					<button class="b sm ic q" aria-label="Hide the tries" title="Hide the tries" onclick={() => make(() => (app.thread = false))}><Right size={16} strokeWidth={1.75} /></button>
				</header>
				<div class="scroll"><Thread card={app.session} tries={app.tries} current={v} {pick} /></div>
				<form onsubmit={addNote}>
					<input type="text" aria-label="Add a note" placeholder="Add a note" bind:value={notes[app.session.id]} />
					{#if app.tries.length}<span class="m n">{app.tries.length} {app.tries.length === 1 ? 'try' : 'tries'}, {usd(spent)}</span>{/if}
				</form>
			</aside>
		{:else}
			<h1 class="sr">{app.session.name}</h1>
			<button class="b glass float back" onclick={() => make(() => (app.thread = true))}>{app.tries.length > 1 ? `${app.tries.length} tries` : 'Prompt'}</button>
		{/if}
		<div class="dock" bind:clientHeight={dock}><PromptBox /></div>
	{/if}
</div>

<style>
	.blank {
		position: absolute;
		inset: 0 0 0 calc(var(--l) + 12px);
		overflow: auto;
		display: grid;
		padding: 32px 24px;
	}
	.mid {
		margin: auto;
		width: 100%;
		max-width: 820px;
		display: grid;
		gap: 26px;
	}
	.hello {
		display: grid;
		justify-items: center;
		gap: 14px;
		text-align: center;
	}
	.hello h1 {
		font-size: 28px;
		line-height: 34px;
		letter-spacing: -0.02em;
	}
	.hello p {
		max-width: 460px;
		text-wrap: balance;
		font-size: 15px;
		line-height: 22px;
	}
	section {
		display: grid;
		gap: 10px;
	}
	.shelf {
		display: grid;
		grid-template-columns: repeat(6, 1fr);
		gap: 8px;
	}
	.shelf button {
		padding: 0;
		border: 0;
		border-radius: 8px;
		overflow: hidden;
		aspect-ratio: 16/10;
		background: var(--stage);
	}
	.room {
		/* What the panels take from each side */
		--l: 80px;
		--r: 0px;
		position: relative;
		flex: 1;
		min-height: 0;
		isolation: isolate;
	}
	/* The canvas and the picture's colors go on behind the top bar. The window clips them. */
	.room::before,
	.room::after {
		content: '';
		position: absolute;
		inset: -120px 0 0;
		background: var(--canvas);
		z-index: -1;
		pointer-events: none;
	}
	/* Holds back a very bright picture evenly, so the text in the top bar stays readable */
	.room::after {
		background: var(--cap);
		mix-blend-mode: darken;
	}
	.room.list {
		--l: 260px;
	}
	.room.solo {
		--l: -12px;
	}
	.room.thread {
		--r: 320px;
	}
	.air {
		position: absolute;
		inset: -220px -80px -80px;
		background-size: cover;
		background-position: center;
		filter: blur(70px) saturate(1.25);
		opacity: var(--ambient);
		z-index: -1;
	}
	.stage {
		position: absolute;
		inset: 12px calc(var(--r) + 12px) calc(var(--d) + 24px) calc(var(--l) + 12px);
		display: grid;
		place-items: center;
		container-type: size;
	}
	/* Leaves the corner to the button that brings the tries back */
	.tucked .stage {
		top: 56px;
	}
	.side {
		position: absolute;
		right: 12px;
		top: 12px;
		width: 308px;
		max-height: calc(100% - 24px);
		z-index: 3;
		display: flex;
		flex-direction: column;
	}
	.side header {
		flex: none;
		display: flex;
		align-items: center;
		padding: 10px 8px 6px 16px;
	}
	.side h1 {
		flex: 1;
		min-width: 0;
		font-size: 13px;
		line-height: 18px;
		letter-spacing: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.scroll {
		min-height: 0;
		overflow: auto;
		padding: 4px 16px 10px;
		display: grid;
		gap: 16px;
	}
	.side form {
		flex: none;
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 10px 14px;
		border-top: 1px solid var(--glass-edge);
	}
	.side form input {
		flex: 1;
		min-width: 0;
		height: 30px;
		padding: 0 9px;
	}
	.side form span {
		white-space: nowrap;
	}
	.back {
		position: absolute;
		right: 12px;
		top: 12px;
		z-index: 3;
		border: 0;
		border-radius: 10px;
	}
	.shot {
		border: 0;
		padding: 0;
		background: none;
		display: grid;
		grid-template: minmax(0, 1fr) / minmax(0, 1fr);
		cursor: zoom-in;
	}
	.shot img {
		grid-area: 1/1;
		width: 100%;
		height: 100%;
		min-height: 0;
		object-fit: contain;
		filter: drop-shadow(0 10px 30px rgb(0 0 0 / 0.22));
		transition:
			filter 400ms var(--ease-out),
			opacity 400ms var(--ease-out);
	}
	/* As large as the picture itself, so nothing beside it opens it and its buttons sit in its corner */
	.shot,
	.over {
		position: absolute;
		inset: 0;
		margin: auto;
		width: min(100cqw, 100cqh * var(--ratio));
		height: min(100cqh, 100cqw / var(--ratio));
	}
	/* The buttons still fit on a tall picture in a small window */
	.over {
		min-width: min(300px, 100cqw);
		pointer-events: none;
	}
	.tools {
		position: absolute;
		top: 12px;
		right: 12px;
		display: flex;
		gap: 2px;
		padding: 4px;
		border-radius: 11px;
		background: var(--glass-strong);
		pointer-events: auto;
	}
	.shot.busy {
		cursor: default;
	}
	.shot.busy img {
		filter: blur(22px);
		opacity: 0.55;
	}
	.frame {
		background: var(--glass-hover);
		border-radius: 10px;
		box-shadow: 0 0 0 1px var(--glass-edge);
		width: min(100%, calc(100cqh * var(--ratio)));
		max-height: 100%;
	}
	.say {
		position: absolute;
		display: flex;
		gap: 12px;
		align-items: center;
		padding: 12px 18px 12px 14px;
	}
	.say.strong,
	.say.wide {
		background: var(--glass-strong);
	}
	.say.wide {
		align-items: flex-start;
		max-width: 420px;
		padding: 16px 18px;
	}
	.say :global(.bad) {
		color: var(--bad);
		margin-top: 1px;
	}
	.b6 {
		font-weight: 600;
	}
	.ask {
		max-width: 320px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.acts {
		display: flex;
		gap: 6px;
		padding-top: 12px;
	}
	.was {
		position: absolute;
		top: 12px;
		padding: 6px 12px;
		border-radius: 9px;
	}
	.dock {
		position: absolute;
		inset: auto calc(var(--r) + 12px) 12px calc(var(--l) + 12px);
		z-index: 4;
	}
	@media (max-width: 1100px) {
		.room.thread {
			--r: 260px;
		}
		.side {
			width: 248px;
		}
	}
</style>

<script lang="ts">
	import { flip } from 'svelte/animate';
	import { cubicOut } from 'svelte/easing';
	import Plus from 'lucide-svelte/icons/plus';
	import { app } from '$lib/app/state.svelte';
	import { about, canDecide, clock, currentOf, needsYou, pics, usd } from '$lib/app/format';
	import { arrive, leave, ms } from '$lib/ui/motion';
	import Pop from '$lib/ui/Pop.svelte';
	import Hex from '$lib/ui/Hex.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import JobCard from './JobCard.svelte';
	import type { Card, Column, Job } from '$lib/types/engine';

	const LANES: [Column, string][] = [
		['todo', 'To do'],
		['making', 'Making'],
		['needs_you', 'Needs you'],
		['enlarging', 'Enlarging'],
		['done', 'Done']
	];
	const paused = $derived(!!app.snap?.settings.paused);
	const LINES: Record<Column, string> = {
		todo: 'Jobs that have not started wait here.',
		making: 'Nano Banana works through them here.',
		needs_you: 'You say yes or no to each picture here. An agent that needs permission asks here too.',
		enlarging: 'Pictures you approve are made bigger here.',
		done: 'Finished pictures are saved in your picture folder and listed here.'
	};
	const from = (j: Job, who: string) => !who || (who === 'you' ? j.started_by.kind === 'you' : j.started_by.kind === 'agent' && j.started_by.name === who);
	const jobs = $derived(app.board.filter((j) => from(j, app.agent)));
	const requests = $derived((app.snap?.requests ?? []).filter((r) => !app.agent || r.agent === app.agent));
	const people = $derived.by(() => {
		const names = new Set([
			...(app.snap?.agents ?? []).filter((a) => a.connected).map((a) => a.name),
			...app.board.flatMap((j) => (j.started_by.kind === 'agent' ? [j.started_by.name] : [])),
			...(app.snap?.requests ?? []).map((r) => r.agent)
		]);
		return ['you', ...names].map((id) => {
			const own = app.board.filter((j) => from(j, id));
			const running = own.filter((j) => j.column === 'making' || j.column === 'enlarging').length;
			const waiting = own.filter((j) => j.column === 'needs_you' && j.cards.some(needsYou)).length + (app.snap?.requests ?? []).filter((r) => r.agent === id).length;
			return { id, name: id === 'you' ? 'You' : id, running, say: [running ? `${running} running` : '', waiting ? `${waiting} waiting` : ''].filter(Boolean).join(', ') };
		});
	});
	const batches = $derived((app.snap?.batches ?? []).filter((b) => ['sending', 'at_google', 'saving', 'unclear'].includes(b.state)));
	const next = $derived(batches.map((b) => b.next_check).filter(Boolean).sort()[0]);

	/* What waits for you comes in three kinds. */
	const needs = $derived(jobs.filter((j) => j.column === 'needs_you'));
	const judge = $derived(needs.filter((j) => j.cards.some(canDecide)));
	const stopped = $derived(needs.filter((j) => !j.cards.some(canDecide) && j.cards.some(needsYou)));
	/** Here only because an agent asked about them. */
	const subject = $derived(needs.filter((j) => !j.cards.some(needsYou)));
	const kinds = $derived(
		(
			[
				['ask', 'Asking', requests.length],
				['judge', 'To judge', judge.length],
				['stop', 'Stopped', stopped.length]
			] as const
		).filter((k) => k[2])
	);
	let only = $state('');
	const kind = $derived(kinds.length > 1 && kinds.some((k) => k[0] === only) ? only : '');
	const each = $derived.by(() => {
		const costs = new Set(judge.flatMap((j) => j.cards.filter(canDecide).map((c) => c.next_cost ?? 0)));
		const [one] = costs;
		return costs.size === 1 && one ? `Approving enlarges, ${about(one)} each` : '';
	});
	const queue = $derived(
		app.agent ? app.queue.filter((id) => requests.some((r) => r.id === id) || jobs.some((j) => j.cards.some((c) => c.id === id))) : app.queue
	);
	/** A new choice starts at the top of every lane. */
	let cols = $state<HTMLElement>();
	$effect(() => {
		void [app.agent, kind];
		cols?.querySelectorAll('.in').forEach((x) => (x.scrollTop = 0));
	});
	/** The request whose whole text is showing. */
	let whole = $state('');
	const long = (t: string) => t.length > 130 || t.trim().includes('\n');

	/* A new card may slide under the pointer, so a second quick click does nothing. */
	let held = 0;
	let x = 0;
	let y = 0;
	function decide(e: MouseEvent, card: Card, yes: boolean) {
		if (e.detail > 1 || (e.detail === 1 && performance.now() < held)) return;
		held = performance.now() + 600;
		x = e.clientX;
		y = e.clientY;
		app.decide([card.id], yes ? 'approve' : 'reject', card.name);
	}

	/* Dragging a job to Making starts it. Done by hand, because the Mac window keeps the browser's own drags for dropped files. */
	let drag = $state('');
	let over = $state(false);
	function grab(e: PointerEvent, id: string) {
		if (e.button || (e.target as HTMLElement).closest('button, .pop')) return;
		const el = e.currentTarget as HTMLElement;
		const from = el.getBoundingClientRect();
		let ghost: HTMLElement | undefined;
		const stop = new AbortController();
		const end = () => {
			stop.abort();
			ghost?.remove();
			drag = '';
			over = false;
		};
		const on = { signal: stop.signal };
		addEventListener('pointermove', (m) => {
			const dx = m.clientX - e.clientX;
			const dy = m.clientY - e.clientY;
			if (!ghost) {
				if (Math.hypot(dx, dy) < 6) return;
				drag = id;
				ghost = el.cloneNode(true) as HTMLElement;
				ghost.inert = true;
				ghost.style.cssText = `position:fixed;z-index:50;pointer-events:none;left:${from.left}px;top:${from.top}px;width:${from.width}px;border-radius:10px;box-shadow:0 12px 32px rgb(0 0 0 / 0.28)`;
				document.body.append(ghost);
			}
			getSelection()?.removeAllRanges();
			ghost.style.transform = `translate(${dx}px,${dy}px)`;
			over = !!document.elementFromPoint(m.clientX, m.clientY)?.closest('[data-drop]');
		}, on);
		addEventListener('pointerup', () => {
			if (over) app.run('begin_job', { job_id: id }).then((j) => j && app.say('Job started'));
			end();
		}, on);
		addEventListener('pointercancel', end, on);
		addEventListener('keydown', (k) => k.key === 'Escape' && end(), on);
	}
	async function stopBatch(id: string) {
		if ((await app.run('cancel_batch', { batch_id: id })) !== undefined) app.say('Asked Google to stop it. Pictures it already made still come back.');
	}
	const asked = (ids: string[]) => ids.flatMap((id) => app.card(id) ?? []).filter((c) => currentOf(c)?.thumb);
	const bname = (s: string) =>
		({ sending: 'Sending', at_google: 'At Google', saving: 'Saving', unclear: 'Looking for it at Google' })[s] ?? s;
</script>

<svelte:window
	onpointermove={(e) => {
		if (Math.hypot(e.clientX - x, e.clientY - y) > 6) held = 0;
	}}
/>

{#snippet cards(list: Job[])}
	{#each list as j (j.id)}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			class="slot"
			class:held={drag === j.id}
			class:grab={j.column === 'todo'}
			data-job={j.id}
			onpointerdown={(e) => j.column === 'todo' && grab(e, j.id)}
			in:arrive={{ key: j.id }}
			out:leave={{ key: j.id }}
			animate:flip={{ duration: ms(280), easing: cubicOut }}
		>
			<JobCard job={j} {decide} />
		</div>
	{/each}
{/snippet}

<h1 class="sr">Board</h1>
<div class="row">
	<div class="from" role="group" aria-label="Show jobs from">
		<button aria-pressed={!app.agent} onclick={() => (app.agent = '')}>Everyone</button>
		{#each people as p (p.id)}
			<button aria-pressed={app.agent === p.id} title={p.say ? `${p.name}, ${p.say}` : p.name} onclick={() => (app.agent = app.agent === p.id ? '' : p.id)}>
				{#if p.id !== 'you'}<i class="dot" class:on={p.running > 0 && !paused}></i>{/if}{p.name}{#if p.say && p.id !== 'you'}<span class="small m n">{p.say}</span>{/if}
			</button>
		{/each}
	</div>
	{#if batches.length}
		<Pop label="Batches at Google" value={String(batches.length)} end width={340} button="b sm q n">
			{#snippet trigger()}<Hex size={14} /><span>{batches.length} {batches.length === 1 ? 'batch' : 'batches'}<span class="long">&nbsp;at Google{next ? `, next check ${clock(next)}` : ''}</span></span>{/snippet}
			{#snippet children()}
				<div class="batches">
					{#each batches as b (b.id)}
						<div>
							<div class="line"><b>{b.names.join(', ') || pics(b.count)}</b><span class="m">{b.stopping ? 'Stopping' : bname(b.state)}</span></div>
							<p class="m n">
								{pics(b.count)}{b.kind === 'upscale' ? ' to enlarge' : ''}, about {usd(b.cost)}.
								{#if b.sent_at}Sent {clock(b.sent_at)}.{/if}
								{#if b.last_checked}Checked {clock(b.last_checked)}.{/if}
								{#if b.next_check}Next check {clock(b.next_check)}.{/if}
							</p>
							<div class="acts">
								<button class="b sm" onclick={() => app.run('check_batch', { batch_id: b.id })}>Check now</button>
								{#if !b.stopping}<button class="b sm q" onclick={() => stopBatch(b.id)}>Cancel batch</button>{/if}
							</div>
						</div>
					{/each}
				</div>
			{/snippet}
		</Pop>
	{/if}
	<button class="b sm" class:p={!app.needsYou} onclick={() => app.startJob()}><Plus size={16} strokeWidth={1.75} />New job</button>
</div>

<div class="cols" bind:this={cols}>
	{#each LANES as [id, label] (id)}
		{@const list = jobs.filter((j) => j.column === id)}
		{@const count = id === 'needs_you' ? requests.length + judge.length + stopped.length : list.length}
		<section class="lane" class:needs={id === 'needs_you'} data-home="h2" class:over={over && id === 'making'} aria-label={label} data-drop={id === 'making' ? '' : undefined}>
			<header>
				<h2 tabindex="-1" data-lane={id}>{label}</h2>
				{#if count}<span class={id === 'needs_you' ? 'count n' : 'm n'}>{count}</span>{/if}
				{#if (id === 'making' || id === 'enlarging') && count && !paused}<span class="live"><Hex size={14} /></span>{/if}
				{#if id === 'needs_you' && queue.length > 1}<button class="b sm p all" onclick={() => app.openCard(queue[0], queue)}>Go through all</button>{/if}
			</header>
			{#if id === 'needs_you'}
				{#if kinds.length > 1}
					<div class="kinds n" role="group" aria-label="Show">
						<button aria-pressed={!kind} onclick={() => (only = '')}>All</button>
						{#each kinds as [k, name, n] (k)}<button aria-pressed={kind === k} onclick={() => (only = k)}>{name} {n}</button>{/each}
					</div>
				{/if}
				<div class="in">
					{#if requests.length && (!kind || kind === 'ask')}
						<div class="grp"><h3>Agents are asking</h3></div>
						{#each requests as r (r.id)}
							{@const its = asked(r.card_ids)}
							<article class="ask" in:arrive={{ key: r.id }} out:leave={{ key: r.id }} aria-label="{r.agent} is asking">
								{#if its.length}
									<div class="shots">
										{#each its.slice(0, 3) as c (c.id)}
											<button data-card={c.id} aria-label="Open {c.name}" onclick={() => app.openCard(c.id, its.map((x) => x.id))}><Thumb path={currentOf(c)?.thumb} /></button>
										{/each}
										{#if its.length > 3}<span class="small m n">{its.length - 3} more</span>{/if}
									</div>
								{/if}
								<div class="words">
									<p class="b6">{r.title}</p>
									<p class="text m" class:cut={long(r.text) && whole !== r.id}>{r.text}</p>
									{#if long(r.text)}<button class="more" aria-expanded={whole === r.id} onclick={() => (whole = whole === r.id ? '' : r.id)}>{whole === r.id ? 'Show less' : 'Read all of it'}</button>{/if}
								</div>
								<div class="yes">
									<button class="b sm" aria-label="Decline {r.title}" onclick={(e) => e.detail < 2 && app.answer(r.id, false)}>Decline</button>
									<button class="b sm" aria-label="Allow once{r.max_cost ? `, up to ${usd(r.max_cost)}` : ''}: {r.title}" onclick={(e) => e.detail < 2 && app.answer(r.id, true)}>Allow once{#if r.max_cost}<span class="n">up to {usd(r.max_cost)}</span>{/if}</button>
								</div>
							</article>
						{/each}
						{#if subject.length}<div class="pairs">{@render cards(subject)}</div>{/if}
					{/if}
					{#if judge.length && (!kind || kind === 'judge')}
						<div class="grp"><h3>Pictures to judge</h3><span class="small m n">{each}</span></div>
						<div class="pairs">{@render cards(judge)}</div>
					{/if}
					{#if stopped.length && (!kind || kind === 'stop')}
						<div class="grp"><h3>Stopped</h3></div>
						<div class="pairs">{@render cards(stopped)}</div>
					{/if}
					{#if !count}
						<p class="m empty">{app.board.length ? 'Nothing is waiting for you.' : LINES[id]}</p>
						{#if !app.board.length && !people[1]}
							<button
								class="b sm start"
								onclick={() => {
									app.go('settings');
									app.page = 'Agents';
								}}>Connect an agent</button
							>
						{/if}
					{/if}
				</div>
			{:else}
				<div class="in">
					{@render cards(list)}
					{#if !count}<p class="m empty">{app.board.length ? 'Nothing here.' : LINES[id]}</p>{/if}
				</div>
			{/if}
		</section>
	{/each}
</div>

<style>
	.row {
		flex: none;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 10px 20px;
	}
	.from {
		flex: 1;
		min-width: 0;
		display: flex;
		gap: 2px;
		overflow-x: auto;
		scrollbar-width: none;
	}
	.from button {
		flex: none;
		display: inline-flex;
		align-items: center;
		gap: 7px;
		height: 28px;
		padding: 0 10px;
		border: 0;
		border-radius: 8px;
		background: none;
		font-weight: 500;
		white-space: nowrap;
	}
	.from button:hover {
		background: var(--glass-hover);
	}
	.from button[aria-pressed='true'] {
		background: var(--sel);
	}
	.from button:focus-visible {
		outline-offset: -2px;
	}
	.cols {
		flex: 1;
		min-height: 0;
		display: grid;
		grid-template-columns: 200px 224px minmax(0, 1fr) 200px 200px;
		gap: 10px;
		padding: 0 20px 20px;
	}
	.lane {
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
		background: var(--canvas);
		border-radius: 12px;
		transition: box-shadow 150ms var(--ease);
	}
	.lane.over {
		box-shadow: inset 0 0 0 2px var(--text);
	}
	.lane header {
		flex: none;
		height: 46px;
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 0 10px 0 14px;
	}
	.live {
		margin-left: auto;
		margin-right: 4px;
		color: var(--muted);
		display: grid;
	}
	.all {
		margin-left: auto;
	}
	.kinds {
		flex: none;
		display: grid;
		grid-auto-flow: column;
		grid-auto-columns: 1fr;
		gap: 2px;
		padding: 2px;
		margin: 0 8px 4px;
		border-radius: 8px;
		background: var(--glass-hover);
	}
	.kinds button {
		height: 26px;
		border: 0;
		padding: 0 4px;
		border-radius: 6px;
		background: none;
		text-align: center;
		white-space: nowrap;
	}
	.kinds button[aria-pressed='true'] {
		background: var(--raised);
		box-shadow: 0 0 0 1px var(--line);
		font-weight: 500;
	}
	.in {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 1px 8px 10px;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.in > :global(*) {
		flex: none;
	}
	.grp {
		display: flex;
		justify-content: space-between;
		align-items: baseline;
		gap: 12px;
		padding: 8px 6px 0;
	}
	.pairs {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(min(210px, 100%), 1fr));
		gap: 8px;
	}
	.slot {
		min-width: 0;
	}
	.grab {
		cursor: grab;
	}
	.held {
		opacity: 0.4;
	}
	.empty {
		padding: 4px 6px;
	}
	.start {
		align-self: flex-start;
		margin-left: 6px;
	}
	.ask {
		background: var(--card);
		border-radius: 10px;
		box-shadow: 0 0 0 1px var(--line);
		padding: 11px 12px;
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 10px 12px;
	}
	.words {
		flex: 1 1 200px;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.yes {
		display: flex;
		gap: 6px;
	}
	.b6,
	b {
		font-weight: 600;
	}
	.acts {
		display: flex;
		gap: 6px;
		padding-top: 8px;
	}
	.text {
		white-space: pre-line;
	}
	.text.cut {
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
	}
	.more {
		border: 0;
		background: none;
		padding: 2px 0 0;
		text-decoration: underline;
		text-underline-offset: 2px;
	}
	.shots {
		display: flex;
		align-items: center;
		gap: 4px;
	}
	.shots button {
		width: 56px;
		height: 42px;
		padding: 0;
		border: 0;
		border-radius: 6px;
		overflow: hidden;
		background: var(--stage);
	}
	.batches {
		display: grid;
		padding: 7px;
		gap: 12px;
	}
	.batches > div + div {
		border-top: 1px solid var(--glass-edge);
		padding-top: 12px;
	}
	@media (max-width: 1240px) {
		.from .small {
			display: none;
		}
	}
	@media (max-width: 1100px) {
		.row {
			padding: 10px 12px;
		}
		.long {
			display: none;
		}
		.cols {
			grid-template-columns: 132px 144px minmax(0, 1fr) 132px 132px;
			gap: 8px;
			padding: 0 12px 12px;
		}
		.lane:not(.needs) header {
			padding: 0 8px 0 12px;
		}
		.lane:not(.needs) .in {
			padding-inline: 6px;
		}
	}
</style>

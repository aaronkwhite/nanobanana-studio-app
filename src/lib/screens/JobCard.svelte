<script lang="ts">
	import Ellipsis from 'lucide-svelte/icons/ellipsis';
	import { app } from '$lib/app/state.svelte';
	import { about, canDecide, clock, currentOf, isHeld, pics, ratio, usd, who } from '$lib/app/format';
	import { morph } from '$lib/ui/motion';
	import { picture } from '$lib/ui/picture';
	import Pop from '$lib/ui/Pop.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import Sure from '$lib/ui/Sure.svelte';
	import type { Card, Job } from '$lib/types/engine';

	let { job, decide }: { job: Job; decide: (e: MouseEvent, card: Card, yes: boolean) => void } = $props();

	const withPicture = $derived(job.cards.filter((c) => currentOf(c)?.thumb));
	const ready = $derived(job.cards.filter(canDecide));
	/* One kind at a time, so "Try again" never pays twice for a picture that may have been charged already. */
	const failed = $derived(job.cards.filter((c) => c.state === 'failed' && c.next_cost != null));
	/** Without a cost, Google blocked it and the prompt has to change first. */
	const blocked = $derived(job.cards.filter((c) => c.state === 'failed' && c.next_cost == null));
	const unclear = $derived(job.cards.filter((c) => c.state === 'unclear'));
	const stuck = $derived([failed, blocked, unclear].find((l) => l.length) ?? []);
	const others = $derived(
		[
			stuck !== blocked && blocked.length ? `${blocked.length} blocked by Google` : '',
			stuck !== unclear && unclear.length ? `${unclear.length} that may have been charged` : ''
		].filter(Boolean)
	);
	const held = $derived(job.cards.filter(isHeld));
	const heldCost = $derived(held.reduce((a, c) => a + (c.next_cost ?? 0), 0));
	const kept = $derived(withPicture.filter((c) => c.state !== 'rejected' && c.state !== 'cancelled'));
	/** Pictures that wait for a yes or no lead the card. A stopped or finished one shows only a small picture. */
	const show = $derived(ready.length ? ready.filter((c) => currentOf(c)?.thumb) : job.column === 'making' || job.column === 'enlarging' ? kept.slice(-1) : []);
	const halted = $derived([...stuck, ...held]);
	const mini = $derived(show.length ? undefined : halted.length ? halted.find((c) => currentOf(c)?.thumb) : (kept[0] ?? withPicture[0]));
	const tall = (c: Card) => ratio(c.options.shape) < 1;
	const cells = $derived(show.slice(0, show.length > 3 ? 2 : 3));
	const row = $derived(show.length === 2 || (show.length > 1 && show.every(tall)));
	const small = $derived(job.column === 'done');
	const again = $derived(stuck.filter((c) => c.next_cost != null));
	const cancelled = $derived(job.cards.filter((c) => c.state === 'cancelled'));
	const retryCost = $derived(again.reduce((a, c) => a + (c.next_cost ?? 0), 0));
	const withAgent = $derived(job.cards.some((c) => c.state === 'needs_agent'));
	const batch = $derived(app.snap?.batches.find((b) => b.sent_at && b.next_check && !b.stopping && b.state === 'at_google' && b.job_ids.includes(job.id)));
	const waitingBatch = $derived(job.cards.some((c) => c.state === 'waiting' && ['generate', 'upscale'].includes(c.step)));

	function open(e: MouseEvent, c: Card, list = show.length ? show : withPicture) {
		const img = (e.currentTarget as HTMLElement).querySelector('img');
		morph('picture', img, () => document.querySelector<HTMLElement>('[data-large]'), () =>
			app.openCard(c.id, list.map((x) => x.id))
		);
	}
	async function done(cmd: string, text: string) {
		if ((await app.run(cmd, { job_id: job.id })) !== undefined) app.say(text);
	}
</script>

<div class="box"><article class="k" class:small aria-label={job.name}>
	{#if show.length}
		<div class="pics" class:one={show.length === 1} class:row>
			{#each cells as c (c.id)}
				<button data-card={c.id} aria-label="Open {c.name}" onclick={(e) => open(e, c)} use:picture={{ card: c, v: currentOf(c) }}>
					<Thumb path={currentOf(c)?.thumb} fit={show.length === 1 && tall(c) ? 'contain' : 'cover'} />
				</button>
			{/each}
			{#if show.length > 3}<button class="rest n" onclick={(e) => open(e, show[2])}>{show.length - 2} more</button>{/if}
		</div>
	{/if}
	<div class="body">
		<div class="head">
			{#if mini}
				<button class="mini" data-card={mini.id} aria-label="Open {mini.name}" onclick={(e) => open(e, mini, kept.length ? kept : withPicture)} use:picture={{ card: mini, v: currentOf(mini) }}><Thumb path={currentOf(mini)?.thumb} /></button>
			{/if}
			<div class="words">
				<h3 class="name" title={job.name}>{job.name}</h3>
				{#if small}<p class="m n" title="Started by {who(job.started_by)}{job.finished_at ? `, finished ${clock(job.finished_at)}` : ''}">{job.say}{job.cost_so_far ? `, ${usd(job.cost_so_far)}` : ''}</p>{/if}
				{#if ready.length === 1 && ready[0].name !== job.name}<p>{ready[0].name}</p>{:else if ready.length > 1}<p class="n">{pics(ready.length)}</p>{/if}
				{#if stuck.length}
					<p class="bad">
						{stuck.length === 1
							? stuck[0].say
							: stuck === unclear
								? `${pics(stuck.length)} may have been charged. Try again only if you want to risk paying twice.`
								: `${pics(stuck.length)} failed. ${stuck[0].say}`}
					</p>
					{#if others.length}<p class="m">Also {others.join(', and ')}.</p>{/if}
				{:else if held.length}
					<p>{held[0].error}</p>
				{:else if job.column === 'todo' && withAgent}
					<p class="m">{job.say}</p>
				{:else if job.column === 'todo'}
					<p class="m n">{pics(job.total)}, {about(job.cost_max)}</p>
				{:else if job.column === 'making' || job.column === 'enlarging'}
					<p class="m n">{batch ? `Batch sent ${clock(batch.sent_at)}. Next check ${clock(batch.next_check)}.` : job.say}</p>
				{/if}
			</div>
			<Pop label="More for {job.name}" end width={216} button="b q sm ic more">
				{#snippet trigger()}<Ellipsis size={16} strokeWidth={1.75} />{/snippet}
				{#snippet children(close)}
					{#if withPicture.length}
						<button
							class="op"
							onclick={() => {
								close();
								app.openCard(withPicture[0].id, withPicture.map((c) => c.id));
							}}>See all {pics(withPicture.length)}</button
						>
						<button class="op" onclick={() => (close(), app.exportJob(job, kept.length ? kept : withPicture))}>Export pictures</button>
					{/if}
					{#if waitingBatch && job.column !== 'todo'}
						<button class="op" onclick={() => (close(), app.run('send_batch_now', { job_id: job.id }))}>Send what’s ready</button>
					{/if}
					{#if job.column === 'done' || job.column === 'todo'}
						{#if cancelled.length}
							<button class="op" onclick={() => (close(), app.decide(cancelled.map((c) => c.id), 'restore', job.name))}>Bring back {pics(cancelled.length)}</button>
						{/if}
						<Sure label="Delete job" text="Its pictures stay in your picture folder." {close} act={() => done('delete_job', 'Job deleted')} />
					{:else}
						<Sure
							label="Cancel job"
							text="Nothing more is made. Pictures that are done are kept."
							{close}
							act={() => done('cancel_job', 'Job cancelled')}
						/>
					{/if}
				{/snippet}
			</Pop>
		</div>
		{#if job.column === 'making' && job.total > 1}
			<div class="prog" role="progressbar" aria-valuemin="0" aria-valuemax={job.total} aria-valuenow={job.made} aria-label="{job.made} of {job.total} made">
				<i style:transform="scaleX({job.made / job.total})"></i>
			</div>
			<p class="m n">{job.made} of {job.total} made{job.cost_so_far ? `, ${usd(job.cost_so_far)} so far` : ''}</p>
		{/if}
		{#if !small}<p class="m">{job.column === 'todo' && !withAgent ? 'Added' : 'Started'} by {who(job.started_by)}</p>{/if}
		<div class="end">
		{#if stuck.length}
			<div class="acts">
				<button class="b sm" aria-label="Drop it, {job.name}" onclick={() => app.decide(stuck.map((c) => c.id), 'reject', stuck.length === 1 ? stuck[0].name : pics(stuck.length))}>Drop it</button>
				{#if again.length}
					<button class="b sm" aria-label="Try again{retryCost ? `, ${about(retryCost)}` : ''}, {job.name}" onclick={() => app.run('retry_cards', { card_ids: again.map((c) => c.id), prompt: null })}
						>Try again{retryCost ? `, ${about(retryCost)}` : ''}</button
					>
				{:else}
					<button class="b sm" aria-label="Edit prompt, {job.name}" onclick={() => app.editPrompt(stuck[0])}>Edit prompt</button>
				{/if}
			</div>
		{/if}
		{#if held.length}
			{#if stuck.length}<p class="also">{held[0].error}</p>{/if}
			<div class="acts">
				<button class="b sm" aria-label="Go ahead{heldCost ? `, ${about(heldCost)}` : ''}, {job.name}" onclick={() => app.run('retry_cards', { card_ids: held.map((c) => c.id), prompt: null })}
					>Go ahead{heldCost ? `, ${about(heldCost)}` : ''}</button
				>
			</div>
		{/if}
		{#if job.column === 'todo' && !withAgent}
			<div class="acts"><button class="b sm fit" aria-label="Start {job.name}" onclick={() => done('begin_job', 'Job started')}>Start</button></div>
		{:else if ready.length === 1}
			<div class="acts">
				<button class="b sm" aria-label="Reject {ready[0].name}" onclick={(e) => decide(e, ready[0], false)}>Reject</button>
				<button class="b sm" aria-label="Approve {ready[0].name}" title={ready[0].next_cost ? 'Approving enlarges it' : undefined} onclick={(e) => decide(e, ready[0], true)}>Approve{#if ready[0].next_cost}<span class="n">{usd(ready[0].next_cost)}</span>{/if}</button>
			</div>
		{:else if ready.length > 1}
			<div class="acts">
				<button class="b sm" aria-label="Review {pics(ready.length)}, {job.name}" onclick={(e) => open(e, ready[0], ready)}>Review {pics(ready.length)}</button>
			</div>
		{/if}
		</div>
	</div>
</article></div>

<style>
	.box {
		height: 100%;
		container: card / inline-size;
	}
	.k {
		height: 100%;
		display: flex;
		flex-direction: column;
		background: var(--card);
		border-radius: 10px;
		box-shadow: 0 0 0 1px var(--line);
	}
	.pics {
		flex: none;
		display: grid;
		grid-template: 1fr 1fr / 2fr 1fr;
		gap: 2px;
		aspect-ratio: 2/1;
		overflow: hidden;
		border-radius: 10px 10px 0 0;
	}
	.pics button {
		padding: 0;
		border: 0;
		min-width: 0;
		min-height: 0;
		overflow: hidden;
		background: var(--stage);
	}
	.pics button:first-child {
		grid-row: 1 / -1;
	}
	.pics.one,
	.pics.row {
		grid-template: 1fr / 1fr;
		grid-auto-flow: column;
		grid-auto-columns: 1fr;
	}
	.pics.one {
		aspect-ratio: 16/9;
	}
	.pics .rest {
		background: var(--sunk);
		text-align: center;
		font-weight: 500;
	}
	.pics button:focus-visible {
		outline-offset: -3px;
		--ring: #fff;
	}
	.body {
		flex: 1;
		padding: 10px 12px 12px;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.end {
		margin-top: auto;
	}
	.end:empty {
		display: none;
	}
	.small .body {
		padding: 9px 10px;
	}
	h3 {
		margin: 0;
		font: inherit;
	}
	.head {
		position: relative;
		display: flex;
		gap: 10px;
		align-items: flex-start;
	}
	.words {
		min-width: 0;
		flex: 1;
		overflow-wrap: anywhere;
	}
	.name {
		font-weight: 600;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
		overflow-wrap: anywhere;
		text-wrap: pretty;
	}
	/* Only the name makes room for the menu */
	.name {
		padding-right: 24px;
	}
	.head > :global(.wrap) {
		position: absolute;
		right: -7px;
		top: -5px;
	}
	.head :global(.more) {
		color: var(--muted);
	}
	.mini {
		width: 40px;
		height: 40px;
		border: 0;
		padding: 0;
		border-radius: 5px;
		overflow: hidden;
		flex: none;
		background: var(--stage);
	}
	.prog {
		height: 4px;
		border-radius: 2px;
		background: var(--sel);
		overflow: hidden;
		margin: 4px 0 2px;
	}
	.prog i {
		display: block;
		height: 100%;
		background: var(--text);
		transform-origin: 0 0;
		transition: transform 300ms var(--ease-out);
	}
	.acts {
		display: flex;
		gap: 6px;
		padding-top: 8px;
	}
	.also {
		padding-top: 8px;
	}
	.acts .b {
		flex: 1;
	}
	.acts .fit {
		flex: none;
	}
	/* The narrow columns keep the words and leave the pictures to the large view */
	@container card (max-width: 150px) {
		.pics,
		.mini {
			display: none;
		}
		.body,
		.small .body {
			padding: 9px;
		}
	}
</style>

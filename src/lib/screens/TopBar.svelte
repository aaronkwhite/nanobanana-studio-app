<script lang="ts">
	import Pause from 'lucide-svelte/icons/pause';
	import Play from 'lucide-svelte/icons/play';
	import Sliders from 'lucide-svelte/icons/sliders-horizontal';
	import { app, type Screen } from '$lib/app/state.svelte';
	import { canDecide, clock, jobsWord, pics, usd } from '$lib/app/format';
	import Mark from '$lib/ui/Mark.svelte';
	import Pop from '$lib/ui/Pop.svelte';

	const TABS: [Screen, string][] = [
		['create', 'Create'],
		['board', 'Board'],
		['workflows', 'Workflows']
	];
	const s = $derived(app.snap!.settings);
	const spend = $derived(app.snap!.spend);
	const agents = $derived(app.snap!.agents.filter((a) => a.connected));
	const running = $derived(app.board.filter((j) => j.column === 'making' || j.column === 'enlarging').length);
	const batches = $derived(app.snap!.batches.filter((b) => ['sending', 'at_google', 'saving', 'unclear'].includes(b.state)));
	const next = $derived(batches.map((b) => b.next_check).filter(Boolean).sort()[0]);
	const judge = $derived(app.board.flatMap((j) => j.cards).filter(canDecide));
	const full = $derived(s.limits.everyone_day > 0 ? Math.min(1, spend.today / s.limits.everyone_day) : 0);
	const line = (a: (typeof agents)[number]) =>
		!s.agents_enabled
			? 'Turned off'
			: s.paused
				? 'Paused'
				: [a.running ? `${jobsWord(a.running)} running` : '', a.waiting ? `${a.waiting} waiting for you` : ''].filter(Boolean).join(', ') || 'Connected';

	async function check() {
		for (const b of batches) await app.run('check_batch', { batch_id: b.id });
	}
</script>

<nav class="top" aria-label="Main" data-tauri-drag-region>
	<span class="logo"><Mark size={26} label="Nana Studio" /></span>
	{#each TABS as [id, label] (id)}
		<button class="tab" aria-current={app.screen === id ? 'page' : undefined} onclick={() => app.go(id)}>
			{label}
			{#if id === 'board' && app.needsYou}<span class="count n" aria-label="{app.needsYou} waiting for you">{app.needsYou}</span>{/if}
		</button>
	{/each}
	<span class="gap" data-tauri-drag-region></span>
	<Pop label="Your agents" value="{agents.length} connected{running ? `, ${jobsWord(running)} running` : ''}" end width={280} button="tab stat">
		{#snippet trigger()}
			<i class="dot" class:on={running > 0 && !s.paused}></i>
			<span>{agents.length ? `${agents.length} agent${agents.length === 1 ? '' : 's'}` : 'No agents'}{#if running}<span class="wide">, {jobsWord(running)} running</span>{/if}</span>
		{/snippet}
		{#snippet children(close)}
			{#each agents as a (a.id)}
				<button
					class="op agent"
					onclick={() => {
						close();
						app.go('board');
						app.agent = a.name;
					}}
				>
					<i class="dot" class:on={a.running > 0 && !s.paused && s.agents_enabled}></i>
					<span>{a.name}<br /><span class="small sub">{line(a)}</span></span>
				</button>
			{/each}
			<button class="op" onclick={() => (close(), app.openSettings('Agents'))}>{agents.length ? 'Connect another' : 'Connect an agent'}</button>
		{/snippet}
	</Pop>
	<Pop label="Today" value="about {usd(spend.today)} of {usd(s.limits.everyone_day)}" end width={320} button="tab stat n">
		{#snippet trigger()}
			<span class="wide m">Today</span><span>{usd(spend.today)}<span class="wide m">&nbsp;of {usd(s.limits.everyone_day)}</span></span>
			<span class="meter bit">{#if full}<i style:width="{full * 100}%"></i>{/if}</span>
		{/snippet}
		{#snippet children(close)}
			<div class="today n">
				<div>
					<h2 class="big">Today</h2>
					<p><b>{usd(spend.today)}</b> <span class="m">of {usd(s.limits.everyone_day)}, estimated</span></p>
				</div>
				<span class="meter">{#if full}<i style:width="{full * 100}%"></i>{/if}</span>
				<dl>
					<div><dt>You</dt><dd>{usd(Math.max(0, spend.today - spend.agents_today))}</dd></div>
					<div><dt>All agents</dt><dd>{usd(spend.agents_today)} of {usd(s.limits.agents_day)}</dd></div>
				</dl>
				{#if batches.length || judge.length}
					<dl>
						{#if batches.length}
							<div><dt>At Google as a batch</dt><dd>{pics(batches.reduce((a, b) => a + b.count, 0))}, about {usd(batches.reduce((a, b) => a + b.cost, 0))}</dd></div>
							{#if next}<div><dt>Next check</dt><dd>{clock(next)}</dd></div>{/if}
						{/if}
						{#if judge.length}<div><dt>Approving {judge.length === 1 ? 'the one' : `all ${judge.length}`} waiting adds</dt><dd>about {usd(judge.reduce((a, c) => a + (c.next_cost ?? 0), 0))}</dd></div>{/if}
					</dl>
				{/if}
				<div class="acts">
					{#if batches.length}<button class="b sm" onclick={check}>Check batches now</button>{/if}
					<button class="b sm" onclick={() => (close(), app.openSettings('Limits'))}>Change limits</button>
				</div>
			</div>
		{/snippet}
	</Pop>
	<span class="sep"></span>
	<button class="tab ic" aria-label={s.paused ? 'Resume' : 'Pause all'} title={s.paused ? 'Resume' : 'Pause all'} onclick={() => app.run('set_paused', { paused: !s.paused })}>
		{#if s.paused}<Play size={16} strokeWidth={1.75} />{:else}<Pause size={16} strokeWidth={1.75} />{/if}
	</button>
	<button class="tab ic" aria-label="Settings" title="Settings" aria-haspopup="dialog" onclick={() => app.openSettings()}><Sliders size={16} strokeWidth={1.75} /></button>
</nav>
{#if s.paused || app.snap?.offline}
	<div class="strip" role="status">
		{#if s.paused}
			<span>Paused. Nothing new is being sent.</span><button class="b sm" onclick={() => app.run('set_paused', { paused: false })}>Resume</button>
		{:else}<span>No connection. Work waits and carries on by itself.</span>{/if}
	</div>
{/if}

<style>
	.top {
		height: 52px;
		flex: none;
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 0 12px 0 96px;
		position: relative;
		z-index: 20;
	}
	.logo {
		display: grid;
		margin-right: 10px;
		pointer-events: none;
	}
	.top :global(.tab) {
		display: inline-flex;
		align-items: center;
		gap: 8px;
		height: 32px;
		padding: 0 12px;
		border: 0;
		border-radius: 8px;
		background: none;
		font-weight: 500;
		white-space: nowrap;
		transition: background 150ms var(--ease);
	}
	.top :global(.tab:hover) {
		background: var(--glass-hover);
	}
	.top :global(.tab[aria-current]),
	.top :global(.tab[aria-expanded='true']) {
		background: var(--sel);
	}
	.top :global(.tab[aria-current]) {
		font-weight: 600;
	}
	.top :global(.stat) {
		font-weight: 400;
		padding: 0 10px;
	}
	/* Stronger than the usual gray, because a picture's colors can be behind it */
	.top :global(.stat .m) {
		color: color-mix(in srgb, var(--text) 86%, transparent);
	}
	.top .ic {
		width: 32px;
		padding: 0;
		justify-content: center;
	}
	.gap {
		flex: 1;
		align-self: stretch;
	}
	.sep {
		width: 1px;
		height: 20px;
		background: var(--glass-edge);
		margin: 0 4px;
	}
	.bit {
		width: 56px;
	}
	.agent {
		padding-block: 6px !important;
	}
	.sub {
		color: var(--muted);
	}
	.today {
		display: grid;
		gap: 12px;
		padding: 10px 11px;
	}
	.today b {
		font-size: 28px;
		line-height: 34px;
		font-weight: 650;
		letter-spacing: -0.01em;
	}
	dl {
		display: grid;
		gap: 5px;
	}
	dl + dl {
		border-top: 1px solid var(--glass-edge);
		padding-top: 12px;
	}
	dl div {
		display: flex;
		justify-content: space-between;
		gap: 12px;
	}
	dt {
		color: var(--muted);
	}
	dd {
		white-space: nowrap;
	}
	.acts {
		display: flex;
		gap: 6px;
	}
	.strip {
		position: relative;
		z-index: 19;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 12px;
		min-height: 40px;
		padding: 6px 20px;
		background: var(--sunk);
		font-weight: 500;
	}
	@media (max-width: 1100px) {
		.wide {
			display: none;
		}
		.top :global(.tab) {
			padding: 0 10px;
		}
	}
</style>

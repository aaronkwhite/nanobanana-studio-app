<script lang="ts">
	import Plus from 'lucide-svelte/icons/plus';
	import Left from 'lucide-svelte/icons/panel-left-close';
	import Right from 'lucide-svelte/icons/panel-left-open';
	import Alert from 'lucide-svelte/icons/triangle-alert';
	import Pause from 'lucide-svelte/icons/pause';
	import { app } from '$lib/app/state.svelte';
	import { clock, currentOf, day, isHeld } from '$lib/app/format';
	import Hex from '$lib/ui/Hex.svelte';
	import { picture } from '$lib/ui/picture';
	import Thumb from '$lib/ui/Thumb.svelte';
	import type { Job } from '$lib/types/engine';

	/** Every picture made on Create. Closed, it is a strip of small pictures. */
	let { open, toggle }: { open: boolean; toggle: () => void } = $props();

	const mine = $derived(
		app.sessions.filter((j) => j.cards[0] && (currentOf(j.cards[0])?.thumb || !['done', 'rejected', 'cancelled'].includes(j.cards[0].state)))
	);
	const days = $derived.by(() => {
		const out: { name: string; jobs: Job[] }[] = [];
		for (const j of mine) {
			const name = day(j.created_at);
			if (out.at(-1)?.name === name) out.at(-1)!.jobs.push(j);
			else out.push({ name, jobs: [j] });
		}
		return out;
	});
	function state(j: Job): { text: string; bad?: boolean; icon?: 'busy' | 'stop' | 'bad' } {
		const c = j.cards[0];
		const last = c.versions.at(-1);
		if (last?.state === 'making') {
			const next = app.snap?.batches.find((b) => b.id === last.batch_id)?.next_check;
			return { icon: 'busy', text: last.batch_id ? (next ? `Batch, next check ${clock(next)}` : 'Going out as a batch') : `Making try ${last.number}` };
		}
		if (isHeld(c)) return { icon: 'stop', text: 'Waiting for you' };
		if (c.state === 'waiting') return { icon: 'stop', text: 'Not sent yet' };
		if (c.state === 'failed') return { icon: 'bad', bad: true, text: c.next_cost == null ? 'Blocked by Google' : 'The last try failed' };
		if (c.state === 'unclear') return { icon: 'bad', bad: true, text: 'No clear answer' };
		const n = c.versions.filter((v) => v.state === 'ready').length;
		return { text: `${n} ${n === 1 ? 'try' : 'tries'}, ${clock(last?.created_at ?? j.created_at)}` };
	}
</script>

<aside class="glass float" class:rail={!open} aria-label="Your pictures">
	<header>
		{#if open}<p class="b6">Your pictures</p>{/if}
		<button class="b sm" class:ic={!open} aria-label="New picture" title="New picture" onclick={() => app.freshPicture()}><Plus size={16} strokeWidth={1.75} />{#if open}New{/if}</button>
		<button class="b sm ic q" aria-expanded={open} aria-label={open ? 'Show only small pictures' : 'Show names'} title={open ? 'Show only small pictures' : 'Show names'} onclick={toggle}>
			{#if open}<Left size={16} strokeWidth={1.75} />{:else}<Right size={16} strokeWidth={1.75} />{/if}
		</button>
	</header>
	<div class="list">
		{#each days as d (d.name)}
			{#if open}<p class="day small m">{d.name}</p>{/if}
			{#each d.jobs as j (j.id)}
				{@const s = state(j)}
				{@const thumb = currentOf(j.cards[0])?.thumb}
				<button
					aria-current={j.cards[0].id === app.create.cardId ? 'true' : undefined}
					aria-label={open ? undefined : `${j.name}. ${s.text}`}
					title={open ? j.name : `${j.name}. ${s.text}`}
					onclick={() => app.openSession(j)}
					use:picture={{ card: j.cards[0], v: currentOf(j.cards[0]) }}
				>
					<span class="pic" class:bad={s.bad}>
						{#if s.icon === 'busy'}<Hex size={18} />{:else if thumb}<Thumb path={thumb} />{:else if s.icon === 'stop'}<Pause size={16} strokeWidth={1.75} />{:else}<Alert size={16} strokeWidth={1.75} />{/if}
					</span>
					{#if open}<span class="what"><b>{j.name}</b><span class="small" class:bad={s.bad} class:m={!s.bad}>{s.text}</span></span>{/if}
				</button>
			{/each}
		{/each}
	</div>
</aside>

<style>
	aside {
		position: absolute;
		left: 12px;
		top: 12px;
		bottom: 12px;
		width: 248px;
		z-index: 3;
		display: flex;
		flex-direction: column;
	}
	aside.rail {
		width: 68px;
	}
	header {
		flex: none;
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 10px 8px 6px 16px;
	}
	.rail header {
		flex-direction: column;
		padding: 8px 0 4px;
	}
	.b6 {
		flex: 1;
		font-weight: 600;
	}
	.list {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 0 8px 8px;
	}
	.rail .list {
		padding: 0 6px 8px;
		scrollbar-width: none;
	}
	.day {
		padding: 8px 8px 4px;
	}
	.list button {
		display: grid;
		grid-template-columns: 44px minmax(0, 1fr);
		gap: 10px;
		align-items: center;
		width: 100%;
		padding: 6px 8px;
		border: 0;
		border-radius: 9px;
		background: none;
	}
	.rail .list button {
		grid-template-columns: 44px;
		padding: 6px;
	}
	.list button:hover {
		background: var(--glass-hover);
	}
	.list button[aria-current] {
		background: var(--sel);
	}
	.list button:focus-visible {
		outline-offset: -2px;
	}
	.pic {
		width: 44px;
		height: 44px;
		border-radius: 6px;
		overflow: hidden;
		display: grid;
		place-items: center;
		background: var(--glass-hover);
	}
	.what > * {
		display: block;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	b {
		font-weight: 600;
	}
</style>

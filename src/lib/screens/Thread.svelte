<script lang="ts">
	import Alert from 'lucide-svelte/icons/triangle-alert';
	import { app } from '$lib/app/state.svelte';
	import { clock, modelName, usd } from '$lib/app/format';
	import Hex from '$lib/ui/Hex.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import type { Card, Note, Version } from '$lib/types/engine';

	/** What was asked for, and every try with the notes about it. */
	let { card, tries, current, pick, readyOnly = false }: { card: Card; tries: Version[]; current: Version | undefined; pick: (v: Version) => void; readyOnly?: boolean } = $props();

	const made = $derived((current ?? card).options);
	const all = $derived(
		[...tries.map((v) => ({ at: v.created_at, v, note: null as Note | null })), ...card.notes.map((note) => ({ at: note.created_at, v: null, note }))].sort(
			(a, b) => Date.parse(a.at) - Date.parse(b.at)
		)
	);
	const says = (v: Version) => (v.kind === 'upscale' ? `Enlarged to ${v.options.size}` : v.ask === card.prompt ? 'The prompt as written' : v.ask);
	const before = $derived(current && tries.some((x) => x.state === 'ready' && x.number < current.number));
</script>

<section class="copy">
	<h2 class="lab"><span>Prompt</span><span>{modelName(app.snap?.models ?? [], made.model)}, {made.size}, {made.shape}</span></h2>
	<p>{card.prompt || card.idea}</p>
	{#if card.guardrails.length}<p class="m rules">Guardrails: {card.guardrails.join('. ')}.</p>{/if}
</section>
{#if card.references.length}
	<section>
		<h2 class="lab">References</h2>
		<div class="refs">{#each card.references as r (r.id)}<span><Thumb path={r.thumb} alt={r.name} /></span>{/each}</div>
	</section>
{/if}
{#if all.length}
	<section>
		<h2 class="lab"><span>{card.notes.length ? 'Tries and notes' : 'Tries'}</span>{#if before}<span>Hold V for the one before</span>{/if}</h2>
		<div class="tries" role="group" aria-label="Tries">
			{#each all as { v, note } (v?.id ?? note?.id)}
				{#if v}
					<button aria-current={v.id === current?.id ? 'true' : undefined} disabled={readyOnly && v.state !== 'ready'} onclick={() => pick(v)}>
						<span class="pic">
							{#if v.state === 'making'}<Hex size={18} />{:else if v.state === 'ready'}<Thumb path={v.thumb} />{:else}<Alert size={16} strokeWidth={1.75} />{/if}
						</span>
						<span>
							<span class="t small n"><b>Try {v.number}</b><span>{clock(v.created_at)}{v.cost > 0 ? `, ${usd(v.cost)}` : ''}</span></span>
							<span class="says">{says(v)}</span>
							{#if v.state === 'making'}<span class="small m">Being made</span>
							{:else if v.state === 'failed'}<span class="small bad">Failed</span>
							{:else if v.state === 'unclear'}<span class="small bad">No clear answer</span>{/if}
						</span>
					</button>
				{:else if note}
					<p class="note small copy"><b>{note.by.kind === 'you' ? 'You' : note.by.name}.</b> {note.text}</p>
				{/if}
			{/each}
		</div>
	</section>
{/if}

<style>
	section {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.lab {
		display: flex;
		justify-content: space-between;
		gap: 12px;
		font-size: 12px;
		line-height: 16px;
		font-weight: 400;
		color: var(--muted);
		padding-bottom: 4px;
	}
	.rules {
		padding-top: 6px;
	}
	.refs {
		display: flex;
		flex-wrap: wrap;
		gap: 6px;
	}
	.refs span {
		width: 56px;
		height: 34px;
		border-radius: 5px;
		overflow: hidden;
	}
	.tries {
		display: grid;
		gap: 2px;
		margin: 0 -8px;
	}
	button {
		display: grid;
		grid-template-columns: 72px minmax(0, 1fr);
		gap: 10px;
		align-items: start;
		padding: 8px;
		border: 0;
		border-radius: 9px;
		background: none;
		width: 100%;
	}
	button:hover:not(:disabled) {
		background: var(--glass-hover);
	}
	button[aria-current] {
		background: var(--sel);
	}
	.pic {
		height: 42px;
		border-radius: 5px;
		overflow: hidden;
		display: grid;
		place-items: center;
		background: var(--glass-hover);
		color: var(--muted);
	}
	.t {
		display: flex;
		justify-content: space-between;
		gap: 8px;
		color: var(--muted);
	}
	b {
		font-weight: 600;
		color: var(--text);
	}
	.says {
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 3;
		line-clamp: 3;
		overflow: hidden;
	}
	.note {
		padding: 2px 8px 6px 90px;
		color: var(--muted);
	}
	@media (max-width: 1100px) {
		button {
			grid-template-columns: 54px minmax(0, 1fr);
			gap: 8px;
		}
		.pic {
			height: 34px;
		}
		.note {
			padding-left: 70px;
		}
	}
</style>

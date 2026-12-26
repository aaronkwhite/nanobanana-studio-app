<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import Check from 'lucide-svelte/icons/check';
	import { app } from '$lib/app/state.svelte';
	import { pickFolder } from '$lib/app/backend';
	import { fileName, pics } from '$lib/app/format';
	import { ms } from '$lib/ui/motion';
	import Seg from '$lib/ui/Seg.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import type { FileType } from '$lib/types/engine';

	const { name: title, items } = app.exporting!;
	let chosen = $state(items.map((x) => x.v.id));
	let kind = $state<FileType>('as_made');
	let name = $state(title);
	/** Null is Downloads. */
	let folder = $state<string | null>(null);
	let busy = $state(false);
	let box: HTMLElement;
	const back = document.activeElement as HTMLElement | null;

	const picked = $derived(items.filter((x) => chosen.includes(x.v.id)));
	const place = $derived(folder ? (folder.split('/').filter(Boolean).at(-1) ?? folder) : 'Downloads');
	const ending = (path: string | null) => ({ as_made: path?.split('.').pop() ?? '', png: 'png', jpeg: 'jpg' })[kind];
	const files = $derived(picked.map((x, i) => `${fileName(name)}${picked.length > 1 ? ` ${i + 1}` : ''}.${ending(x.v.path)}`));

	onMount(() => box.focus({ preventScroll: true }));
	function shut() {
		app.exporting = null;
		tick().then(() => back?.focus({ preventScroll: true }));
	}
	const flip = (id: string) => (chosen = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);
	async function change() {
		folder = (await pickFolder()) ?? folder;
	}
	async function send(e: SubmitEvent) {
		e.preventDefault();
		if (!picked.length || busy) return;
		busy = true;
		const saved = await app.run<string[]>('export_pictures', { version_ids: picked.map((x) => x.v.id), name, kind, folder });
		busy = false;
		if (!saved) return;
		shut();
		app.done(saved.length > 1 ? `${pics(saved.length)} saved to ${place}` : `Saved to ${place}`, saved[0]);
	}
	function keys(e: KeyboardEvent) {
		if (app.settings) return;
		if (e.key === 'Escape') return shut();
		if (e.key !== 'Tab') return;
		const all = [...box.querySelectorAll<HTMLElement>('button:not(:disabled), input')];
		const i = all.indexOf(document.activeElement as HTMLElement);
		e.preventDefault();
		all[e.shiftKey ? (i > 0 ? i : all.length) - 1 : (i + 1) % all.length]?.focus();
	}
</script>

<svelte:window onkeydown={keys} />

<div class="veil" inert={app.settings} transition:fade={{ duration: ms(160) }}>
	<div
		class="sheet glass float"
		role="dialog"
		aria-modal="true"
		aria-labelledby="export"
		tabindex="-1"
		bind:this={box}
		in:fly={{ y: 10, duration: ms(200), easing: cubicOut }}
	>
		<form onsubmit={send}>
			<div class="line">
				<h1 id="export">Export {title}</h1>
				{#if items.length > 1}
					<button type="button" class="b q sm" onclick={() => (chosen = chosen.length ? [] : items.map((x) => x.v.id))}>{chosen.length ? 'Select none' : 'Select all'}</button>
				{/if}
			</div>
			<div class="grid" role="group" aria-label="Pictures to export">
				{#each items as { v, label } (v.id)}
					{@const on = chosen.includes(v.id)}
					<button type="button" aria-pressed={on} aria-label={label} title={label} onclick={() => flip(v.id)}>
						<span class="pic"><Thumb path={v.thumb} />{#if on}<i><Check size={13} strokeWidth={2.5} /></i>{/if}</span>
						<span class="small label">{label}</span>
					</button>
				{/each}
			</div>
			<div class="field type">
				<span>File type</span>
				<Seg label="File type" value={kind} options={[['as_made', 'As made'], ['png', 'PNG'], ['jpeg', 'JPEG']]} pick={(x) => (kind = x)} />
			</div>
			<label class="field">
				<span>File name</span>
				<input type="text" bind:value={name} />
				<span class="m small files">{files.length ? files.slice(0, 3).join(', ') + (files.length > 3 ? `, and ${files.length - 3} more` : '') : 'Choose a picture first.'}</span>
			</label>
			<div class="field">
				<span>Folder</span>
				<div class="line"><span class="place" title={folder ?? 'Downloads'}>{place}</span><button type="button" class="b sm" aria-label="Change folder" onclick={change}>Change</button></div>
			</div>
			<div class="foot">
				<button type="button" class="b" onclick={shut}>Cancel</button>
				<button class="b p" disabled={!picked.length || busy}>{busy ? 'Exporting' : `Export ${pics(picked.length)}`}</button>
			</div>
		</form>
	</div>
</div>

<style>
	.veil {
		position: fixed;
		inset: 0;
		z-index: 50;
		background: rgb(0 0 0 / 0.28);
		display: grid;
		place-items: center;
		padding: 20px;
	}
	.sheet {
		width: 560px;
		max-width: 100%;
		max-height: calc(100vh - 40px);
		overflow: auto;
		background: var(--glass-strong);
		border-radius: 16px;
		padding: 22px;
		outline: none;
	}
	form {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		gap: 18px;
	}
	h1 {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(3, minmax(0, 1fr));
		gap: 10px;
		max-height: 272px;
		overflow: auto;
		/* Room for the line around a chosen picture */
		margin: -4px;
		padding: 4px;
	}
	.grid button {
		border: 0;
		padding: 0;
		background: none;
		border-radius: 8px;
		min-width: 0;
	}
	.pic {
		position: relative;
		display: block;
		aspect-ratio: 16/9;
		border-radius: 8px;
		overflow: hidden;
		background: var(--stage);
		box-shadow: 0 0 0 1px var(--line);
	}
	[aria-pressed='true'] .pic {
		box-shadow: 0 0 0 2px var(--text);
	}
	[aria-pressed='false'] .pic :global(img) {
		opacity: 0.55;
	}
	i {
		position: absolute;
		right: 6px;
		top: 6px;
		width: 20px;
		height: 20px;
		border-radius: 50%;
		background: var(--yellow);
		color: var(--on-yellow);
		display: grid;
		place-items: center;
	}
	.label {
		display: block;
		padding-top: 6px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.type :global(.seg) {
		display: flex;
		width: 100%;
	}
	.type :global(.seg button) {
		flex: 1;
	}
	.files,
	.place {
		min-width: 0;
		overflow-wrap: anywhere;
	}
	.foot {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
		border-top: 1px solid var(--glass-edge);
		padding-top: 16px;
	}
</style>

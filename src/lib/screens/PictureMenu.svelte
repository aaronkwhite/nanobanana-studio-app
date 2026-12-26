<script lang="ts">
	import { onMount } from 'svelte';
	import { app } from '$lib/app/state.svelte';
	import { pictureKey } from '$lib/ui/picture';
	import type { Card, Version } from '$lib/types/engine';

	/** What a right click on a picture opens. */
	let { x, y, card, v }: { x: number; y: number; card: Card; v: Version } = $props();

	let el: HTMLElement;
	const back = document.activeElement as HTMLElement | null;
	onMount(() => {
		el.showPopover?.();
		el.style.left = `${Math.max(8, Math.min(x, innerWidth - el.offsetWidth - 8))}px`;
		el.style.top = `${Math.max(8, Math.min(y, innerHeight - el.offsetHeight - 8))}px`;
		el.focus({ preventScroll: true });
	});
	function close() {
		app.menuFor = null;
		back?.focus({ preventScroll: true });
	}
	/** A press beside the menu only closes it, as everywhere on the Mac. */
	function outside(e: PointerEvent) {
		if (el.contains(e.target as Node)) return;
		app.menuFor = null;
		if (e.button || e.ctrlKey) return;
		const stop = new AbortController();
		const on = { capture: true, signal: stop.signal };
		addEventListener('click', (c) => (stop.abort(), c.preventDefault(), c.stopPropagation()), on);
		addEventListener('pointerdown', () => stop.abort(), on);
	}
	const pick = (act: () => void) => () => (close(), act());
	function keys(e: KeyboardEvent) {
		e.stopPropagation();
		if (e.key === 'Escape' || e.key === 'Tab') {
			e.preventDefault();
			return close();
		}
		if (e.metaKey) {
			if (pictureKey(e, card, v)) close();
			return;
		}
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
		e.preventDefault();
		const all = [...el.querySelectorAll('button')];
		const at = all.indexOf(document.activeElement as HTMLButtonElement);
		all[e.key === 'ArrowDown' ? (at + 1) % all.length : (at < 1 ? all.length : at) - 1].focus();
	}
</script>

<svelte:window
	onpointerdowncapture={outside}
	onresize={() => (app.menuFor = null)}
	onblur={() => (app.menuFor = null)}
	onwheel={() => (app.menuFor = null)}
/>

<div class="glass float" popover="manual" role="menu" tabindex="-1" aria-label="Picture, {card.name}" bind:this={el} onkeydown={keys} oncontextmenu={(e) => e.preventDefault()}>
	<button role="menuitem" onclick={pick(() => app.download(v, card.name))}>Download<span class="m">⌘S</span></button>
	<button role="menuitem" onclick={pick(() => app.copy(v))}>Copy<span class="m">⌘C</span></button>
	<button role="menuitem" onclick={pick(() => app.exportCard(card))}>Export<span class="m">⌘E</span></button>
	<hr />
	<button role="menuitem" onclick={pick(() => app.useAsReference(v.id))}>Use as reference</button>
	{#if !app.open}<button role="menuitem" onclick={pick(() => app.openTry(card, v))}>Open large</button>{/if}
	<button role="menuitem" onclick={pick(() => app.run('show_in_finder', { version_id: v.id }))}>Show in Finder</button>
</div>

<style>
	div {
		position: fixed;
		inset: auto;
		margin: 0;
		border: 0;
		width: 224px;
		padding: 5px;
		border-radius: 11px;
		background: var(--glass-strong);
		color: var(--text);
		outline: none;
	}
	button {
		display: flex;
		align-items: center;
		width: 100%;
		min-height: 32px;
		padding: 0 9px;
		border: 0;
		border-radius: 7px;
		background: none;
	}
	button:hover,
	button:focus-visible {
		background: var(--glass-hover);
	}
	button span {
		margin-left: auto;
	}
	hr {
		height: 1px;
		border: 0;
		margin: 4px 9px;
		background: var(--glass-edge);
	}
</style>

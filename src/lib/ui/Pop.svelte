<script lang="ts">
	import type { Snippet } from 'svelte';
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { app } from '$lib/app/state.svelte';
	import { ms } from './motion';

	let {
		label,
		value = '',
		trigger,
		children,
		up = false,
		end = false,
		width = 210,
		button = 'chip'
	}: {
		label: string;
		/** What is chosen now, read out after the label. */
		value?: string;
		trigger: Snippet;
		children: Snippet<[() => void]>;
		up?: boolean;
		end?: boolean;
		width?: number;
		button?: string;
	} = $props();

	let open = $state(false);
	let root: HTMLElement;
	let toggle: HTMLButtonElement;
	const close = () => {
		open = false;
		toggle?.focus({ preventScroll: true });
	};

	/* It would stay above Settings, which can open from the keyboard. */
	$effect(() => {
		if (app.settings) open = false;
	});

	/** Opens above everything, next to its button, on the side that has room. */
	function place(node: HTMLElement) {
		node.showPopover?.();
		const r = toggle.getBoundingClientRect();
		const below = innerHeight - r.bottom - 14;
		const above = r.top - 14;
		const high = up ? above >= node.offsetHeight || above > below : below < node.offsetHeight && above > below;
		node.style.left = `${Math.max(8, Math.min(end ? r.right - width : r.left, innerWidth - width - 8))}px`;
		node.style[high ? 'bottom' : 'top'] = `${high ? innerHeight - r.top + 6 : r.bottom + 6}px`;
		node.style.maxHeight = `${high ? above : below}px`;
	}

	function keys(e: KeyboardEvent) {
		if (!open) return;
		if (e.key === 'Escape') {
			e.stopPropagation();
			return close();
		}
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
		if ((e.target as HTMLElement).matches('input, textarea')) return;
		const all = [...root.querySelectorAll<HTMLElement>('.pop button:not(:disabled)')];
		if (!all.length) return;
		e.preventDefault();
		const at = all.indexOf(document.activeElement as HTMLElement);
		all[(at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length].focus();
	}
</script>

<svelte:window
	onpointerdown={(e) => {
		if (open && !root.contains(e.target as Node)) open = false;
	}}
	onresize={() => (open = false)}
	onscrollcapture={(e) => {
		if (open && !root.contains(e.target as Node)) open = false;
	}}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<span
	class="wrap"
	bind:this={root}
	onkeydown={keys}
	onfocusout={(e) => {
		if (e.relatedTarget && !root.contains(e.relatedTarget as Node)) open = false;
	}}
>
	<button
		bind:this={toggle}
		type="button"
		class={button}
		aria-haspopup="true"
		aria-expanded={open}
		aria-label={value ? `${label}, ${value}` : label}
		title={label}
		onclick={() => (open = !open)}
	>
		{@render trigger()}
	</button>
	{#if open}
		<div
			class="pop glass float"
			popover="manual"
			use:place
			style:width="{width}px"
			role="group"
			aria-label={label}
			transition:fly={{ y: up ? 6 : -6, duration: ms(160), easing: cubicOut }}
		>
			{@render children(close)}
		</div>
	{/if}
</span>

<style>
	.wrap {
		position: relative;
		display: inline-flex;
	}
	.pop {
		position: fixed;
		inset: auto;
		margin: 0;
		border: 0;
		overflow: auto;
		padding: 5px;
		display: grid;
		gap: 1px;
		border-radius: 11px;
		background: var(--glass-strong);
		color: var(--text);
	}
	.pop :global(.op) {
		display: flex;
		align-items: center;
		gap: 9px;
		min-height: 32px;
		padding: 0 9px;
		border: 0;
		border-radius: 7px;
		background: none;
		width: 100%;
	}
	.pop :global(.op .m) {
		margin-left: auto;
		font-weight: 400;
	}
	.pop :global(.op:hover),
	.pop :global(.op:focus-visible) {
		background: var(--glass-hover);
	}
	.pop :global(.op[aria-pressed='true']) {
		background: var(--sel);
		font-weight: 600;
	}
	.pop :global(.op:disabled) {
		color: var(--muted);
		background: none;
	}
</style>

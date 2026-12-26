<script lang="ts">
	import Check from 'lucide-svelte/icons/check';
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { app } from '$lib/app/state.svelte';
	import { ms } from '$lib/ui/motion';

	let el = $state<HTMLElement>();
	/* Remembered while the message leaves, so it goes back the way it came. */
	let last = false;
	const done = $derived.by(() => (app.message ? (last = !!app.message.done) : last));
	$effect(() => {
		const id = app.message?.id;
		if (!id) return;
		let t = setTimeout(function end() {
			const reading = el?.matches(':hover') || el?.contains(document.activeElement);
			if (!reading) app.message = null;
			/* The engine stops holding soon after this, so Undo never outlives it. */
			else if (app.message?.undo) app.message = { id, text: app.message.text };
			else t = setTimeout(end, 1000);
		}, 6000);
		return () => clearTimeout(t);
	});
</script>

<div class="sr" role="status">{app.message?.text ?? ''}</div>
{#if app.message}
	<div class="msg float" class:glass={done} class:done bind:this={el} transition:fly={{ y: done ? -8 : 8, duration: ms(180), easing: cubicOut }}>
		{#if done}<Check size={16} strokeWidth={1.75} />{/if}
		<span aria-hidden="true">{app.message.text}</span>
		{#if app.message.undo}<button class="b sm" onclick={app.message.undo}>Undo</button>{/if}
		{#if app.message.path}
			{@const path = app.message.path}
			<button class="b sm" onclick={() => app.run('show_saved', { path })}>Show in Finder</button>
		{/if}
	</div>
{/if}

<style>
	.msg {
		--ring: #fff;
		position: fixed;
		left: 50%;
		bottom: 20px;
		translate: -50% 0;
		z-index: 60;
		max-width: min(640px, calc(100vw - 40px));
		background: var(--note);
		-webkit-backdrop-filter: blur(24px) saturate(1.5);
		backdrop-filter: blur(24px) saturate(1.5);
		color: #f5f5f5;
		border-radius: 10px;
		padding: 7px 14px;
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.msg:has(button) {
		padding: 6px 6px 6px 14px;
	}
	/* Under the top bar, clear of the prompt and next to the picture it is about */
	.msg.done {
		--ring: var(--text);
		top: 66px;
		bottom: auto;
		gap: 10px;
		background: var(--glass-strong);
		color: var(--text);
		border-radius: 11px;
	}
	.msg:not(.done) .b {
		background: none;
		border-color: #6a6a6a;
	}
	.msg:not(.done) .b:hover {
		background: #4a4a4a;
	}
</style>

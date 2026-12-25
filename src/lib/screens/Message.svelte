<script lang="ts">
	import { fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { app } from '$lib/app/state.svelte';
	import { ms } from '$lib/ui/motion';

	let el = $state<HTMLElement>();
	$effect(() => {
		const id = app.message?.id;
		if (!id) return;
		let t = setTimeout(function done() {
			const reading = el?.matches(':hover') || el?.contains(document.activeElement);
			if (!reading) app.message = null;
			/* The engine stops holding soon after this, so Undo never outlives it. */
			else if (app.message?.undo) app.message = { id, text: app.message.text };
			else t = setTimeout(done, 1000);
		}, 6000);
		return () => clearTimeout(t);
	});
</script>

<div class="sr" role="status">{app.message?.text ?? ''}</div>
{#if app.message}
	<div class="msg float" bind:this={el} transition:fly={{ y: 8, duration: ms(180), easing: cubicOut }}>
		<span aria-hidden="true">{app.message.text}</span>
		{#if app.message.undo}<button class="b sm" onclick={app.message.undo}>Undo</button>{/if}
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
	.b {
		background: none;
		border-color: #6a6a6a;
	}
	.b:hover {
		background: #4a4a4a;
	}
</style>

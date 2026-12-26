<script lang="ts">
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';
	import { app } from '$lib/app/state.svelte';
	import { inApp } from '$lib/app/backend';
	import { ms } from '$lib/ui/motion';
	import { keepFocus } from '$lib/ui/focus';
	import TopBar from '$lib/screens/TopBar.svelte';
	import Create from '$lib/screens/Create.svelte';
	import Board from '$lib/screens/Board.svelte';
	import Workflows from '$lib/screens/Workflows.svelte';
	import Settings from '$lib/screens/Settings.svelte';
	import Large from '$lib/screens/Large.svelte';
	import NewJob from '$lib/screens/NewJob.svelte';
	import Export from '$lib/screens/Export.svelte';
	import PictureMenu from '$lib/screens/PictureMenu.svelte';
	import Message from '$lib/screens/Message.svelte';

	onMount(() => {
		app.start().then(() => app.focusPrompt());
		return keepFocus();
	});

	function keys(e: KeyboardEvent) {
		const typing = (e.target as HTMLElement).matches?.('textarea, input');
		if (e.metaKey && e.key === 'z' && !e.shiftKey && !typing) {
			e.preventDefault();
			app.undo();
		}
		/* In the built app these come from the menu bar. */
		if (!inApp && e.ctrlKey) {
			const id = { 1: 'create', 2: 'board', 3: 'workflows', ',': 'settings', n: 'new_picture' }[e.key];
			if (id) app.menu(id);
		}
	}
</script>

<svelte:window onkeydown={keys} />

{#if app.snap}
	<div class="win" inert={!!app.open || app.newJob || app.settings || !!app.exporting}>
		<TopBar />
		{#key app.screen}
			<main data-home="[data-prompt], h1" in:fade={{ duration: ms(120) }}>
				{#if app.screen === 'create'}<Create />
				{:else if app.screen === 'board'}<Board />
				{:else}<Workflows />{/if}
			</main>
		{/key}
	</div>
	{#if app.open}<Large />{/if}
	{#if app.newJob}<NewJob />{/if}
	{#if app.exporting}<Export />{/if}
	{#if app.settings}<Settings />{/if}
	{#if app.menuFor}{#key app.menuFor}<PictureMenu {...app.menuFor} />{/key}{/if}
	{#if app.dragging}
		<div class="drop" transition:fade={{ duration: ms(120) }}><p class="glass float">Drop to use as reference</p></div>
	{/if}
{:else if app.problem}
	<div class="stop">
		<h1>Nana Studio could not start</h1>
		<p class="copy">{app.problem}</p>
	</div>
{/if}
<Message />
{#if import.meta.env.DEV}
	{#await import('$lib/dev/TestBar.svelte') then { default: TestBar }}<TestBar />{/await}
{/if}

<style>
	.win {
		height: 100vh;
		overflow: clip;
		display: flex;
		flex-direction: column;
		background: var(--bg);
	}
	main {
		flex: 1;
		min-width: 0;
		min-height: 0;
		display: flex;
		flex-direction: column;
	}
	.drop {
		position: fixed;
		inset: 0;
		z-index: 70;
		display: grid;
		place-items: center;
		background: rgb(0 0 0 / 0.25);
	}
	.drop p {
		padding: 14px 20px;
		font-weight: 600;
		font-size: 15px;
	}
	.stop {
		height: 100vh;
		display: grid;
		place-content: center;
		justify-items: center;
		gap: 8px;
		background: var(--bg);
	}
</style>

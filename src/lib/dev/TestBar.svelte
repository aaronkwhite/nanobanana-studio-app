<script lang="ts">
	// Only while developing: switches the sample data and shows things that are hard to reach by hand.
	import { app } from '$lib/app/state.svelte';
	import { inApp } from '$lib/app/backend';
	import { SCENES } from './mock';

	const query = new URLSearchParams(location.search);
	const scene = query.get('test') ?? (inApp ? '' : 'all');
	const theme = query.get('theme') ?? 'auto';
	const go = (key: string, value: string) => {
		value ? query.set(key, value) : query.delete(key);
		location.search = query.toString();
	};
	function open(id: string) {
		const job = app.sessions.find((j) => j.cards[0]?.id === id);
		if (job) app.openSession(job);
		else app.freshPicture();
	}
	function drop() {
		app.dragging = true;
		setTimeout(() => (app.dragging = false), 3000);
	}
</script>

<details hidden={!!app.open}>
	<summary>{scene ? 'Test data' : 'Real data'}</summary>
	<div>
		<label>Data
			<select value={scene} onchange={(e) => go('test', e.currentTarget.value)}>
				{#if inApp}<option value="">Real data</option>{/if}
				{#each Object.entries(SCENES) as [id, name] (id)}<option value={id}>{name}</option>{/each}
			</select>
		</label>
		{#if scene}
			<label>Look
				<select value={theme} onchange={(e) => go('theme', e.currentTarget.value)}>
					<option value="auto">Same as the Mac</option><option value="light">Light</option><option value="dark">Dark</option>
				</select>
			</label>
		{/if}
		{#if scene && app.sessions.length}
			<label>Picture on Create
				<select value={app.create.cardId ?? ''} onchange={(e) => open(e.currentTarget.value)}>
					<option value="">None</option>
					{#each app.sessions as j (j.id)}<option value={j.cards[0]?.id}>{j.name}</option>{/each}
				</select>
			</label>
		{/if}
		<button onclick={() => app.say('Copied')}>Show a message</button>
		<button onclick={() => app.say('Approved 3 pictures', () => (app.message = null))}>Show a message with Undo</button>
		<button onclick={drop}>Show dragging a picture in</button>
	</div>
</details>

<style>
	details {
		position: fixed;
		left: calc(50% - 82px);
		top: 13px;
		z-index: 90;
		width: 164px;
		font-size: 12px;
		color: #fff;
		background: #5b2bd9;
		border-radius: 8px;
	}
	summary {
		padding: 5px 10px;
		cursor: default;
	}
	div {
		display: grid;
		gap: 8px;
		padding: 4px 10px 10px;
	}
	label {
		display: grid;
		gap: 2px;
	}
	select,
	button {
		font: inherit;
		color: #111;
		background: #fff;
		border: 0;
		border-radius: 5px;
		padding: 4px 6px;
		text-align: left;
	}
</style>

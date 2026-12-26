<script lang="ts">
	import { onDestroy } from 'svelte';
	import { app } from '$lib/app/state.svelte';
	import { call } from '$lib/app/backend';
	import { code, reason } from '$lib/app/format';

	let { done = () => {} }: { done?: () => void } = $props();
	let key = $state('');
	let busy = $state(false);
	let wrong = $state('');
	/** Pictures at Google can only be collected with the key that sent them. */
	let sure = $state(false);
	let gone = false;
	onDestroy(() => (gone = true));

	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!key.trim() || busy) return;
		busy = true;
		wrong = '';
		try {
			await call('save_key', { key: key.trim(), confirm: sure });
			key = '';
			sure = false;
			await app.reload();
			done();
			app.focusPrompt();
		} catch (err) {
			wrong = reason(err);
			if (gone) app.say(wrong);
			sure = code(err) === 'batch_running';
		}
		busy = false;
	}
</script>

<form onsubmit={save}>
	<label class="field">
		<span>Your Google key</span>
		<input type="password" autocomplete="off" spellcheck="false" placeholder="Paste it here" bind:value={key} />
	</label>
	{#if wrong}<p class="bad" role="alert">{wrong}</p>{/if}
	<p class="m">Kept in your Mac’s Keychain. Agents never see it. Google charges you directly for what you make.</p>
	<div class="acts">
		<button type="button" class="b" onclick={() => app.run('open_link', { which: 'get_key' })}>Get a key from Google</button>
		<button class="b p" disabled={!key.trim() || busy}>{busy ? 'Checking' : sure ? 'Save it anyway' : 'Save key'}</button>
	</div>
</form>

<style>
	form {
		width: 100%;
		max-width: 460px;
		margin: 0 auto;
		display: grid;
		gap: 12px;
	}
	input {
		height: 40px;
	}
	.acts {
		display: flex;
		justify-content: space-between;
	}
</style>

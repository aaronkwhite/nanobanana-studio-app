<script lang="ts">
	import { onMount } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import X from 'lucide-svelte/icons/x';
	import { app, type SettingsPage } from '$lib/app/state.svelte';
	import { appVersion, call, pickFolder } from '$lib/app/backend';
	import { amount, clock, code, reason, usd } from '$lib/app/format';
	import { ms } from '$lib/ui/motion';
	import Mark from '$lib/ui/Mark.svelte';
	import Seg from '$lib/ui/Seg.svelte';
	import Switch from '$lib/ui/Switch.svelte';
	import KeyForm from './KeyForm.svelte';
	import type { ConnectPreview, Permission, Permissions, Settings } from '$lib/types/engine';

	const PAGES: SettingsPage[] = ['General', 'Google', 'Agents', 'Limits', 'Notifications'];
	const s = $derived(app.snap!.settings);
	const models = $derived(app.snap!.models);
	const PERMS: [keyof Permissions, string][] = [
		['look', 'Look at pictures and leave notes'],
		['make', 'Make, change or retry a picture'],
		['start', 'Start a job or send a batch'],
		['approve', 'Approve pictures'],
		['edit_workflow', 'Change a workflow you made']
	];
	const PRESETS: Record<string, Permission[]> = {
		Careful: ['allow', 'ask', 'ask', 'never', 'never'],
		Balanced: ['allow', 'allow', 'allow', 'ask', 'ask'],
		'Hands-off': ['allow', 'allow', 'allow', 'allow', 'allow']
	};
	const preset = $derived(
		Object.keys(PRESETS).find((k) => PRESETS[k].every((p, i) => p === s.permissions[PERMS[i][0]])) ?? null
	);
	let replacing = $state(false);
	let tested = $state('');
	let removing = $state('');
	let preview = $state<(ConnectPreview & { id: string }) | null>(null);
	let busy = $state('');
	let version = $state('');
	let fine = $state(false);
	let box: HTMLElement;
	/** Where the press began, so choosing text and letting go outside does not close it. */
	let pressed: EventTarget | null = null;

	onMount(() => {
		box.focus({ preventScroll: true });
		appVersion().then((v) => (version = v));
	});
	function keys(e: KeyboardEvent) {
		if (e.isComposing) return;
		if (e.key === 'Escape') return void app.closeSettings();
		if (e.key !== 'Tab') return;
		const all = [...box.querySelectorAll<HTMLElement>('button:not(:disabled), input, textarea, select')];
		const i = all.indexOf(document.activeElement as HTMLElement);
		e.preventDefault();
		all[e.shiftKey ? (i > 0 ? i : all.length) - 1 : (i + 1) % all.length]?.focus();
	}

	const set = (c: Partial<Settings> | ((s: Settings) => Partial<Settings>)) => app.saveSettings(typeof c === 'function' ? c : () => c);
	const money = (k: keyof Settings['limits']) => async (e: Event) => {
		const el = e.currentTarget as HTMLInputElement;
		const n = amount(el.value);
		if (n === null) app.say('That is not an amount, so the limit stays as it was. Write it like 2.50.');
		else await set((s) => ({ limits: { ...s.limits, [k]: n } }));
		el.value = `$${s.limits[k].toFixed(2)}`;
	};
	async function test() {
		tested = 'Checking';
		try {
			await call('test_key');
			tested = 'The key works.';
			app.reload();
		} catch (e) {
			tested = reason(e);
		}
	}
	async function removeKey(confirm: boolean) {
		try {
			await call('delete_key', { confirm });
			removing = tested = '';
			await app.reload();
		} catch (e) {
			if (code(e) === 'batch_running') removing = reason(e);
			else app.say(reason(e));
		}
	}
	async function look(id: string) {
		if (preview?.id === id) return void (preview = null);
		const p = await app.run<ConnectPreview>('connect_preview', { id });
		if (p) preview = { ...p, id };
	}
	async function connect(id: string) {
		busy = id;
		const name = app.snap?.agents.find((a) => a.id === id)?.name;
		const restart = preview?.restart_needed;
		await app.run('connect_agent', { id });
		busy = '';
		if (!app.snap?.agents.find((a) => a.id === id)?.connected) return;
		preview = null;
		app.say(`${name} is connected.${restart ? ' Restart it to finish.' : ''}`);
	}
</script>

{#snippet row(title: string, note: string, control: import('svelte').Snippet)}
	<div class="row"><span><b>{title}</b>{#if note}<br /><span class="m">{note}</span>{/if}</span>{@render control()}</div>
{/snippet}

<svelte:window onkeydown={keys} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (Escape does the same) -->
<div
	class="veil"
	transition:fade={{ duration: ms(160) }}
	onpointerdown={(e) => (pressed = e.target)}
	onclick={(e) => e.target === e.currentTarget && pressed === e.currentTarget && app.closeSettings()}
>
<div class="sheet glass float" role="dialog" aria-modal="true" aria-labelledby="settings" tabindex="-1" data-home="h1" bind:this={box} in:fly={{ y: 10, duration: ms(200), easing: cubicOut }}>
<div class="list" role="group" aria-label="Settings pages">
	<h1 id="settings">Settings</h1>
	{#each PAGES as p (p)}<button class="pick" aria-pressed={app.page === p} onclick={() => (app.page = p)}>{p}</button>{/each}
</div>
<div class="side">
<div class="head">
	<h2 class="big">{app.page}</h2>
	<button class="b q ic" aria-label="Close settings" title="Close" onclick={() => app.closeSettings()}><X size={18} strokeWidth={1.75} /></button>
</div>
{#key app.page}
<div class="scroll">
	<div class="page">
		{#if app.page === 'General'}
			<section>
				<h2 class="big">App</h2>
				{#snippet look1()}<Seg label="Appearance" value={s.appearance} options={[['auto', 'Match this Mac'], ['light', 'Light'], ['dark', 'Dark']]} pick={(v) => set({ appearance: v })} />{/snippet}
				{@render row('Appearance', '', look1)}
				{#snippet folder()}<button class="b" onclick={async () => { const f = await pickFolder(); if (f) set({ image_folder: f }); }}>Change</button>{/snippet}
				{@render row('Picture folder', s.image_folder, folder)}
				{#snippet keys()}<Switch label="Single-key shortcuts" on={s.shortcuts} set={(v) => set({ shortcuts: v })} />{/snippet}
				{@render row('Single-key shortcuts', 'A approves, R rejects, F changes, N adds a note', keys)}
			</section>
			<section>
				<h2 class="big">New pictures start with</h2>
				{#snippet model()}<select class="short" aria-label="Model" value={s.defaults.model} onchange={(e) => set((s) => ({ defaults: { ...s.defaults, model: (e.target as HTMLSelectElement).value } }))}>{#each models as m (m.id)}<option value={m.id}>{m.name}</option>{/each}</select>{/snippet}
				{@render row('Model', '', model)}
				{#snippet size()}<Seg label="Size" value={s.defaults.size} options={[['1K', '1K'], ['2K', '2K'], ['4K', '4K']]} pick={(v) => set((s) => ({ defaults: { ...s.defaults, size: v } }))} />{/snippet}
				{@render row('Size', '', size)}
				{#snippet shape()}<select class="short" aria-label="Shape" value={s.defaults.shape} onchange={(e) => set((s) => ({ defaults: { ...s.defaults, shape: (e.target as HTMLSelectElement).value } }))}>{#each models.find((m) => m.id === s.defaults.model)?.shapes ?? [] as x (x)}<option>{x}</option>{/each}</select>{/snippet}
				{@render row('Shape', '', shape)}
				{#snippet when()}<Seg label="When" value={s.defaults.when} options={[['now', 'Now'], ['batch', 'Batch']]} pick={(v) => set((s) => ({ defaults: { ...s.defaults, when: v } }))} />{/snippet}
				{@render row('When', 'Batch costs half and can take a day', when)}
				{#snippet rules()}<textarea class="rules" rows="3" aria-label="Guardrails" placeholder="No text" value={s.default_guardrails.join('\n')} onchange={(e) => set({ default_guardrails: e.currentTarget.value.split('\n').map((x) => x.trim()).filter(Boolean) })}></textarea>{/snippet}
				{@render row('Guardrails', 'One on each line. Added to every prompt. Google may not always follow them.', rules)}
			</section>
			<section>
				<h2 class="big">About</h2>
				<div class="row"><Mark size={36} /><span class="grow"><b>Nana Studio</b><br /><span class="m">Version {version}, made by Aaron K. White</span></span></div>
				{#snippet coffee()}<button class="b" onclick={() => app.run('open_link', { which: 'coffee' })}>Buy Me a Coffee</button>{/snippet}
				{@render row('Support the project', 'Enjoying Nana Studio? Buy me a coffee.', coffee)}
				{#snippet more()}<button class="b" aria-expanded={fine} onclick={() => (fine = !fine)}>{fine ? 'Show less' : 'Read it all'}</button>{/snippet}
				{@render row('The fine print', 'Nana Studio is independent and not connected with Google. What you make is subject to Google’s usage policies.', more)}
				{#if fine}
					<div class="fine m copy">
						<p>Nana Studio is an independent product created by Aaron K. White. It is not affiliated with, endorsed by, sponsored by, or in any way officially connected with Google LLC, Alphabet Inc., or any of their subsidiaries or affiliates.</p>
						<p>Google, Gemini, and Google AI Studio are trademarks or registered trademarks of Google LLC. This application uses the Google Gemini API under Google’s standard API Terms of Service. All generated content is subject to Google’s usage policies.</p>
						<p>Image generation results are produced by Google’s Gemini model. The developer of this application makes no guarantees regarding output quality, availability, or content safety. Users are responsible for their use of generated content and compliance with applicable laws.</p>
					</div>
				{/if}
			</section>
		{:else if app.page === 'Google'}
			<section>
				<h2 class="big">Google key</h2>
				<p class="m">Kept in your Mac’s Keychain. Agents cannot read it.</p>
				{#if app.snap!.key.has_key}
					{#snippet acts()}<span class="acts"><button class="b" onclick={test}>Test</button><button class="b" onclick={() => (replacing = !replacing)}>Replace</button><button class="b" onclick={() => removeKey(false)}>Remove</button></span>{/snippet}
					{@render row('Key saved', tested || (app.snap!.key.last_worked ? `Last worked at ${clock(app.snap!.key.last_worked)}` : 'Not used yet'), acts)}
				{/if}
				<p class="sr" role="status">{tested}</p>
				{#if removing}
					<div class="pad warn" role="alert">
						<p>{removing}</p>
						<span class="acts"><button class="b" onclick={() => (removing = '')}>Keep the key</button><button class="b" onclick={() => removeKey(true)}>Remove it anyway</button></span>
					</div>
				{/if}
				{#if replacing || !app.snap!.key.has_key}<div class="pad"><KeyForm done={() => (replacing = false)} /></div>{/if}
			</section>
			<section>
				<h2 class="big">Spending at Google</h2>
				<p class="m">Use a separate Google project for this app, so its cap covers only this. The cap can take about 10 minutes to act.</p>
				{#snippet cap()}<button class="b" onclick={() => app.run('open_link', { which: 'spending_cap' })}>Open in Google</button>{/snippet}
				{@render row('Project spending cap', '', cap)}
			</section>
		{:else if app.page === 'Agents'}
			<section>
				<h2 class="big">Agent access</h2>
				{#snippet on()}<Switch label="Agent access" on={s.agents_enabled} set={(v) => set({ agents_enabled: v })} />{/snippet}
				{@render row('Let agents on this Mac use Nana Studio', 'They ask for pictures, Nano Banana makes them. Off stops every agent at once. Work already at Google still finishes.', on)}
			</section>
			{#if s.agents_enabled}
				<section>
					<h2 class="big">Agents on this Mac</h2>
					<p class="m">You see the exact change before it is made. Agents on the web cannot reach this app.</p>
					{#each [...app.snap!.agents].sort((a, b) => +b.connected - +a.connected || +b.installed - +a.installed) as a (a.id)}
						<div class="agent" data-home="button">
						<div class="row">
							<span
								><b>{a.name}</b><br /><span class="m"
									>{a.connected ? (a.last_active ? `Last active ${clock(a.last_active)}` : 'Connected, not used yet. Restart it, then ask it for a picture.') : a.id === 'other' ? 'Anything else that speaks MCP' : a.installed ? 'Ready to connect' : 'Not found on this Mac'}</span
								></span
							>
							{#if a.connected}
								<button class="b" aria-label="Disconnect {a.name}" onclick={() => app.run('disconnect_agent', { id: a.id })}>Disconnect</button>
							{:else}
								<button class="b" aria-label="Connect {a.name}" aria-expanded={preview?.id === a.id} disabled={!a.installed && a.id !== 'other'} onclick={() => look(a.id)}>Connect</button>
							{/if}
						</div>
						{#if preview?.id === a.id}
							<div class="preview">
								{#if preview.path}<p>This is added to <span class="copy">{preview.path}</span>. Nothing else in the file changes.</p>{/if}
								<pre class="copy">{preview.change}</pre>
								{#if preview.note}<p class="m">{preview.note}</p>{/if}
								<div class="acts">
									<button class="b" onclick={() => (preview = null)}>Cancel</button>
									<button class="b p" disabled={busy === a.id} onclick={() => connect(a.id)}>{a.id === 'other' ? 'Done' : 'Add it'}</button>
								</div>
							</div>
						{/if}
						</div>
					{/each}
				</section>
				<section>
					<div class="line">
						<h2 class="big">What agents can do</h2>
						<Seg label="Preset" value={preset} options={Object.keys(PRESETS).map((k) => [k, k] as [string, string])} pick={(k) => set({ permissions: Object.fromEntries(PERMS.map(([id], i) => [id, PRESETS[k][i]])) as unknown as Permissions })} />
					</div>
					<p class="m">Ask means the work waits on the board until you say yes. A workflow can be stricter.</p>
					{#each PERMS as [k, label] (k)}
						<div class="row">
							<span><b>{label}</b></span>
							<Seg {label} value={k === 'look' && s.permissions.look === 'ask' ? 'never' : s.permissions[k]} options={k === 'look' ? [['allow', 'Allow'], ['never', 'Never']] : [['allow', 'Allow'], ['ask', 'Ask'], ['never', 'Never']]} pick={(v) => set((s) => ({ permissions: { ...s.permissions, [k]: v } }))} />
						</div>
					{/each}
					<p class="m pad">Agents can never delete jobs, see your key, or change these settings.</p>
				</section>
			{/if}
		{:else if app.page === 'Limits'}
			<section>
				<h2 class="big">Spending limits</h2>
				<p class="m">Estimated by this app and checked before anything is sent. Google sends the real bill.</p>
				{#each [['agent_start', 'One start by an agent', 'Above this, it has to ask you'], ['agents_day', 'All agents, each day', `After this, agents wait for you. ${usd(app.snap!.spend.agents_today)} today`], ['everyone_day', 'Everyone, each day', `After this, nothing is sent unless you say go ahead. ${usd(app.snap!.spend.today)} today`]] as const as [k, label, note] (k)}
					<div class="row"><span><b>{label}</b><br /><span class="m">{note}</span></span><input type="text" inputmode="decimal" class="n money" aria-label={label} value="${s.limits[k].toFixed(2)}" onchange={money(k)} /></div>
				{/each}
			</section>
		{:else}
			<section>
				<h2 class="big">Tell me when</h2>
				<p class="m">One message for each job, never one for each picture.</p>
				{#each [['needs_you', 'A job needs you'], ['agent_asks', 'An agent asks for permission'], ['finished', 'A job is finished'], ['limit', 'A limit is reached']] as const as [k, label] (k)}
					<div class="row"><span><b>{label}</b></span><Switch {label} on={s.notify[k]} set={(v) => set((s) => ({ notify: { ...s.notify, [k]: v } }))} /></div>
				{/each}
			</section>
		{/if}
	</div>
</div>
{/key}
</div>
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
		width: 820px;
		max-width: 100%;
		height: min(640px, calc(100vh - 40px));
		display: grid;
		grid-template-columns: 176px minmax(0, 1fr);
		grid-template-rows: minmax(0, 1fr);
		overflow: hidden;
		background: var(--glass-strong);
		border-radius: 16px;
		outline: none;
	}
	.side {
		display: flex;
		flex-direction: column;
		min-height: 0;
	}
	.head {
		flex: none;
		height: 52px;
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 0 12px 0 28px;
		border-bottom: 1px solid var(--glass-edge);
	}
	.list {
		padding: 20px 10px;
		border-right: 1px solid var(--glass-edge);
		overflow: auto;
	}
	.list h1 {
		font-size: 13px;
		line-height: 18px;
		letter-spacing: 0;
		padding: 0 10px 10px;
	}
	.scroll {
		flex: 1;
		min-height: 0;
		overflow: auto;
		padding: 18px 28px 28px;
	}
	.page {
		display: grid;
		gap: 30px;
	}
	section > .m {
		padding-top: 2px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 16px;
		padding: 10px 0;
		border-bottom: 1px solid var(--glass-edge);
		min-height: 52px;
	}
	.row > span:first-child,
	.grow {
		flex: 1;
		min-width: 0;
		overflow-wrap: anywhere;
	}
	b {
		font-weight: 600;
	}
	.short {
		width: 180px;
	}
	.rules {
		width: 280px;
	}
	.money {
		width: 88px;
		text-align: right;
	}
	.fine {
		display: grid;
		gap: 10px;
		padding-top: 12px;
	}
	.acts {
		display: flex;
		gap: 6px;
		justify-content: flex-end;
	}
	.pad {
		padding-top: 16px;
	}
	.agent {
		display: contents;
	}
	.warn {
		display: grid;
		gap: 10px;
	}
	.pad :global(form) {
		margin: 0;
	}
	.preview {
		display: grid;
		gap: 10px;
		padding: 14px;
		margin: 10px 0;
		background: var(--canvas);
		border-radius: 10px;
	}
	pre {
		margin: 0;
		padding: 12px;
		border-radius: 7px;
		background: var(--card);
		box-shadow: 0 0 0 1px var(--line);
		font: 12px/18px ui-monospace, 'SF Mono', Menlo, monospace;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		max-height: 260px;
		overflow: auto;
	}
</style>

<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { fade, fly } from 'svelte/transition';
	import { cubicOut } from 'svelte/easing';
	import { app } from '$lib/app/state.svelte';
	import { call } from '$lib/app/backend';
	import { about, pics, reason, STEPS } from '$lib/app/format';
	import { ms } from '$lib/ui/motion';
	import Seg from '$lib/ui/Seg.svelte';
	import type { Estimate, Job, StartRequest, When } from '$lib/types/engine';

	const workflows = $derived(app.snap?.workflows ?? []);
	let flow = $state(app.flow || (app.snap?.workflows[0]?.id ?? ''));
	let when = $state<When | null>(null);
	let model = $state('');
	let est = $state<Estimate | null>(null);
	/** Whether the cost shown belongs to what is chosen now. */
	let current = $state(false);
	let wrong = $state('');
	let busy = $state(false);
	let box: HTMLElement;
	const back = document.activeElement as HTMLElement | null;

	const chosen = $derived(workflows.find((w) => w.id === flow));
	const own = $derived(
		(chosen?.steps ?? []).flatMap((s) => (s.kind === 'generate' ? [s.options.when] : s.kind === 'upscale' ? [s.when] : []))
	);
	const same = $derived(own.length && own.every((x) => x === own[0]) ? own[0] : null);
	const ideas = $derived(app.ideas.split('\n').map((x) => x.trim()).filter(Boolean));
	const request = (start: boolean): StartRequest => ({
		name: null,
		workflow_id: flow,
		ideas,
		when: when ?? null,
		model: model || null,
		start
	});

	$effect(() => {
		const r = request(false);
		current = false;
		if (!r.ideas.length) return void ((est = null), (wrong = ''));
		let late = false;
		const t = setTimeout(async () => {
			try {
				const e = await call<Estimate>('estimate', { request: r });
				if (!late) ((est = e), (wrong = ''), (current = true));
			} catch (e) {
				if (!late) wrong = reason(e);
			}
		}, 120);
		return () => {
			late = true;
			clearTimeout(t);
		};
	});
	onMount(() => box.querySelector('textarea')?.focus());

	function shut() {
		app.newJob = false;
		tick().then(() => back?.focus({ preventScroll: true }));
	}
	async function add(start: boolean) {
		if (!ideas.length || busy || (start && !current)) return;
		if (start && !app.snap?.key.has_key) {
			return app.openSettings('Google');
		}
		busy = true;
		const job = await app.run<Job>('start_job', { request: request(start) });
		busy = false;
		if (!job) return;
		app.ideas = '';
		app.go('board');
		shut();
		app.say(start ? 'Job started' : 'Added to To do');
	}
	function keys(e: KeyboardEvent) {
		if (app.settings) return;
		if (e.key === 'Escape') return shut();
		if (e.metaKey && e.key === 'Enter' && !e.repeat) return void add(true);
		if (e.key !== 'Tab') return;
		const all = [...box.querySelectorAll<HTMLElement>('button:not(:disabled), textarea, select')];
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
		aria-labelledby="newjob"
		bind:this={box}
		in:fly={{ y: 10, duration: ms(200), easing: cubicOut }}
	>
		<h1 id="newjob">New job</h1>
		<label class="field">
			<span>What should be made? One picture on each line.</span>
			<textarea rows="7" placeholder={'A red canoe at first light\nThe same canoe in the rain'} bind:value={app.ideas}></textarea>
		</label>
		<div class="two">
			<label class="field"
				><span>Workflow</span><select bind:value={flow}
					>{#each workflows as w (w.id)}<option value={w.id}>{w.name}</option>{/each}</select
				></label
			>
			<label class="field"
				><span>Model</span><select bind:value={model}
					><option value="">As the workflow has it</option>{#each app.snap?.models ?? [] as m (m.id)}<option value={m.id}>{m.name}</option
						>{/each}</select
				></label
			>
		</div>
		{#if chosen}<p class="m steps">{chosen.steps.map((s, i) => (i ? STEPS[s.kind].toLowerCase() : STEPS[s.kind])).join(', then ')}.</p>{/if}
		<div class="field">
			<span>When</span>
			<Seg label="When" value={when ?? same} options={[['now', 'Now'], ['batch', 'Batch, half price']]} pick={(x) => (when = x)} />
			<p class="m">
				{(when ?? same) === 'batch'
					? 'Google usually takes a few hours, a day at most.'
					: (when ?? same) === 'now'
						? 'Made right away, at full price.'
						: 'This workflow mixes the two.'}
			</p>
		</div>
		<div class="sum" role="status" class:old={!!est && !current}>
			{#if wrong}<p class="bad" role="alert">{wrong}</p>
			{:else if est}
				<p class="line"><span>{pics(est.pictures)}</span><span class="n">{about(est.until_approval)}</span></p>
				{#if est.if_all_approved > est.until_approval}
					<p class="line"><span>If you approve them all</span><b class="n">{about(est.if_all_approved)}</b></p>
				{/if}
			{:else}<p class="m">The cost shows here before anything is sent.</p>{/if}
		</div>
		<div class="foot">
			<button class="b" onclick={shut}>Cancel</button>
			<span></span>
			<button class="b" disabled={!ideas.length || busy} onclick={() => add(false)}>Add to To do</button>
			<button class="b p" disabled={!current || busy} onclick={() => add(true)}>Start now</button>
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
		width: 560px;
		max-width: 100%;
		max-height: calc(100vh - 40px);
		overflow: auto;
		background: var(--glass-strong);
		border-radius: 16px;
		padding: 22px;
		display: grid;
		gap: 16px;
	}
	.steps {
		margin-top: -8px;
	}
	.sum.old {
		opacity: 0.5;
	}
	.sum {
		display: grid;
		gap: 6px;
		border-top: 1px solid var(--glass-edge);
		padding-top: 14px;
		min-height: 57px;
	}
	b {
		font-weight: 600;
	}
	.foot {
		display: flex;
		gap: 8px;
	}
	.foot span {
		flex: 1;
	}
</style>

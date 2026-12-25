<script module lang="ts">
	import type { Workflow } from '$lib/types/engine';

	/* Kept while another screen is open, so unsaved changes are still here afterwards. */
	const kept = $state<{ id: string; at: number; draft: Workflow | null; base: string }>({ id: '', at: 0, draft: null, base: '' });
</script>

<script lang="ts">
	import Folder from 'lucide-svelte/icons/folder';
	import Up from 'lucide-svelte/icons/chevron-up';
	import Down from 'lucide-svelte/icons/chevron-down';
	import Plus from 'lucide-svelte/icons/plus';
	import { tick, untrack } from 'svelte';
	import { app } from '$lib/app/state.svelte';
	import { about, currentOf, modelName, pics, stepCost, STEPS, who } from '$lib/app/format';
	import { pickFolder } from '$lib/app/backend';
	import Seg from '$lib/ui/Seg.svelte';
	import Pop from '$lib/ui/Pop.svelte';
	import Thumb from '$lib/ui/Thumb.svelte';
	import Sure from '$lib/ui/Sure.svelte';
	import type { Column, Job, Step, StepKind } from '$lib/types/engine';

	const list = $derived(app.snap?.workflows ?? []);
	const models = $derived(app.snap?.models ?? []);
	const saved = $derived(list.find((w) => w.id === kept.id));
	const dirty = $derived(!!kept.draft && (!kept.draft.id || JSON.stringify(kept.draft) !== kept.base));
	const locked = $derived(!!kept.draft?.built_in);
	const step = $derived(kept.draft?.steps[kept.at]);

	/* Follows the saved copy until something here is changed. */
	$effect(() => {
		const s = saved;
		untrack(() => {
			if (dirty) return;
			if (s) load(s);
			else if (list[0]) ((kept.id = list[0].id), (kept.at = 0));
		});
	});

	function load(w: Workflow) {
		kept.draft = structuredClone(w);
		kept.base = JSON.stringify(w);
	}

	/** Where each kind of step happens on the Board. */
	const LANES: [Column, string, StepKind][] = [
		['todo', 'To do', 'write_prompts'],
		['making', 'Making', 'generate'],
		['needs_you', 'Needs you', 'approve'],
		['enlarging', 'Enlarging', 'upscale'],
		['done', 'Done', 'export']
	];
	const line = (s: Step) =>
		s.kind === 'write_prompts'
			? `${s.per_idea} prompt${s.per_idea > 1 ? 's' : ''} for each idea`
			: s.kind === 'generate'
				? `${modelName(models, s.options.model)}, ${s.options.size}, ${s.options.shape}.${s.options.when === 'batch' ? ' Sent as a batch.' : ''}`
				: s.kind === 'approve'
					? s.person_only
						? 'Only a person can approve'
						: 'You, or an agent you allow in Settings'
					: s.kind === 'upscale'
						? `To ${s.size}.${s.when === 'batch' ? ' Sent as a batch.' : ''}`
						: `${(s.folder ?? app.snap?.settings.image_folder ?? '').split('/').pop()}, named “${s.name_pattern}”`;
	const cost = (s: Step) => stepCost(models, s);
	const total = (list: Step[]) => list.reduce((a, s) => a + (cost(s) ?? 0), 0);
	/** What one picture costs until you see it, and until it is finished. */
	const sum = $derived.by(() => {
		const all = kept.draft?.steps ?? [];
		const stop = all.findIndex((s, i) => s.kind === 'approve' && all.slice(0, i).some((x) => x.kind === 'generate'));
		const whole = total(all);
		const first = stop < 0 ? whole : total(all.slice(0, stop));
		return whole - first < 0.001 ? `One picture costs ${about(whole)}.` : `One picture costs ${about(first)} to see, and ${about(whole)} if you keep it.`;
	});
	const jobsOn = (id: string) => (id ? app.board.filter((j) => j.workflow_id === id && j.column !== 'done') : []);
	const on = $derived(jobsOn(kept.draft?.id ?? ''));
	const about1 = (w: Workflow) => {
		const n = jobsOn(w.id).length;
		return `${w.steps.length} step${w.steps.length === 1 ? '' : 's'}${w.built_in ? ', built in' : w.made_by.kind === 'agent' ? `, by ${w.made_by.name}` : ''}${n ? `, ${n} job${n === 1 ? '' : 's'} on it` : ''}`;
	};
	const doing = (j: Job) => `${LANES.find((l) => l[0] === j.column)![1]}, ${j.column === 'making' ? `${j.made} of ${j.total}` : pics(j.total)}`;
	async function show(j: Job) {
		app.go('board');
		await tick();
		const el = document.querySelector<HTMLElement>(`[data-job="${j.id}"]`);
		el?.scrollIntoView({ block: 'center' });
		el?.querySelector('button')?.focus();
	}
	const blank = (k: StepKind): Step =>
		({
			write_prompts: { kind: k, instructions: 'Describe one photograph of the idea. Name the light, the angle and the background.', per_idea: 1 },
			generate: { kind: k, guardrails: [], options: { ...app.snap!.settings.defaults }, references: [] },
			approve: { kind: k, person_only: false },
			upscale: { kind: k, size: '4K', when: 'batch' },
			export: { kind: k, folder: null, name_pattern: '{number} {name}' }
		})[k] as Step;

	function choose(w: Workflow) {
		if (dirty) return app.say('Save or undo your changes first.');
		kept.id = w.id;
		kept.at = 0;
	}
	function add(k: StepKind) {
		if (!kept.draft) return;
		if (k === 'write_prompts') (kept.draft.steps.unshift(blank(k)), (kept.at = 0));
		else {
			const end = kept.draft.steps.findIndex((s) => s.kind === 'export');
			const i = end < 0 || k === 'export' ? kept.draft.steps.length : end;
			kept.draft.steps.splice(i, 0, blank(k));
			kept.at = i;
		}
	}
	function move(by: number) {
		if (!kept.draft?.steps[kept.at + by]) return;
		const [s] = kept.draft.steps.splice(kept.at, 1);
		kept.draft.steps.splice(kept.at + by, 0, s);
		kept.at += by;
	}
	function fresh() {
		if (dirty) return app.say('Save or undo your changes first.');
		kept.id = '';
		kept.at = 0;
		kept.draft = { id: '', name: 'New workflow', description: '', steps: [blank('generate'), blank('approve')], built_in: false, made_by: { kind: 'you' }, updated_at: '' };
	}
	async function save() {
		if (!kept.draft) return;
		const w = await app.run<Workflow>('save_workflow', { workflow: $state.snapshot(kept.draft) });
		if (!w) return;
		load(w);
		kept.id = w.id;
		app.say('Workflow saved');
	}
	function undo() {
		if (saved) load(saved);
		else {
			kept.draft = null;
			kept.id = list[0]?.id ?? '';
		}
		kept.at = 0;
	}
	async function duplicate() {
		const w = await app.run<Workflow>('duplicate_workflow', { workflow_id: kept.id });
		if (w) kept.id = w.id;
	}
	async function remove() {
		if ((await app.run('delete_workflow', { workflow_id: kept.id })) === undefined) return;
		kept.draft = null;
		kept.id = list[0]?.id ?? '';
		kept.at = 0;
	}
	/** A built-in step as words, because nothing in it can be changed. */
	const facts = (s: Step): [string, string][] =>
		s.kind === 'write_prompts'
			? [['Instructions', s.instructions || 'None beyond the app’s own'], ['Prompts for each idea', String(s.per_idea)]]
			: s.kind === 'generate'
				? [
						['Guardrails', s.guardrails.join('\n') || 'None'],
						['Model', modelName(models, s.options.model)],
						['Size', s.options.size],
						['Shape', s.options.shape],
						['When', s.options.when === 'now' ? 'Now' : 'Batch, half price']
					]
				: s.kind === 'approve'
					? [['Who can approve', s.person_only ? 'Only a person' : 'Whoever your agent settings allow']]
					: s.kind === 'upscale'
						? [['Size', s.size], ['When', s.when === 'now' ? 'Now' : 'Batch, half price']]
						: [['Folder', s.folder ?? app.snap?.settings.image_folder ?? ''], ['File name', s.name_pattern]];
	const sizes = (upscale = false) => (upscale ? ['2K', '4K'] : ['1K', '2K', '4K']);
</script>

<div class="flow" data-home=".title, .pick">
	<div class="list">
		<div class="line head">
			<h1>Workflows</h1>
			<button class="b sm" aria-label="New workflow" onclick={fresh}><Plus size={16} strokeWidth={1.75} />New</button>
		</div>
		{#each list as w (w.id)}
			<button class="pick" aria-current={w.id === kept.draft?.id ? 'true' : undefined} onclick={() => choose(w)}><b>{w.name}</b><span class="small m n">{about1(w)}</span></button>
		{/each}
		{#if kept.draft && !kept.draft.id}<button class="pick" aria-current="true"><b>{kept.draft.name}</b><span class="small m">Not saved yet</span></button>{/if}
	</div>
	{#if kept.draft}
		<div class="mid" data-home=".title, [aria-current]">
			<div class="top">
				<div class="names">
					{#if locked}
						<h2 class="big">{kept.draft.name}</h2>
						<p class="m">{kept.draft.description}</p>
					{:else}
						<input type="text" class="title" aria-label="Name" bind:value={kept.draft.name} />
						<input type="text" aria-label="What it does" placeholder="What it does, in a sentence" bind:value={kept.draft.description} />
					{/if}
				</div>
				<div class="acts">
					{#if dirty}
						<button class="b" onclick={undo}>Undo changes</button>
						<button class="b p" onclick={save}>Save</button>
					{:else}
						{#if !locked}
							<Pop label="Delete workflow" end width={216} button="b">
								{#snippet trigger()}Delete{/snippet}
								{#snippet children(close)}<Sure asked label="Delete" text="Jobs already started keep their own copy." {close} act={remove} />{/snippet}
							</Pop>
						{/if}
						<button class="b" onclick={duplicate}>{locked ? 'Duplicate to change it' : 'Duplicate'}</button>
						<button class="b p" onclick={() => app.startJob(kept.id)}>Start a job with this</button>
					{/if}
				</div>
			</div>
			<ol class="track">
				{#each LANES as [id, label, k] (id)}
					<li>
						<h3>{label}</h3>
						{#each kept.draft.steps as s, i (i)}
							{#if s.kind === k}
								<button class="step" aria-current={i === kept.at ? 'true' : undefined} onclick={() => (kept.at = i)}>
									<b class="line">{STEPS[s.kind]}<span class="m n num" title="Step {i + 1}">{i + 1}</span></b>
									<span class="m">{line(s)}</span>
									<span class="n cost">{cost(s) == null ? 'Free' : about(cost(s)!)}</span>
								</button>
							{/if}
						{/each}
						{#if !kept.draft.steps.some((s) => s.kind === k)}
							{#if locked}<p class="m none">No step</p>
							{:else}<button class="add" aria-label="Add a step: {STEPS[k]}" onclick={() => add(k)}><Plus size={16} strokeWidth={1.75} />{STEPS[k]}</button>{/if}
						{:else if k === 'approve' && !locked}
							<button class="add slim" aria-label="Add another approval" onclick={() => add(k)}><Plus size={16} strokeWidth={1.75} />Another</button>
						{/if}
					</li>
				{/each}
			</ol>
			<p class="m n">{sum} Prices are estimates.</p>
		{#if step && locked}
			<div class="edit">
				<h2 class="big">{STEPS[step.kind]}</h2>
				<dl>
					{#each facts(step) as [k, text] (k)}<div><dt>{k}</dt><dd>{text}</dd></div>{/each}
				</dl>
			</div>
		{:else if step}
			<div class="edit">
				<div class="line">
					<h2 class="big">{STEPS[step.kind]}</h2>
						<span class="pair" data-home="button:not(:disabled)">
							<button class="b sm ic" aria-label="Move up" disabled={kept.at === 0 || kept.draft.steps[kept.at - 1].kind === 'write_prompts'} onclick={() => move(-1)}><Up size={16} strokeWidth={1.75} /></button>
							<button class="b sm ic" aria-label="Move down" disabled={kept.at === kept.draft.steps.length - 1 || step.kind === 'write_prompts'} onclick={() => move(1)}><Down size={16} strokeWidth={1.75} /></button>
						</span>
				</div>
				{#if step.kind === 'write_prompts'}
					<label class="field"><span>Instructions</span><textarea rows="6" bind:value={step.instructions}></textarea></label>
					<label class="field"
						><span>Prompts for each idea</span><select bind:value={step.per_idea}
							>{#each [1, 2, 3, 4, 5, 6, 7, 8] as n (n)}<option value={n}>{n}</option>{/each}</select
						></label
					>
				{:else if step.kind === 'generate'}
					<label class="field"
						><span>Guardrails, one on each line</span><textarea
							rows="4"
							placeholder="No text"
							value={step.guardrails.join('\n')}
							oninput={(e) => (step.guardrails = e.currentTarget.value.split('\n').map((x) => x.trimStart()).filter(Boolean))}
						></textarea></label
					>
					<label class="field"
						><span>Model</span><select bind:value={step.options.model}>{#each models as m (m.id)}<option value={m.id}>{m.name}</option>{/each}</select></label
					>
					<div class="two">
						<label class="field"><span>Size</span><select bind:value={step.options.size}>{#each sizes() as s (s)}<option>{s}</option>{/each}</select></label>
						<label class="field"
							><span>Shape</span><select bind:value={step.options.shape}
								>{#each models.find((m) => m.id === step.options.model)?.shapes ?? [] as s (s)}<option>{s}</option>{/each}</select
							></label
						>
					</div>
					<div class="field"><span>When</span><Seg label="When" value={step.options.when} options={[['now', 'Now'], ['batch', 'Batch, half price']]} pick={(v) => (step.options.when = v)} /></div>
				{:else if step.kind === 'approve'}
					<div class="field">
						<span>Who can approve</span>
						<Seg label="Who can approve" value={step.person_only ? 'person' : 'follow'} options={[['follow', 'My agent settings'], ['person', 'Only a person']]} pick={(v) => (step.person_only = v === 'person')} />
						<p class="m">Nothing after this step is made until a picture is approved.</p>
					</div>
				{:else if step.kind === 'upscale'}
					<label class="field"><span>Size</span><select bind:value={step.size}>{#each sizes(true) as s (s)}<option>{s}</option>{/each}</select></label>
					<div class="field"><span>When</span><Seg label="When" value={step.when} options={[['now', 'Now'], ['batch', 'Batch, half price']]} pick={(v) => (step.when = v)} /></div>
				{:else}
					<div class="field">
						<span>Folder</span>
						<button class="b path" onclick={async () => { const f = await pickFolder(); if (f && step.kind === 'export') step.folder = f; }}
							><Folder size={16} strokeWidth={1.75} /><span>{step.folder ?? app.snap?.settings.image_folder}</span></button
						>
						{#if step.folder}<button class="b sm q" onclick={() => step.kind === 'export' && (step.folder = null)}>Use the usual folder</button>{/if}
					</div>
					<label class="field"><span>File name</span><input type="text" bind:value={step.name_pattern} /><span class="m">{'{number}, {name}, {job} and {date} are filled in.'}</span></label>
				{/if}
				{#if step.kind !== 'generate'}
					<button class="b sm fit" onclick={() => { kept.draft!.steps.splice(kept.at, 1); kept.at = Math.max(0, kept.at - 1); }}>Remove this step</button>
				{/if}
			</div>
		{/if}
			{#if on.length}
				<section class="on">
					<h2 class="big">Jobs on it now</h2>
					{#each on as j (j.id)}
						{@const c = j.cards.find((c) => currentOf(c)?.thumb)}
						<div class="job">
							<span class="pic">{#if c}<Thumb path={currentOf(c)?.thumb} />{/if}</span>
							<span class="what"><b>{j.name}</b><span class="m small">Started by {who(j.started_by)}</span></span>
							<span class="m n">{doing(j)}</span>
							<button class="b sm q" aria-label="Show {j.name} on the Board" onclick={() => show(j)}>Show on Board</button>
						</div>
					{/each}
				</section>
			{/if}
		</div>
	{/if}
</div>

<style>
	.flow {
		flex: 1;
		min-height: 0;
		display: grid;
		grid-template-columns: 272px minmax(0, 1fr);
	}
	.flow > * {
		min-width: 0;
		overflow: auto;
	}
	.list {
		padding: 10px 8px;
		border-right: 1px solid var(--line);
	}
	.head {
		padding: 0 2px 10px 10px;
	}
	.head h1 {
		font-size: 13px;
		line-height: 18px;
		letter-spacing: 0;
	}
	.mid {
		padding: 20px 28px 32px;
		display: grid;
		gap: 16px;
		align-content: start;
	}
	.mid > :global(*) {
		min-width: 0;
	}
	.top {
		display: flex;
		align-items: flex-start;
		gap: 16px;
	}
	.names {
		flex: 1;
		min-width: 0;
		display: grid;
		gap: 6px;
	}
	.names h2 {
		font-size: 20px;
		line-height: 24px;
		letter-spacing: -0.01em;
	}
	.title {
		font-size: 15px;
		font-weight: 600;
	}
	.acts {
		display: flex;
		gap: 8px;
	}
	.track {
		list-style: none;
		margin: 0;
		padding: 0;
		display: grid;
		grid-template-columns: repeat(5, minmax(0, 1fr));
		gap: 10px;
	}
	.track li {
		display: flex;
		flex-direction: column;
		gap: 8px;
		padding: 10px 8px 8px;
		border-radius: 12px;
		background: var(--canvas);
		min-height: 158px;
	}
	.track h3 {
		padding: 0 6px;
	}
	.step {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 2px;
		padding: 10px 12px;
		border: 0;
		border-radius: 10px;
		background: var(--card);
		box-shadow: 0 0 0 1px var(--line);
		overflow-wrap: anywhere;
	}
	.step:hover {
		box-shadow: 0 0 0 1px var(--line-strong);
	}
	.step[aria-current] {
		box-shadow: 0 0 0 2px var(--text);
	}
	.num {
		font-weight: 400;
	}
	.cost {
		margin-top: auto;
		padding-top: 10px;
	}
	.none {
		padding: 2px 6px;
	}
	.add {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 6px;
		min-height: 44px;
		padding: 6px;
		border: 1px dashed var(--line-strong);
		border-radius: 10px;
		background: none;
		color: var(--muted);
		text-align: left;
	}
	.add.slim {
		min-height: 32px;
	}
	.add:hover {
		background: var(--glass-hover);
		color: var(--text);
	}
	b {
		font-weight: 600;
	}
	.on {
		max-width: 760px;
		padding-top: 12px;
	}
	.on h2 {
		padding-bottom: 8px;
	}
	.job {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 0;
		border-top: 1px solid var(--line);
	}
	.pic {
		width: 40px;
		height: 40px;
		flex: none;
		border-radius: 6px;
		overflow: hidden;
		background: var(--sunk);
	}
	.what {
		flex: 1;
		min-width: 0;
		display: grid;
	}
	.what > * {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.edit {
		max-width: 760px;
		padding-top: 12px;
		display: grid;
		gap: 16px;
		align-content: start;
	}
	dl,
	dd {
		margin: 0;
	}
	dl > div {
		display: grid;
		grid-template-columns: 150px minmax(0, 1fr);
		gap: 12px;
		padding: 9px 0;
		border-top: 1px solid var(--line);
	}
	dt {
		font-weight: 600;
	}
	dd {
		color: var(--muted);
		white-space: pre-line;
		overflow-wrap: anywhere;
	}
	.pair {
		display: flex;
		gap: 4px;
	}
	.path {
		justify-content: flex-start;
	}
	.path span {
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.fit {
		justify-self: start;
	}
	@media (max-width: 1100px) {
		.flow {
			grid-template-columns: 184px minmax(0, 1fr);
		}
		.mid {
			padding: 16px 16px 24px;
		}
		.top {
			flex-direction: column;
			align-items: stretch;
			gap: 12px;
		}
		.track {
			gap: 6px;
		}
		.track li {
			padding: 10px 5px 5px;
		}
		.step {
			padding: 9px;
		}
	}
</style>

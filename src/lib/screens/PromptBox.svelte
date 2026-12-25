<script lang="ts">
	import ImagePlus from 'lucide-svelte/icons/image-plus';
	import Hand from 'lucide-svelte/icons/hand';
	import X from 'lucide-svelte/icons/x';
	import Down from 'lucide-svelte/icons/chevron-down';
	import Again from 'lucide-svelte/icons/refresh-cw';
	import { app } from '$lib/app/state.svelte';
	import { fileUrl, pickImages } from '$lib/app/backend';
	import { modelName, price, ratio, repeatCost, usd } from '$lib/app/format';
	import Pop from '$lib/ui/Pop.svelte';
	import Seg from '$lib/ui/Seg.svelte';

	let { up = true }: { up?: boolean } = $props();
	const c = app.create;
	const models = $derived(app.snap?.models ?? []);
	const model = $derived(models.find((m) => m.id === c.options.model));
	const making = $derived(app.viewed?.state === 'making');
	const canChange = $derived(!!app.base);
	const changing = $derived(c.mode === 'change' && canChange);
	const empty = $derived(!(changing ? c.change : c.prompt).trim());
	const v = $derived(app.viewed);
	const same = $derived(app.session && !app.waiting && v?.state === 'ready' && v.kind === 'image' && !app.tries.some((x) => x.state === 'making') ? repeatCost(models, app.session, v) : null);
	const cost = (when: 'now' | 'batch') => price(models, { ...c.options, when }, app.sent);
	/** What the price covers, in words. */
	const why = $derived.by(() => {
		const along = [changing ? `try ${app.base?.number}` : '', c.references.length ? `${c.references.length} reference${c.references.length > 1 ? 's' : ''}` : ''].filter(Boolean);
		return `One ${c.options.size} picture${along.length ? `, with ${along.join(' and ')} sent along` : ''}. ${c.options.when === 'batch' ? 'A batch can take up to a day.' : 'Prices are estimates.'}`;
	});
	let rule = $state('');

	const box = (shape: string) => {
		const r = ratio(shape);
		return r > 1 ? `width:14px;height:${14 / r}px` : `height:14px;width:${14 * r}px`;
	};
	function addRule() {
		const r = rule.trim();
		if (r && !c.guardrails.includes(r)) c.guardrails = [...c.guardrails, r];
		rule = '';
	}
	function keys(e: KeyboardEvent) {
		if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
			e.preventDefault();
			if (!e.repeat) app.make();
		}
	}
</script>

<div class="fit"><div class="box glass float" data-home="[data-prompt]">
	<div class="top">
		{#each c.references as r (r.id)}
			<span class="ref">
				<img src={fileUrl(r.thumb)} alt="Reference: {r.name}" />
				<button
					aria-label="Remove this reference"
					onclick={() => (c.references = c.references.filter((x) => x.id !== r.id))}
					><X size={12} strokeWidth={2} /></button
				>
			</span>
		{/each}
		{#if changing}
			<textarea
				data-prompt
				rows="1"
				aria-label="What should change?"
				placeholder="What should change?"
				bind:value={c.change}
				onkeydown={keys}
			></textarea>
		{:else}
			<textarea
				data-prompt
				rows={up ? 2 : 3}
				aria-label="Prompt"
				placeholder="Describe the picture you want"
				bind:value={c.prompt}
				onkeydown={keys}
			></textarea>
		{/if}
	</div>
	<div class="row">
		{#if canChange}
			<Seg
				label="What to make"
				value={changing ? 'change' : 'new'}
				options={[
					['change', `Change try ${app.base?.number}`],
					['new', 'Edit prompt']
				]}
				pick={(v) => {
					c.mode = v;
					app.focusPrompt();
				}}
			/>
		{/if}
		<button class="chip" title="Add a reference picture" onclick={async () => app.addFiles(await pickImages())}>
			<ImagePlus size={16} strokeWidth={1.75} /><span class="wide">Reference</span>
		</button>
		<Pop label="Guardrails" value={String(c.guardrails.length)} {up} width={300}>
			{#snippet trigger()}<Hand size={16} strokeWidth={1.75} />{#if c.guardrails.length}<span>{c.guardrails.length}<span class="wide">&nbsp;guardrail{c.guardrails.length === 1 ? '' : 's'}</span></span>{:else}<span class="wide">Guardrails</span>{/if}<Down size={12} strokeWidth={2} />{/snippet}
			{#snippet children()}
				<div class="rules">
					<h3>Guardrails</h3>
					<p class="m">Added to every prompt. Google may not always follow them.</p>
					{#if c.guardrails.length}
						<div class="tags">
							{#each c.guardrails as g, i (i)}
								<span class="tag"
									>{g}<button
										aria-label="Remove {g}"
										onclick={() => (c.guardrails = c.guardrails.filter((_, x) => x !== i))}
										><X size={12} strokeWidth={2} /></button
									></span
								>
							{/each}
						</div>
					{/if}
					<input
						type="text"
						aria-label="Add a guardrail"
						placeholder="Add one, then press Return"
						bind:value={rule}
						onkeydown={(e) => e.key === 'Enter' && addRule()}
					/>
				</div>
			{/snippet}
		</Pop>
		<Pop label="Shape" value={c.options.shape} {up}>
			{#snippet trigger()}<i class="shape" style={box(c.options.shape)}></i>{c.options.shape}<Down size={12} strokeWidth={2} />{/snippet}
			{#snippet children(close)}
				{#each model?.shapes ?? [] as s (s)}
					<button class="op" aria-pressed={c.options.shape === s} onclick={() => ((c.options.shape = s), close())}
						><span class="hold"><i class="shape" style={box(s)}></i></span>{s}</button
					>
				{/each}
			{/snippet}
		</Pop>
		<Pop label="Size" value={c.options.size} {up}>
			{#snippet trigger()}{c.options.size}<Down size={12} strokeWidth={2} />{/snippet}
			{#snippet children(close)}
				{#each model?.prices ?? [] as p (p.size)}
					<button class="op" aria-pressed={c.options.size === p.size} onclick={() => ((c.options.size = p.size), close())}
						>{p.size}<span class="m n">{usd(price(models, { ...c.options, size: p.size }, app.sent) ?? 0)}</span></button
					>
				{/each}
			{/snippet}
		</Pop>
		<Pop label="Model" value={modelName(models, c.options.model)} {up} width={230}>
			{#snippet trigger()}{modelName(models, c.options.model)}<Down size={12} strokeWidth={2} />{/snippet}
			{#snippet children(close)}
				{#each models as m (m.id)}
					<button
						class="op"
						aria-pressed={c.options.model === m.id}
						onclick={() => {
							c.options.model = m.id;
							if (!m.prices.some((p) => p.size === c.options.size)) c.options.size = m.prices[0].size;
							if (!m.shapes.includes(c.options.shape)) c.options.shape = m.shapes[0];
							close();
						}}>{m.name}</button
					>
				{/each}
			{/snippet}
		</Pop>
	</div>
	<div class="row last">
		<p class="why small m n">{why}</p>
		<div class="when n" role="group" aria-label="When">
			<button aria-pressed={c.options.when === 'now'} onclick={() => (c.options.when = 'now')}>Now <span>{usd(cost('now') ?? 0)}</span></button>
			<button aria-pressed={c.options.when === 'batch'} title="Half price. Can take up to a day." onclick={() => (c.options.when = 'batch')}>Batch <span>{usd(cost('batch') ?? 0)}</span></button>
		</div>
		{#if same != null && app.session && v}
			<button class="b sm" title="The same words once more" onclick={(e) => e.detail < 2 && app.anotherTry(app.session!, v)}><Again size={14} strokeWidth={1.75} />Another try{v.options.when === 'batch' ? ' in a batch' : ''} <span class="n cost">{usd(same)}</span></button>
		{/if}
		<button class="b p" disabled={empty || c.sending || !!app.waiting || (changing && making)} onclick={() => app.make()}>
			{#if c.sending}Sending{:else}Make it{#if app.makeCost != null}<span class="n cost">{usd(app.makeCost)}</span>{/if}{/if}
		</button>
	</div>
</div></div>

<style>
	.fit {
		container-type: inline-size;
	}
	.box {
		width: 100%;
		max-width: 840px;
		margin: 0 auto;
		padding: 10px;
		display: grid;
		gap: 8px;
	}
	.box:focus-within {
		background: var(--glass-strong);
	}
	.top {
		display: flex;
		gap: 8px;
		align-items: flex-start;
		flex-wrap: wrap;
	}
	textarea {
		flex: 1 1 260px;
		min-width: 0;
		border: 0;
		padding: 5px 6px;
		font-size: 15px;
		line-height: 22px;
		background: none;
		outline: none;
		field-sizing: content;
		max-height: 154px;
	}
	.ref {
		position: relative;
		width: 52px;
		height: 36px;
		flex: none;
	}
	.ref img {
		width: 100%;
		height: 100%;
		object-fit: cover;
		border-radius: 7px;
		display: block;
	}
	.ref button {
		position: absolute;
		right: -5px;
		top: -5px;
		width: 20px;
		height: 20px;
		border-radius: 50%;
		border: 0;
		background: var(--text);
		color: var(--bg);
		display: grid;
		place-items: center;
		padding: 0;
		opacity: 0;
	}
	.ref:hover button,
	.ref button:focus-visible {
		opacity: 1;
	}
	.row {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
	}
	.last {
		border-top: 1px solid var(--glass-edge);
		padding-top: 10px;
	}
	.why {
		flex: 1;
		min-width: 0;
		padding-left: 6px;
	}
	.when {
		display: inline-flex;
		padding: 2px;
		gap: 2px;
		border-radius: 8px;
		background: var(--glass-hover);
	}
	.when button {
		height: 28px;
		padding: 0 10px;
		border: 0;
		border-radius: 6px;
		background: none;
		font-weight: 500;
		white-space: nowrap;
	}
	.when span {
		font-weight: 400;
	}
	.when button[aria-pressed='true'] {
		background: var(--raised);
		box-shadow: 0 0 0 1px var(--glass-edge);
	}
	.last .b.sm {
		height: 32px;
	}
	.cost {
		font-weight: 500;
	}
	.shape {
		display: inline-block;
		border: 1.5px solid currentColor;
		border-radius: 2px;
		flex: none;
	}
	.hold {
		width: 16px;
		display: grid;
		place-items: center;
	}
	.rules {
		display: grid;
		gap: 8px;
		padding: 8px;
	}
	.tags {
		display: flex;
		flex-wrap: wrap;
		gap: 5px;
	}
	.tag {
		display: inline-flex;
		align-items: center;
		gap: 2px;
		background: var(--glass-hover);
		border-radius: 6px;
		padding: 3px 3px 3px 8px;
	}
	.tag button {
		width: 20px;
		height: 20px;
		border: 0;
		border-radius: 4px;
		background: none;
		display: grid;
		place-items: center;
		padding: 0;
		color: var(--muted);
	}
	.tag button:hover {
		background: var(--sel);
		color: var(--text);
	}
	@container (max-width: 700px) {
		.wide,
		.why {
			display: none;
		}
		.row :global(.chip) {
			gap: 5px;
			padding: 0 7px;
		}
		.row :global(.chip .lucide-chevron-down) {
			display: none;
		}
		.last {
			justify-content: flex-end;
		}
	}
</style>

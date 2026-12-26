<script lang="ts" generics="T extends string">
	let {
		label,
		value,
		options,
		pick,
		disabled = false
	}: {
		label: string;
		value: T | null;
		options: [T, string][];
		pick: (v: T) => void;
		disabled?: boolean;
	} = $props();
</script>

<div class="seg" role="group" aria-label={label}>
	{#each options as [k, text] (k)}
		<button type="button" aria-pressed={value === k} {disabled} onclick={() => pick(k)}>{text}</button>
	{/each}
</div>

<style>
	.seg {
		display: inline-flex;
		background: var(--glass-hover);
		border-radius: 8px;
		padding: 2px;
		flex: none;
		justify-self: start;
	}
	button {
		border: 0;
		background: none;
		height: 28px;
		padding: 0 12px;
		text-align: center;
		border-radius: 6px;
		color: var(--text);
		white-space: nowrap;
	}
	button[aria-pressed='true'] {
		background: var(--raised);
		color: var(--text);
		font-weight: 600;
		box-shadow: 0 0 0 1px var(--glass-edge);
	}
</style>

<script lang="ts">
	let { label, on, set }: { label: string; on: boolean; set: (v: boolean) => void } = $props();
</script>

<button type="button" role="switch" aria-checked={on} aria-label={label} onclick={() => set(!on)}><i></i></button>

<style>
	button {
		position: relative;
		width: 38px;
		height: 22px;
		border-radius: 11px;
		border: 1px solid var(--line-strong);
		background: var(--sunk);
		padding: 2px;
		display: flex;
		flex: none;
	}
	/* A bigger place to click */
	button::before {
		content: '';
		position: absolute;
		inset: -5px;
	}
	i {
		width: 16px;
		height: 16px;
		border-radius: 50%;
		background: var(--line-strong);
		transition: transform 150ms var(--ease);
	}
	button[aria-checked='true'] {
		background: var(--text);
		border-color: var(--text);
	}
	button[aria-checked='true'] i {
		background: var(--bg);
		transform: translateX(16px);
	}
</style>

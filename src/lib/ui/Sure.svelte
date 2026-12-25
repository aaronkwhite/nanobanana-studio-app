<script lang="ts">
	/* Asks once more, inside a menu, before something that cannot simply be undone. */
	let {
		label,
		text,
		act,
		close,
		asked = false
	}: { label: string; text: string; act: () => void; close: () => void; asked?: boolean } = $props();
	// svelte-ignore state_referenced_locally
	let sure = $state(asked);
	const focus = (el: HTMLElement) => el.focus({ preventScroll: true });
</script>

{#if sure}
	<div class="sure">
		<p>{text}</p>
		<div>
			<button class="b sm" use:focus onclick={close}>Keep it</button>
			<button class="b sm" onclick={(e) => e.detail < 2 && (close(), act())}>{label}</button>
		</div>
	</div>
{:else}
	<button class="op" onclick={() => (sure = true)}>{label}</button>
{/if}

<style>
	.sure {
		display: grid;
		gap: 10px;
		padding: 7px;
		font-weight: 400;
		text-align: left;
		white-space: normal;
	}
	.sure div {
		display: flex;
		gap: 6px;
	}
	.sure .b {
		flex: 1;
	}
</style>

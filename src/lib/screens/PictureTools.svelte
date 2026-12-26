<script lang="ts">
	import Download from 'lucide-svelte/icons/download';
	import Copy from 'lucide-svelte/icons/copy';
	import Share from 'lucide-svelte/icons/share';
	import { app } from '$lib/app/state.svelte';
	import { pictureKey } from '$lib/ui/picture';
	import type { Card, Version } from '$lib/types/engine';

	/** Download, Copy and Export for the picture on screen, with their keys. `off` while something else is in front. */
	let { card, v, off = false, button = 'b' }: { card: Card; v: Version; off?: boolean; button?: string } = $props();
</script>

<svelte:window
	onkeydown={(e) => {
		if (!off && !app.exporting && !app.menuFor && !app.newJob && !app.settings) pictureKey(e, card, v);
	}}
/>

<button class={button} title="Save to Downloads (⌘S)" onclick={() => app.download(v, card.name)}><Download size={16} strokeWidth={1.75} />Download</button>
<button class={button} title="Copy the picture (⌘C)" onclick={() => app.copy(v)}><Copy size={16} strokeWidth={1.75} />Copy</button>
<button class={button} title="Export several tries, or another file type (⌘E)" onclick={() => app.exportCard(card)}><Share size={16} strokeWidth={1.75} />Export</button>

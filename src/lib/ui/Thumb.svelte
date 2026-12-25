<script lang="ts">
	import ImageOff from 'lucide-svelte/icons/image-off';
	import { fileUrl } from '$lib/app/backend';

	/** A small picture. When its file is gone it says so with an icon. */
	let { path, alt = '', fit = 'cover' }: { path: string | null | undefined; alt?: string; fit?: 'cover' | 'contain' } = $props();
	let lost = $state<string | null>();
</script>

{#if path && lost !== path}
	<img src={fileUrl(path)} {alt} loading="lazy" style:object-fit={fit} onerror={() => (lost = path)} />
{:else}
	<span title="The file is missing"><ImageOff size={16} strokeWidth={1.75} /></span>
{/if}

<style>
	img {
		width: 100%;
		height: 100%;
		display: block;
	}
	span {
		width: 100%;
		height: 100%;
		display: grid;
		place-items: center;
		background: var(--sunk);
		color: var(--muted);
	}
</style>

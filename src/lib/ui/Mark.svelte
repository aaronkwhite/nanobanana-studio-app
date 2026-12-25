<script lang="ts">
	let { size = 24, label = '' }: { size?: number; label?: string } = $props();
	const small = $derived(size < 256);
</script>

<img src={small ? '/mark-small.svg' : '/mark.svg'} width={size} height={size} alt={label} />

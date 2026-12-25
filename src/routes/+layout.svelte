<script lang="ts">
	import '../app.css';
	let { children } = $props();
</script>

<svelte:head><title>Nana Studio</title></svelte:head>
{@render children()}

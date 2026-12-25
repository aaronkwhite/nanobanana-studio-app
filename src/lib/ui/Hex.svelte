<script lang="ts">
	/** Work happening now: a line running around the logo's hexagon. */
	let { size = 16 }: { size?: number } = $props();
</script>

<svg width={size} height={size} viewBox="34 34 444 444" fill="none" aria-hidden="true">
	<path pathLength="100" d="M98.9569 128.869L223.489 64.9548C247.319 52.7243 275.818 53.0395 299.361 65.7937L414.634 128.243C440.414 142.209 456.298 168.923 455.996 197.803L454.789 313.123C454.499 340.82 439.355 366.32 414.933 380.235L300.612 445.369C276.423 459.151 246.654 459.558 222.083 446.443L97.8057 380.108C72.0383 366.354 56 339.886 56 311.117V198.463C56 169.234 72.5495 142.422 98.9569 128.869Z" class="track" />
	<path pathLength="100" d="M98.9569 128.869L223.489 64.9548C247.319 52.7243 275.818 53.0395 299.361 65.7937L414.634 128.243C440.414 142.209 456.298 168.923 455.996 197.803L454.789 313.123C454.499 340.82 439.355 366.32 414.933 380.235L300.612 445.369C276.423 459.151 246.654 459.558 222.083 446.443L97.8057 380.108C72.0383 366.354 56 339.886 56 311.117V198.463C56 169.234 72.5495 142.422 98.9569 128.869Z" class="run" />
</svg>

<style>
	path {
		stroke: currentColor;
		stroke-width: 44;
		stroke-linecap: round;
	}
	.track {
		opacity: 0.22;
	}
	.run {
		stroke-dasharray: 30 70;
		animation: run 1.5s linear infinite;
	}
	@keyframes run {
		to {
			stroke-dashoffset: -100;
		}
	}
</style>

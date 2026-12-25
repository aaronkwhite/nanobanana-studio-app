import { tick } from 'svelte';
import { crossfade, fade } from 'svelte/transition';
import { cubicOut } from 'svelte/easing';

export const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
export const ms = (n: number) => (still() ? 0 : n);

/** Job cards glide from lane to lane. */
export const [leave, arrive] = crossfade({
	duration: () => ms(280),
	easing: cubicOut,
	fallback: (node) => fade(node, { duration: ms(180) })
});

/**
 * Changes the screen while one element grows or shrinks into its new place.
 * `from` is where it is now, `to` finds where it ends up.
 */
export async function morph(
	name: 'picture',
	from: HTMLElement | null | undefined,
	to: () => HTMLElement | null | undefined,
	change: () => void
) {
	if (!document.startViewTransition || still()) return change();
	const box = from?.getBoundingClientRect();
	const seen = box && box.bottom > 0 && box.top < innerHeight && box.width > 0;
	if (from && seen) from.style.viewTransitionName = name;
	let end: HTMLElement | null | undefined;
	const move = document.startViewTransition(async () => {
		if (from) from.style.viewTransitionName = '';
		change();
		await tick();
		end = to();
		if (end && seen) end.style.viewTransitionName = name;
	});
	move.ready.catch(() => {});
	await move.finished.catch(() => {});
	if (end) end.style.viewTransitionName = '';
}

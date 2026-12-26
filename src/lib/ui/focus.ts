/**
 * Keeps the keyboard's place. When the focused control goes away or is turned off,
 * focus moves to the nearest area around it that is still there. An area names what
 * to focus in it, best first: data-home="[data-prompt], h1".
 */
export function keepFocus() {
	/* The focus ring is for people who move around with the keyboard, not after a click. */
	const root = document.documentElement;
	const keys = (e: KeyboardEvent) => {
		const menu = e.key.startsWith('Arrow') && (e.target as HTMLElement).closest?.('.pop, [role=menu]');
		if (e.key === 'Tab' || menu) root.dataset.keys = '';
	};
	const mouse = () => delete root.dataset.keys;
	addEventListener('keydown', keys, true);
	addEventListener('pointerdown', mouse, true);
	let last: HTMLElement | null = null;
	let homes: HTMLElement[] = [];
	const seen = (e: FocusEvent) => {
		last = e.target as HTMLElement;
		homes = [];
		for (let el = last.parentElement; el; el = el.parentElement) if (el.dataset.home) homes.push(el);
	};
	const check = () => {
		const now = document.activeElement;
		if (!last || (now && now !== document.body && !now.matches(':disabled'))) return;
		if (last.isConnected && !last.matches(':disabled')) return;
		for (const el of homes) {
			if (!el.isConnected || el.closest('[inert]')) continue;
			for (const s of el.dataset.home!.split(', ')) {
				const to = el.querySelector<HTMLElement>(s);
				if (!to) continue;
				if (to.tabIndex < 0) to.tabIndex = -1;
				return to.focus({ preventScroll: true });
			}
		}
	};
	const watch = new MutationObserver(check);
	watch.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['disabled'] });
	document.addEventListener('focusin', seen);
	return () => {
		watch.disconnect();
		removeEventListener('keydown', keys, true);
		removeEventListener('pointerdown', mouse, true);
		document.removeEventListener('focusin', seen);
	};
}

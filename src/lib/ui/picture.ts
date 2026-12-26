import { app } from '$lib/app/state.svelte';
import type { Card, Version } from '$lib/types/engine';

/** `held`: a drag means something else now, such as moving around a zoomed picture. */
type Shown = { card: Card; v: Version | undefined; held?: boolean };

/** On anything that shows a finished picture: right click for its menu, and drag it out into Finder or another app. */
export function picture(node: HTMLElement, shown: Shown) {
	let now = shown;
	let dragged = false;
	const ready = () => (now.v?.state === 'ready' ? now.v : undefined);

	function menu(e: MouseEvent) {
		const v = ready();
		if (!v) return;
		e.preventDefault();
		app.menuFor = { x: e.clientX, y: e.clientY, card: now.card, v };
	}
	function press(e: PointerEvent) {
		dragged = false;
		if (e.button || e.ctrlKey || now.held || !ready()) return;
		const stop = new AbortController();
		const on = { signal: stop.signal };
		addEventListener('pointermove', (m) => {
			if (Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 6) return;
			stop.abort();
			const v = ready();
			if (!v) return;
			dragged = true;
			app.dragOut(v, now.card.name);
		}, on);
		addEventListener('pointerup', () => stop.abort(), on);
		addEventListener('pointercancel', () => stop.abort(), on);
	}
	/** Letting go of a drag is not a click, and neither is Control and a click, which opened the menu. */
	function click(e: MouseEvent) {
		if (!(dragged && e.detail) && !e.ctrlKey) return;
		dragged = false;
		e.preventDefault();
		e.stopPropagation();
	}
	node.addEventListener('contextmenu', menu);
	node.addEventListener('pointerdown', press);
	node.addEventListener('click', click, true);
	return {
		update: (next: Shown) => void (now = next),
		destroy() {
			node.removeEventListener('contextmenu', menu);
			node.removeEventListener('pointerdown', press);
			node.removeEventListener('click', click, true);
		}
	};
}

/** Command S, C and E for one picture. True when the key was one of them. */
export function pictureKey(e: KeyboardEvent, card: Card, v: Version): boolean {
	if (!e.metaKey || e.shiftKey || e.altKey || e.ctrlKey) return false;
	const k = e.key.toLowerCase();
	const field = e.target as HTMLInputElement;
	/* Chosen text is what Command C copies. */
	const text = field.matches?.('textarea, input') ? field.selectionStart !== field.selectionEnd : !!getSelection()?.toString();
	if (!['s', 'c', 'e'].includes(k) || (k === 'c' && text)) return false;
	e.preventDefault();
	if (e.repeat) return true;
	if (k === 's') app.download(v, card.name);
	else if (k === 'c') app.copy(v);
	else app.exportCard(card);
	return true;
}

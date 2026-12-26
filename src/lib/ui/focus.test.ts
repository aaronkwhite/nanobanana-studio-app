import { expect, it } from 'vitest';
import { keepFocus } from './focus';

const wait = () => new Promise((r) => setTimeout(r));

it('moves focus to the nearest area left when the focused button goes away or is turned off', async () => {
	document.body.innerHTML = `<main data-home="[data-prompt], h1"><h1>Page</h1><section data-home="h2"><h2>Lane</h2><p><button id="a">A</button></p></section><textarea data-prompt></textarea></main>`;
	const stop = keepFocus();
	const a = document.querySelector<HTMLButtonElement>('#a')!;
	a.focus();
	a.parentElement!.remove();
	await wait();
	expect(document.activeElement?.tagName).toBe('H2');
	document.querySelector('section')!.remove();
	await wait();
	expect(document.activeElement?.tagName).toBe('TEXTAREA');
	stop();
});
it('moves on from a button that was turned off but still holds focus', async () => {
	document.body.innerHTML = `<span data-home="button:not(:disabled)"><button id="up">Up</button><button id="down">Down</button></span>`;
	const stop = keepFocus();
	const up = document.querySelector<HTMLButtonElement>('#up')!;
	up.focus();
	up.disabled = true;
	await wait();
	expect(document.activeElement?.id).toBe('down');
	stop();
});
it('leaves focus alone when it has already moved', async () => {
	document.body.innerHTML = `<main data-home="h1"><h1>Page</h1><button id="a">A</button><button id="b">B</button></main>`;
	const stop = keepFocus();
	document.querySelector<HTMLElement>('#a')!.focus();
	document.querySelector<HTMLElement>('#b')!.focus();
	document.querySelector('#a')!.remove();
	await wait();
	expect(document.activeElement?.id).toBe('b');
	stop();
});
it('shows the focus ring after Tab, not after Escape or a click', () => {
	const stop = keepFocus();
	const ring = () => 'keys' in document.documentElement.dataset;
	const key = (k: string) => document.body.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true }));
	key('Escape');
	expect(ring()).toBe(false);
	key('Tab');
	expect(ring()).toBe(true);
	document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }));
	expect(ring()).toBe(false);
	stop();
});

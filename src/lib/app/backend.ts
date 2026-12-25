import type { Snapshot } from '$lib/types/engine';

export const inApp = '__TAURI_INTERNALS__' in globalThis;
/** False in a browser, and with ?test in the address while developing: then the sample data answers. */
const real = inApp && !(import.meta.env.DEV && new URLSearchParams(location.search).has('test'));

type Handler = (cmd: string, args: Record<string, unknown>) => Promise<unknown>;
let mock: { call: Handler; onChange: (f: () => void) => void } | null = null;

async function dev() {
	if (!import.meta.env.DEV) throw new Error('Open Nana Studio to use this.');
	mock ??= (await import('$lib/dev/mock')).createMock();
	return mock;
}

const camel = (s: string) => s.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());

/** Runs an engine command. Argument names are written as in Rust. */
export async function call<T = void>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
	if (!real) return (await dev()).call(cmd, args) as Promise<T>;
	const { invoke } = await import('@tauri-apps/api/core');
	return invoke<T>(cmd, Object.fromEntries(Object.entries(args).map(([k, v]) => [camel(k), v])));
}

let toUrl: (path: string) => string = (p) => p;
export const fileUrl = (path: string | null | undefined) => (path ? toUrl(path) : '');

/** Wires the engine's events and hands back the first snapshot. */
export async function connect(on: {
	changed: () => void;
	menu: (id: string) => void;
	files: (paths: string[]) => void;
	dragging: (over: boolean) => void;
}): Promise<Snapshot> {
	if (real) {
		const [{ convertFileSrc }, { listen }, { getCurrentWebview }] = await Promise.all([
			import('@tauri-apps/api/core'),
			import('@tauri-apps/api/event'),
			import('@tauri-apps/api/webview')
		]);
		toUrl = (p) => convertFileSrc(p);
		await listen('changed', on.changed);
		await listen<string>('menu', (e) => on.menu(e.payload));
		await getCurrentWebview().onDragDropEvent(({ payload }) => {
			if (payload.type === 'enter') on.dragging(true);
			if (payload.type === 'leave') on.dragging(false);
			if (payload.type === 'drop') {
				on.dragging(false);
				on.files(payload.paths);
			}
		});
	} else {
		(await dev()).onChange(on.changed);
		if (inApp) await (await import('@tauri-apps/api/event')).listen<string>('menu', (e) => on.menu(e.payload));
	}
	return call<Snapshot>('snapshot');
}

export async function pickImages(): Promise<string[]> {
	if (!real) return ['sample'];
	const { open } = await import('@tauri-apps/plugin-dialog');
	const got = await open({
		multiple: true,
		filters: [{ name: 'Pictures', extensions: ['jpg', 'jpeg', 'png', 'webp'] }]
	});
	return got ? [got].flat() : [];
}

export async function pickFolder(): Promise<string | null> {
	if (!real) return null;
	const { open } = await import('@tauri-apps/plugin-dialog');
	return (await open({ directory: true })) as string | null;
}

export async function pickSave(name: string): Promise<string | null> {
	if (!real) return null;
	const { save } = await import('@tauri-apps/plugin-dialog');
	return save({ defaultPath: name });
}

/** Follows the Mac's Reduce transparency setting. */
export async function followTransparency() {
	const see = async () => {
		const solid = real
			? await call<boolean>('reduce_transparency')
			: matchMedia('(prefers-reduced-transparency: reduce)').matches;
		document.documentElement.toggleAttribute('data-solid', solid);
	};
	addEventListener('focus', see);
	await see();
}

/** Keeps the window's own material in step with the chosen look. */
export async function setWindowTheme(theme: 'light' | 'dark' | null) {
	if (!inApp) return;
	const { getCurrentWindow } = await import('@tauri-apps/api/window');
	await getCurrentWindow().setTheme(theme);
}

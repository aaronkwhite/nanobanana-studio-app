import { vi, it, expect, beforeEach, afterEach } from 'vitest';
import { render, cleanup, fireEvent, waitFor } from '@testing-library/svelte';
import { app } from '$lib/app/state.svelte';
import { call, connect } from '$lib/app/backend';
import { fileName, stepCost } from '$lib/app/format';
import { createMock } from '$lib/dev/mock';
import Workflows from '$lib/screens/Workflows.svelte';
import NewJob from '$lib/screens/NewJob.svelte';
import Large from '$lib/screens/Large.svelte';
import JobCard from '$lib/screens/JobCard.svelte';
import Create from '$lib/screens/Create.svelte';
import Export from '$lib/screens/Export.svelte';
import Settings from '$lib/screens/Settings.svelte';
import KeyForm from '$lib/screens/KeyForm.svelte';
import PictureMenu from '$lib/screens/PictureMenu.svelte';
vi.mock('$lib/app/backend', () => ({ call: vi.fn(), connect: vi.fn(), setWindowTheme: vi.fn(), fileUrl: (p: string) => p ?? '', pickFolder: vi.fn(), pickImages: vi.fn(), appVersion: async () => '1.2.3' }));
(globalThis as any).matchMedia = () => ({ matches: true });
(Element.prototype as any).animate ??= () => ({ finished: Promise.resolve(), cancel() {}, onfinish: null });
(globalThis as any).ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} };
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
const sent = (cmd: string) => vi.mocked(call).mock.calls.filter((c) => c[0] === cmd);
let engine: any, hook: any = {};
beforeEach(async () => {
  vi.clearAllMocks(); hook = {}; engine = createMock();
  // like the real engine: `changed` is emitted before the command's reply
  vi.mocked(call).mockImplementation(async (cmd: any, args: any = {}) => {
    if (hook[cmd]) return hook[cmd](args);
    const r = await engine.call(cmd, args);
    if (!['snapshot', 'get_card', 'estimate'].includes(cmd)) { app.reload(); await wait(2); }
    return r as never;
  });
  vi.mocked(connect).mockImplementation(async () => (await engine.call('snapshot', {})) as never);
  await app.start(); app.freshPicture(); app.message = null; app.open = null; app.exporting = null; app.menuFor = null;
});
afterEach(async () => { cleanup(); await wait(80); });

it('theme applies after choosing dark', async () => {
  await app.saveSettings(() => ({ appearance: 'dark' }));
  await wait(150);
  expect(app.snap!.settings.appearance).toBe('dark');
  expect(document.documentElement.dataset.theme).toBe('dark');
});
it('two quick settings both stick', async () => {
  const a = app.saveSettings(() => ({ default_guardrails: ['typed'] }));
  const b = app.saveSettings((s) => ({ defaults: { ...s.defaults, size: '2K' } }));
  await Promise.all([a, b]); await wait(150);
  expect(app.snap!.settings.default_guardrails).toEqual(['typed']);
});
it('session exists right after make', async () => {
  app.create.prompt = 'A canoe'; await app.make();
  expect(app.session).toBeTruthy();
});
it('typed prompt survives adding a reference', async () => {
  app.create.prompt = 'long typed prompt';
  await app.useAsReference(app.board[0].cards[0].versions[0].id);
  expect(app.create.prompt).toBe('long typed prompt');
});
it('second picture adds a second reference', async () => {
  await app.useAsReference(app.board[0].cards[0].versions[0].id);
  await app.useAsReference(app.board[0].cards[1].versions[0].id);
  expect(app.create.references.length).toBe(2);
});
it('new picture uses the new defaults', async () => {
  await app.saveSettings((s) => ({ defaults: { ...s.defaults, size: '4K' } })); await wait(100);
  app.freshPicture(); expect(app.create.options.size).toBe('4K');
});
it('clean workflow follows an outside change', async () => {
  const w = await engine.call('duplicate_workflow', { workflow_id: 'ideas' }); await app.reload();
  const r = render(Workflows); await fireEvent.click(r.getByText(w.name)); await wait(20);
  expect(r.queryByText('Undo changes')).toBeNull();
  await engine.call('save_workflow', { workflow: { ...w, description: 'by agent' } }); await app.reload(); await wait(20);
  expect(r.queryByText('Undo changes')).toBeNull();
});
it('old estimate does not replace a newer one', async () => {
  let n = 0;
  hook.estimate = async ({ request }: any) => { const first = !n++; await wait(first ? 400 : 5); return request.when === 'now' ? { pictures: 1, until_approval: 9, if_all_approved: 9 } : { pictures: 1, until_approval: 1, if_all_approved: 1 }; };
  const r = render(NewJob); await fireEvent.input(r.container.querySelector('textarea')!, { target: { value: 'x' } });
  await wait(160); await fireEvent.click(r.getByText('Now')); await wait(180);
  expect(r.container.querySelector('.sum')!.textContent).toContain('$9.00'); await wait(300);
  expect(r.container.querySelector('.sum')!.textContent).toContain('$9.00');
});
it('approve acts on the version on screen', async () => {
  const j = app.board[0], c = j.cards[0];
  const v2 = { ...c.versions[0], id: 'v-two', number: 2 };
  const s = structuredClone(app.snap!); const cc = s.jobs.find((x) => x.id === j.id)!.cards[0]; cc.versions.push(v2 as any); cc.current = 'v-two'; app.snap = s;
  app.openCard(c.id); const r = render(Large); await wait(20);
  await fireEvent.click(r.container.querySelectorAll('.tries button')[0]); await wait(10);
  await fireEvent.load(r.container.querySelector('[data-large]')!);
  expect(r.container.querySelector('[data-large]')!.getAttribute('alt')).toBe(c.versions[0].ask);
  await fireEvent.click(r.getByText(/^Approve/, { selector: 'button' })); await wait(100);
  expect(sent('decide').length === 0 || sent('select_version').length > 0).toBe(true);
});
it('note is sent once on a repeated Command Return', async () => {
  const c = app.board[0].cards[0]; app.openCard(c.id); const r = render(Large); await wait(20);
  await fireEvent.keyDown(document.body, { key: 'n' }); await wait(20);
  const t = r.container.querySelector('.do textarea')!; await fireEvent.input(t, { target: { value: 'hello' } });
  fireEvent.keyDown(t, { key: 'Enter', metaKey: true }); fireEvent.keyDown(t, { key: 'Enter', metaKey: true, repeat: true }); await wait(150);
  expect(sent('add_note').length).toBe(1);
});
it('history belongs to the open card', async () => {
  const [a, b] = app.board[0].cards;
  hook.get_card = async ({ card_id }: any) => { await wait(card_id === a.id ? 100 : 5); return { history: [{ at: '2026-12-24T00:00:00Z', by: { kind: 'you' }, text: 'H' + card_id, cost: null }] }; };
  app.openCard(a.id, [a.id, b.id]); const r = render(Large); await wait(10); app.open = b.id; await wait(200);
  expect(r.container.querySelector('.hist')!.textContent).toContain('H' + b.id);
});
it('held Create picture says why', async () => {
  const s = structuredClone(app.snap!); const j = s.jobs.find((x) => x.kind === 'create')!; const c = j.cards[0];
  Object.assign(c, { versions: [], current: null, state: 'needs_you', step: 'generate', error: 'LIMIT REACHED', say: 'LIMIT REACHED' }); app.snap = s;
  app.openSession(j); const r = render(Create); await wait(20);
  expect(r.container.textContent).toContain('LIMIT REACHED');
});
it('job with an agent has no Start', async () => {
  const j = structuredClone(app.board[0]); j.column = 'todo'; j.cards.forEach((c) => (c.state = 'needs_agent'));
  const r = render(JobCard, { props: { job: j, decide: () => {} } });
  expect(r.queryByText('Start')).toBeNull();
});
it('duplicate guardrails render', async () => {
  app.create.guardrails = ['No text', 'No text']; const r = render(Create); await fireEvent.click(r.getByLabelText('Guardrails, 2')); await wait(20);
  expect(r.container.querySelectorAll('.tag').length).toBe(2);
});
it('try again repeats what was asked, at the price shown', async () => {
  const s = structuredClone(app.snap!); const j = s.jobs.find((x) => x.cards[0]?.versions.length === 3)!; const c = j.cards[0];
  c.versions.push({ ...c.versions[0], id: 'bad', number: 4, ask: 'Warmer', state: 'failed', path: null, thumb: null, cost: 0 }); Object.assign(c, { state: 'failed', next_cost: 0.0353 }); app.snap = s;
  app.openSession(j); app.create.viewing = 'bad'; app.create.options.size = '4K';
  const r = render(Create); await wait(20); await fireEvent.click(r.getByText('Try again, about $0.04')); await wait(50);
  expect(sent('make_picture').length).toBe(0);
  expect(sent('retry_cards')[0][1]).toEqual({ card_ids: [c.id], prompt: null });
});
it('the price counts pictures sent along', () => {
  const at = app.makeCost!;
  app.create.references = [1, 2].map((n) => ({ id: String(n), name: '', path: '', thumb: '' }));
  expect(app.makeCost! - at).toBeCloseTo(2 * app.snap!.models[0].reference[app.create.options.when]);
});
it('ideas are kept when New job closes', async () => {
  const r = render(NewJob); await fireEvent.input(r.container.querySelector('textarea')!, { target: { value: 'A canoe' } });
  r.unmount(); expect(render(NewJob).container.querySelector('textarea')!.value).toBe('A canoe'); app.ideas = '';
});
const named = (name: string) => app.board.find((j) => j.name === name)!;
it('try again leaves out what may have been charged', async () => {
  const j = named('River set'); const r = render(JobCard, { props: { job: j, decide: () => {} } });
  expect(r.container.textContent).toContain('1 that may have been charged');
  expect(r.container.textContent).toContain('This would go over the $0.10');
  await fireEvent.click(r.getByText(/^Try again/)); await wait(50);
  expect(sent('retry_cards')[0][1]).toEqual({ card_ids: [j.cards[0].id], prompt: null });
});
it('a blocked picture gets its new prompt in its own job', async () => {
  const c = named('Glow Tube Streamer').cards[0]; app.editPrompt(c); const r = render(Large); await wait(40);
  const t = r.container.querySelector<HTMLTextAreaElement>('.do textarea')!; expect(t.value).toBe(c.prompt);
  await fireEvent.input(t, { target: { value: 'A streamer in daylight' } }); await fireEvent.click(r.getByText('Make a new try')); await wait(60);
  expect(sent('retry_cards')[0][1]).toEqual({ card_ids: [c.id], prompt: 'A streamer in daylight' });
  expect(sent('make_picture')).toHaveLength(0);
});
it('cancelling a job asks first', async () => {
  const j = named('Winter fly set'); const r = render(JobCard, { props: { job: j, decide: () => {} } });
  await fireEvent.click(r.getByLabelText('More for Winter fly set')); await fireEvent.click(r.getByText('Cancel job')); await wait(20);
  expect(sent('cancel_job')).toHaveLength(0);
  await fireEvent.click(r.getByText('Cancel job')); await wait(40);
  expect(sent('cancel_job')).toHaveLength(1);
});
it('the queue starts with what agents ask, and holds only what waits', () => {
  const asks = app.snap!.requests.map((r) => r.id);
  expect(app.queue.slice(0, asks.length)).toEqual(asks);
  for (const id of app.queue.slice(asks.length)) expect(['needs_you', 'failed', 'unclear']).toContain(app.card(id)!.state);
});
it('answering a request goes to the next thing that waits', async () => {
  const [first, second] = app.queue; app.openCard(first, app.queue); const r = render(Large); await wait(20);
  await fireEvent.click(r.getByText('Decline')); await wait(80);
  expect(sent('answer_request')[0][1]).toEqual({ request_id: first, allow: false });
  expect(app.open).toBe(second);
});
it('a request that could not be answered comes back', async () => {
  hook.answer_request = () => { throw 'No'; };
  const [first] = app.queue; app.openCard(first, app.queue); const r = render(Large); await wait(20);
  await fireEvent.click(r.getByText('Allow once')); await wait(80);
  expect(app.open).toBe(first);
});
it('another try from the large view repeats the same words', async () => {
  const c = app.queue.map((id) => app.card(id)).find((c) => c?.step === 'approve' && c.versions.every((v) => v.kind === 'image'))!;
  app.openCard(c.id); const r = render(Large); await wait(20);
  await fireEvent.click(r.getByLabelText(/^Another try/)); await wait(60);
  const { request } = sent('make_picture')[0][1] as any;
  expect(request).toMatchObject({ card_id: c.id, text: c.versions.find((v) => v.id === c.current)!.ask });
});
const judged = () => app.queue.map((id) => app.card(id)).find((c) => c?.step === 'approve' && c.versions.every((v) => v.kind === 'image'))!;
it('an older try that costs more is not approved until the new price was shown', async () => {
  const c = judged(); const s = structuredClone(app.snap!); const cc = s.jobs.flatMap((j) => j.cards).find((x) => x.id === c.id)!;
  cc.versions.push({ ...cc.versions[0], id: 'newer', number: 9 }); cc.current = 'newer'; cc.next_cost = 0; app.snap = s;
  hook.select_version = () => { cc.current = cc.versions[0].id; cc.next_cost = 0.11; app.snap = structuredClone(s); return cc; };
  hook.snapshot = () => structuredClone(s);
  app.openCard(c.id); const r = render(Large); await wait(20);
  await fireEvent.click(r.container.querySelectorAll('.tries button')[0]); await wait(10);
  await fireEvent.load(r.container.querySelector('[data-large]')!);
  await fireEvent.click(r.getByText(/^Approve/, { selector: 'button' })); await wait(60);
  expect(sent('select_version')).toHaveLength(1); expect(sent('decide')).toHaveLength(0);
  expect(r.container.querySelector('.end')!.textContent).toContain('about $0.11');
  await fireEvent.click(r.getByText(/^Approve/, { selector: 'button' })); await wait(60);
  expect(sent('decide')).toHaveLength(1);
});
it('another try cannot replace what waits at a limit', async () => {
  const s = structuredClone(app.snap!); const j = s.jobs.find((x) => x.cards[0]?.versions.length === 3)!;
  Object.assign(j.cards[0], { state: 'needs_you', step: 'generate', error: 'Limit', next_cost: 0.03 }); app.snap = s;
  app.openSession(j); const r = render(Create); await wait(20);
  expect(r.queryByText(/^Another try/)).toBeNull(); cleanup();
  app.openCard(j.cards[0].id); const l = render(Large); await wait(20);
  expect((l.getByLabelText(/^Another try/) as HTMLButtonElement).disabled).toBe(true);
});
it('a request that is gone does not close what comes after it', async () => {
  const [first, second] = app.queue; app.openCard(first, app.queue); const r = render(Large); await wait(20);
  hook.answer_request = async () => { const s = structuredClone(app.snap!); s.requests = s.requests.filter((x) => x.id !== first); hook.snapshot = () => s; await app.reload(); throw 'The picture has changed'; };
  await fireEvent.click(r.getByText('Allow once')); await wait(80);
  expect(app.request(first)).toBeUndefined(); expect(app.open).toBe(second);
});
it('a note stays with its picture', async () => {
  const [a, b] = app.sessions.filter((j) => j.cards[0].versions.length); app.openSession(a); const r = render(Create); await wait(20);
  await fireEvent.input(r.getByLabelText('Add a note'), { target: { value: 'for A' } });
  app.openSession(b); await wait(20); expect((r.getByLabelText('Add a note') as HTMLInputElement).value).toBe('');
  app.openSession(a); await wait(20); expect((r.getByLabelText('Add a note') as HTMLInputElement).value).toBe('for A');
});
it('writing prompts costs what the engine says', () => {
  const s = { kind: 'write_prompts', instructions: '', per_idea: 1 } as any;
  expect(stepCost(app.snap!.models, s)).toBeCloseTo(0.00286, 6);
});
it('a job an agent only asked about is not counted twice', () => {
  const s = structuredClone(app.snap!); const before = app.needsYou;
  const j = s.jobs.find((x) => x.kind === 'board' && x.column === 'done')!; j.column = 'needs_you'; j.cards.forEach((c) => (c.state = 'done')); app.snap = s;
  expect(app.needsYou).toBe(before);
});
it('a long prompt is cut short, so the tries stay in sight', async () => {
  const tall = vi.spyOn(Element.prototype, 'scrollHeight', 'get').mockReturnValue(1600);
  const j = app.sessions.find((x) => x.cards[0]?.versions.length === 3)!;
  app.openSession(j); const r = render(Create); await wait(20);
  const p = r.container.querySelector('.prompt')!;
  expect(p.classList.contains('short')).toBe(true);
  await fireEvent.click(r.getByText('Show all'));
  expect(p.classList.contains('short')).toBe(false);
  await fireEvent.click(r.getByText('Show less'));
  expect(p.classList.contains('short')).toBe(true);
  tall.mockRestore();
});
const three = () => app.sessions.find((x) => x.cards[0]?.versions.filter((v) => v.state === 'ready').length === 3)!;
it('download saves the picture on screen under its own name', async () => {
  const j = three(); app.openSession(j); const r = render(Create); await wait(20);
  await fireEvent.click(r.getByText('Download')); await wait(20);
  expect(sent('export_pictures')[0][1]).toEqual({ version_ids: [j.cards[0].versions.at(-1)!.id], name: j.cards[0].name, kind: 'as_made', folder: null });
  await waitFor(() => expect(app.message).toMatchObject({ text: 'Saved to Downloads', done: true })); expect(app.message!.path).toBeTruthy();
});
it('a failed download does not say it was saved', async () => {
  hook.export_pictures = async () => { throw { code: 'disk', message: 'No room' }; };
  await app.download(three().cards[0].versions[0], 'x');
  expect(app.message?.done).toBeFalsy();
});
it('command C copies the picture, but chosen text first', async () => {
  app.openSession(three()); const r = render(Create); await wait(20);
  const box = r.getByLabelText('Add a note') as HTMLInputElement;
  await fireEvent.input(box, { target: { value: 'warmer' } }); box.setSelectionRange(0, 6);
  await fireEvent.keyDown(box, { key: 'c', metaKey: true }); expect(sent('copy_image').length).toBe(0);
  box.setSelectionRange(6, 6);
  await fireEvent.keyDown(box, { key: 'c', metaKey: true }); await wait(20); expect(sent('copy_image').length).toBe(1);
});
it('export sends what is chosen, in order', async () => {
  const c = three().cards[0]; app.exportCard(c); const r = render(Export); await wait(20);
  const ready = c.versions.filter((v) => v.state === 'ready');
  await fireEvent.click(r.getByLabelText('Try 2')); await fireEvent.click(r.getByText('PNG'));
  await fireEvent.input(r.getByLabelText(/File name/), { target: { value: 'Card: front' } });
  expect(r.container.textContent).toContain('Card front 1.png, Card front 2.png');
  await fireEvent.click(r.getByText('Export 2 pictures')); await waitFor(() => expect(app.exporting).toBeNull());
  expect(sent('export_pictures')[0][1]).toEqual({ version_ids: [ready[0].id, ready[2].id], name: 'Card: front', kind: 'png', folder: null });
  expect(app.message!.text).toBe('2 pictures saved to Downloads');
});
it('export needs a picture', async () => {
  app.exportCard(three().cards[0]); const r = render(Export); await fireEvent.click(r.getByText('Select none'));
  expect((r.getByText('Export 0 pictures') as HTMLButtonElement).disabled).toBe(true);
});
it('right click opens the menu for that try, and keys stay in it', async () => {
  const j = three(); app.openSession(j); const r = render(Create); await wait(20);
  await fireEvent.contextMenu(r.container.querySelectorAll('.tries button')[0]);
  expect(app.menuFor!.card.id).toBe(j.cards[0].id);
  const m = render(PictureMenu, app.menuFor!); await fireEvent.keyDown(m.container.querySelector('[role=menu]')!, { key: 's', metaKey: true }); await wait(20);
  expect(sent('export_pictures').length).toBe(1); expect(app.menuFor).toBeNull();
});
it('dragging a picture out starts once and is not a click', async () => {
  app.openSession(three()); const r = render(Create); await wait(20); const shot = r.container.querySelector('.shot')!;
  await fireEvent(shot, new MouseEvent('pointerdown', { bubbles: true, clientX: 10, clientY: 10 }));
  for (const x of [12, 30, 60]) await fireEvent(window, new MouseEvent('pointermove', { clientX: x, clientY: 10 }));
  await fireEvent.click(shot, { detail: 1 }); await wait(20);
  expect(sent('drag_out').length).toBe(1); expect(app.open).toBeNull();
});
it('file names are cleaned the way the engine does it', () => {
  expect(fileName(' a/b: "c"  d. ')).toBe('a b c d'); expect(fileName('...')).toBe('Picture');
});
it('clicking the picture zooms and clicking beside it closes, but not over a text field', async () => {
  const j = three(); app.openSession(j); app.openCard(j.cards[0].id); const r = render(Large); await wait(30);
  const click = async (el: Element, detail = 1) => { await fireEvent(el, new MouseEvent('pointerdown', { bubbles: true })); await fireEvent.click(el, { detail }); };
  const area = r.container.querySelector('.area')!; const img = () => r.container.querySelector('[data-large]')!;
  await click(img(), 2); expect(area.classList.contains('zoom')).toBe(false);
  await click(img()); expect(area.classList.contains('zoom')).toBe(true);
  await click(img()); expect(area.classList.contains('zoom')).toBe(false);
  await fireEvent.click(r.getByLabelText('Note')); await click(area); expect(app.open).toBe(j.cards[0].id);
  await fireEvent.click(r.getByText('Cancel')); await click(area); await wait(20); expect(app.open).toBeNull();
});
it('control and a click opens the menu only, and a press beside the menu only closes it', async () => {
  app.openSession(three()); const r = render(Create); await wait(20); const shot = r.container.querySelector('.shot')!;
  await fireEvent.contextMenu(shot, { ctrlKey: true }); await fireEvent.click(shot, { ctrlKey: true, detail: 1 });
  expect(app.menuFor).toBeTruthy(); expect(app.open).toBeNull();
  const m = render(PictureMenu, app.menuFor!); await fireEvent(shot, new MouseEvent('pointerdown', { bubbles: true })); m.unmount();
  await fireEvent.click(shot, { detail: 1 }); expect(app.menuFor).toBeNull(); expect(app.open).toBeNull();
  await fireEvent(shot, new MouseEvent('pointerdown', { bubbles: true })); await fireEvent.click(shot, { detail: 1 }); await wait(20);
  expect(app.open).toBe(app.session!.id);
});
it('a new job never opens behind the export window', () => {
  app.exportCard(three().cards[0]); app.startJob(); expect(app.exporting).toBeNull(); app.newJob = false;
});
it('settings opens over the screen, and closing goes back to the same place', async () => {
  app.go('board'); const b = document.body.appendChild(document.createElement('button')); b.focus();
  app.menu('settings'); expect(app.settings).toBe(true); expect(app.screen).toBe('board');
  const r = render(Settings); await wait(20); expect(document.activeElement).toBe(r.getByRole('dialog'));
  await fireEvent.keyDown(window, { key: 'Escape' }); expect(app.settings).toBe(false); expect(document.activeElement).toBe(b);
  app.menu('settings'); app.menu('settings'); expect(app.settings).toBe(false);
  app.openSettings('Limits'); app.go('create'); expect(app.settings).toBe(false); b.remove(); app.page = 'General';
});
it('only a click that began outside closes settings', async () => {
  app.openSettings(); const r = render(Settings); const veil = r.container.querySelector('.veil')!;
  await fireEvent.pointerDown(r.getByRole('dialog')); await fireEvent.click(veil); expect(app.settings).toBe(true);
  await fireEvent.pointerDown(veil); await fireEvent.click(veil); expect(app.settings).toBe(false);
});
it('about is in General, with the version, the coffee link and the fine print', async () => {
  app.openSettings('General'); const r = render(Settings); await waitFor(() => r.getByText(/Version 1\.2\.3/));
  await fireEvent.click(r.getByText('Buy Me a Coffee')); expect(sent('open_link')[0][1]).toEqual({ which: 'coffee' });
  expect(r.queryByText(/registered trademarks/)).toBeNull(); await fireEvent.click(r.getByText('Read it all')); r.getByText(/registered trademarks/);
  await app.closeSettings();
});
it('changing one default leaves the other choices on Create alone', async () => {
  app.freshPicture(); app.create.options.size = '4K'; app.create.guardrails = ['mine'];
  await app.saveSettings((s) => ({ defaults: { ...s.defaults, shape: '1:1' } }));
  expect(app.create.options.shape).toBe('1:1'); expect(app.create.options.size).toBe('4K'); expect(app.create.guardrails).toEqual(['mine']);
  await app.saveSettings(() => ({ default_guardrails: ['new rule'] })); expect(app.create.guardrails).toEqual(['new rule']);
});
it('settings opens over New job and keeps what was chosen there', async () => {
  app.newJob = true; const r = render(NewJob);
  await fireEvent.click(r.getByText('Batch, half price'));
  app.menu('settings'); await wait(5); expect(app.newJob).toBe(true);
  await fireEvent.keyDown(window, { key: 'Escape' }); expect(app.newJob).toBe(true);
  await app.closeSettings(); await fireEvent.keyDown(window, { key: 'Escape' }); expect(app.newJob).toBe(false);
});
it('a refused key is still reported after settings closes', async () => {
  hook.save_key = async () => { await wait(20); throw { code: 'bad_key', message: 'Google did not accept this key.' }; };
  const r = render(KeyForm); await fireEvent.input(r.container.querySelector('input')!, { target: { value: 'x' } });
  await fireEvent.submit(r.container.querySelector('form')!); r.unmount(); await wait(40);
  expect(app.message).toBeTruthy();
});

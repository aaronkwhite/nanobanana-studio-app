import { expect, it } from 'vitest';
import type { CardState, Column, Snapshot } from '$lib/types/engine';
import { createMock } from './mock';

const load = (scene: string) => createMock(scene).call('snapshot', {}) as Promise<Snapshot>;

it('shows every card state and every lane', async () => {
	const { jobs } = await load('all');
	const states: CardState[] = ['waiting', 'working', 'needs_you', 'needs_agent', 'failed', 'unclear', 'rejected', 'cancelled', 'done'];
	const lanes: Column[] = ['todo', 'making', 'needs_you', 'enlarging', 'done'];
	expect(new Set(jobs.flatMap((j) => j.cards.map((c) => c.state)))).toEqual(new Set(states));
	expect(new Set(jobs.filter((j) => j.kind === 'board').map((j) => j.column))).toEqual(new Set(lanes));
});

it('has a scene for the whole-app states', async () => {
	expect((await load('first')).key.has_key).toBe(false);
	expect(await load('none')).toMatchObject({ jobs: [], key: { has_key: true } });
	expect((await load('paused')).settings.paused).toBe(true);
	expect((await load('offline')).offline).toBe(true);
	expect((await load('off')).settings.agents_enabled).toBe(false);
	await expect(load('stop')).rejects.toMatchObject({ code: 'storage' });
});

import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Folder } from '$lib/api/folders';
import type { AccessSource, PersonAccess } from '$lib/api/sharing';
import type { Teamspace } from '$lib/api/teamspaces';
import { dialogs } from './dialogs.svelte';
import { moveItem, type Destination } from './moves';
import { toasts } from './toasts.svelte';

type Placed = { teamspace_id?: string; owner_id?: string; folder_id?: string };

const folder = (id: string, place: Placed & { parent_folder_id?: string } = {}) =>
	({
		id,
		name: id.toUpperCase(),
		teamspace_id: null,
		parent_folder_id: null,
		owner_id: place.teamspace_id ? null : 'me',
		...place
	}) as Folder;
const TEAM = { id: 't', name: 'Team' } as Teamspace;
const names = {
	folderName: (id: string) => (id === 'hidden' ? undefined : id.toUpperCase()),
	teamspaceName: () => 'Team'
};
const person = (user_id: string, ...sources: [AccessSource['kind'], AccessSource['role']][]) =>
	({
		user_id,
		sources: sources.map(([kind, role]) => ({ kind, role, id: 'x', name: null }))
	}) as unknown as PersonAccess;

interface Setup {
	document?: Placed;
	folder?: Folder;
	/** By folder; a missing one is refused, as for people who do not own it. */
	access?: Record<string, PersonAccess[]>;
	status?: number;
}

function backend({ document = {}, folder: moved, access = {}, status = 200 }: Setup) {
	const sent: [string, unknown][] = [];
	const reply = (code: number, body: unknown) => ({
		ok: code < 400,
		status: code,
		json: async () => body
	});
	vi.stubGlobal(
		'fetch',
		vi.fn(async (url: string, init?: RequestInit) => {
			if (init?.method === 'POST') {
				sent.push([url, JSON.parse(String(init.body))]);
				return reply(status, status < 400 ? {} : { detail: 'only an owner may move it there' });
			}
			const listed = /folders\/(.+)\/access$/.exec(url);
			if (listed) {
				const people = access[listed[1]];
				return people ? reply(200, people) : reply(403, { detail: 'requires owner' });
			}
			if (url === '/api/v1/documents/d') {
				const owner_id = document.teamspace_id ? null : 'me';
				return reply(200, { id: 'd', title: 'Doc', teamspace_id: null, owner_id, ...document });
			}
			return reply(200, moved);
		})
	);
	return sent;
}

const DOCUMENT = { kind: 'document', id: 'd' } as const;

/** Moves, answers the question if there is one, and returns what it said. */
async function move(destination: Destination, agree = true, item: Parameters<typeof moveItem>[0] = DOCUMENT) {
	let asked: string | null = null;
	const done = moveItem(item, destination, names, 'me');
	const outcome = await Promise.race([
		done,
		vi.waitFor(() => expect(dialogs.current).not.toBeNull()).then(() => 'asked')
	]);
	if (outcome === 'asked') {
		asked = dialogs.current!.message;
		if (agree) dialogs.accept();
		else dialogs.cancel();
	}
	return { asked, moved: await done };
}

describe('moving documents and folders', () => {
	afterEach(() => {
		dialogs.cancel();
		for (const toast of toasts.items) toasts.dismiss(toast.id);
		vi.unstubAllGlobals();
	});

	it('names who loses and who gets access, and moves once confirmed', async () => {
		const sent = backend({ document: { folder_id: 'a' } });

		const { asked, moved } = await move({ teamspace: TEAM });

		expect(asked).toBe(
			'People who have access only through “A” will lose it. ' +
				'People with access to “Team” will get it. ' +
				'Access that someone was given on it directly stays.'
		);
		expect(moved).toBe(true);
		expect(sent).toEqual([['/api/v1/documents/d/location', { teamspace_id: 't' }]]);
	});

	it('changes nothing when the person decides against it', async () => {
		const sent = backend({ document: { teamspace_id: 't' } });

		const { asked, moved } = await move({}, false);

		expect(asked).toContain('only through “Team” will lose it');
		expect(asked).toContain('It will belong to you.');
		expect(moved).toBe(false);
		expect(sent).toEqual([]);
	});

	it('says who becomes the owner in the private folder of someone else', async () => {
		backend({});
		const theirs = folder('b', { owner_id: 'bob' });

		const { asked } = await move({ folder: theirs });

		expect(asked).toContain('It will belong to the owner of “B”.');
		expect(asked).not.toContain('lose');
	});

	// Regression: nothing said that the owner loses a private item.
	it.each<[string, Placed, Destination]>([
		['a teamspace', { owner_id: 'bob' }, { teamspace: TEAM }],
		['the private space of the person', { owner_id: 'bob', folder_id: 'a' }, {}]
	])('says that the owner loses what someone else moves to %s', async (_, document, to) => {
		backend({ document });
		expect((await move(to)).asked).toContain('Its present owner will lose it');
	});

	it('does not tell an owner that they lose their own', async () => {
		backend({});
		expect((await move({ teamspace: TEAM })).asked).not.toContain('present owner');
	});

	it('names no place that the person cannot see', async () => {
		backend({ document: { folder_id: 'hidden', owner_id: 'bob' } });
		expect((await move({})).asked).toContain('only through the folder it is in');
	});

	it.each<[string, PersonAccess[], PersonAccess[], boolean]>([
		['nobody', [person('me', ['private_owner', 'owner'])], [], false],
		['the same people', [person('x', ['folder', 'editor'])], [person('x', ['folder', 'viewer'], ['folder', 'editor'])], false],
		['other people', [person('x', ['folder', 'editor'])], [person('y', ['folder', 'editor'])], true],
		['the same person otherwise', [person('x', ['folder', 'editor'])], [person('x', ['folder', 'viewer'])], true]
	])('between folders of one owner, shared with %s', async (_, a, b, asks) => {
		const sent = backend({ document: { folder_id: 'a' }, access: { a, b } });

		const { asked, moved } = await move({ folder: folder('b') });

		expect(asked !== null).toBe(asks);
		expect(moved).toBe(true);
		expect(sent).toEqual([['/api/v1/documents/d/location', { folder_id: 'b' }]]);
	});

	it('asks when the person may not see whom a folder is shared with', async () => {
		backend({ document: { teamspace_id: 't', folder_id: 'a' } });
		const { asked } = await move({ folder: folder('b', { teamspace_id: 't' }) });
		expect(asked).toContain('“B” will get it');
	});

	it.each<[string, Setup, Destination, Parameters<typeof moveItem>[0]]>([
		['its folder', { document: { folder_id: 'a' } }, { folder: folder('a') }, DOCUMENT],
		['its teamspace', { document: { teamspace_id: 't' } }, { teamspace: TEAM }, DOCUMENT],
		['the private space it is in', {}, {}, DOCUMENT],
		['itself', { folder: folder('a') }, { folder: folder('a') }, { kind: 'folder', id: 'a' }]
	])('does nothing when dropped on %s', async (_, setup, destination, item) => {
		const sent = backend(setup);
		expect(await move(destination, true, item)).toEqual({ asked: null, moved: false });
		expect(sent).toEqual([]);
	});

	it.each<[Destination, unknown]>([
		[{ folder: folder('b') }, { parent_folder_id: 'b' }],
		[{ teamspace: TEAM }, { teamspace_id: 't' }],
		[{}, {}]
	])('moves a folder to %j', async (destination, body) => {
		const inside = folder('c', { parent_folder_id: 'a' });
		const sent = backend({ folder: inside, access: { a: [], b: [] } });
		await move(destination, true, { kind: 'folder', id: 'c' });
		expect(sent).toEqual([['/api/v1/folders/c/location', body]]);
	});

	// Regression: a refused move showed nothing.
	it.each([
		[403, 'Couldn\'t move “Doc”: only an owner may move it there'],
		[409, 'Couldn\'t move “Doc”: it was changed meanwhile, try again']
	])('shows why a move failed (%i)', async (status, message) => {
		backend({ document: { folder_id: 'a' }, access: { a: [] }, status });
		expect((await move({})).moved).toBe(true); // so that the lists are read again
		expect(toasts.items.at(-1)).toMatchObject({ kind: 'error', message });
	});
});

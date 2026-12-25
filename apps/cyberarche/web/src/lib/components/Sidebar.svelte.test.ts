import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Document } from '$lib/api/documents';
import type { Folder } from '$lib/api/folders';
import { dialogs } from '$lib/viewmodels/dialogs.svelte';
import { documentTree } from '$lib/viewmodels/document-tree.svelte';
import { createTeamspaces, type TeamspacesVM } from '$lib/viewmodels/teamspaces.svelte';
import { toasts } from '$lib/viewmodels/toasts.svelte';
import Sidebar from './Sidebar.svelte';

const goto = vi.hoisted(() => vi.fn());
vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/w/ws-1') } }));
vi.mock('$lib/viewmodels/session.svelte', () => ({ session: { userId: 'me' } }));

const folder = (id: string, parent: string | null = null, more: Partial<Folder> = {}): Folder => ({
	id,
	workspace_id: 'ws-1',
	name: id,
	teamspace_id: null,
	parent_folder_id: parent,
	created_by: 'me',
	created_at: '',
	owner_id: 'me',
	...more
});
const doc = (id: string, more: Partial<Document> = {}): Document => ({
	id,
	workspace_id: 'ws-1',
	title: id,
	parent_id: null,
	position: 0,
	created_by: 'me',
	created_at: '',
	updated_at: '',
	trashed: false,
	teamspace_id: null,
	folder_id: null,
	owner_id: 'me',
	...more
});

const REFUSED = Symbol('403');

/** Answers GETs from `data` by the end of the path, and records everything else. */
function backend(data: Record<string, unknown>) {
	const sent: [string, unknown][] = [];
	const reply = (body: unknown, status = 200) => ({
		ok: status < 400,
		status,
		json: async () => body
	});
	vi.stubGlobal(
		'fetch',
		vi.fn(async (url: string, init?: RequestInit) => {
			const path = url.replace('/api/v1/', '');
			if (path.startsWith('org/users')) return reply({ users: [], total: 0 });
			if (init?.method === 'POST') {
				sent.push([path, JSON.parse(String(init.body))]);
				return path in data ? reply({ detail: data[path] }, 403) : reply(doc('created'));
			}
			return data[path] === REFUSED ? reply({}, 403) : reply(data[path] ?? []);
		})
	);
	return sent;
}

describe('Sidebar', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown> | null = null;
	let teamspaces: TeamspacesVM;

	beforeEach(() => {
		target = document.createElement('div');
		document.body.appendChild(target);
	});
	afterEach(() => {
		if (instance) unmount(instance);
		instance = null;
		target.remove();
		dialogs.cancel();
		for (const toast of toasts.items) toasts.dismiss(toast.id);
		vi.unstubAllGlobals();
		vi.clearAllMocks();
	});

	async function render() {
		await documentTree.open('ws-1');
		teamspaces = createTeamspaces('ws-1');
		await teamspaces.load();
		instance = mount(Sidebar, { target, props: { workspaceId: 'ws-1', teamspaces } });
		await settle();
	}
	async function settle() {
		await new Promise((resolve) => setTimeout(resolve, 5));
		flushSync();
	}
	const all = (testid: string) => [
		...target.querySelectorAll<HTMLElement>(`[data-testid="${testid}"]`)
	];
	const names = (testid: string) => all(testid).map((el) => el.textContent!.trim());
	const row = (name: string) =>
		all('folder-row').find((el) => el.querySelector('.title')!.textContent === name)!;
	async function click(element: Element) {
		(element as HTMLElement).click();
		await settle();
	}
	const expand = (name: string) => click(row(name).querySelector('.disclosure')!);

	/** jsdom has no DataTransfer, so the event carries a stand-in. */
	async function drag(source: Element, onto: Element) {
		const data = new Map<string, string>();
		const dataTransfer = {
			setData: (type: string, value: string) => data.set(type, value),
			getData: (type: string) => data.get(type) ?? ''
		};
		const fire = (element: Element, type: string) =>
			element.dispatchEvent(
				Object.assign(new Event(type, { bubbles: true, cancelable: true }), { dataTransfer })
			);
		fire(source, 'dragstart');
		fire(onto, 'dragover');
		fire(onto, 'drop');
		await settle();
	}

	it('shows folders in folders at any depth', async () => {
		backend({
			'workspaces/ws-1/folders': [folder('one'), folder('two', 'one'), folder('three', 'two')],
			'folders/three/documents': [doc('deep', { folder_id: 'three' })]
		});
		await render();
		expect(names('folder-name')).toEqual(['one']);

		await expand('one');
		await expand('two');
		await expand('three');

		expect(names('folder-name')).toEqual(['one', 'two', 'three']);
		expect(names('folder-doc')).toEqual(['▤ deep']);
	});

	it('creates a document in a folder with one request', async () => {
		const sent = backend({ 'workspaces/ws-1/folders': [folder('one')] });
		await render();

		await click(row('one').querySelector('[data-testid="folder-add-page"]')!);

		expect(sent).toEqual([['documents', expect.objectContaining({ folder_id: 'one' })]]);
		expect(goto).toHaveBeenCalledWith('/w/ws-1/d/created');
	});

	it('creates a document below another with one request, leaving the place to the server', async () => {
		const sent = backend({
			'workspaces/ws-1/folders': [folder('one')],
			'folders/one/documents': [doc('parent', { folder_id: 'one' })]
		});
		await render();
		await expand('one');

		await click(all('doc-add-child')[0]);

		const expected = { workspace_id: 'ws-1', title: '', parent_id: 'parent', teamspace_id: null };
		expect(sent).toEqual([['documents', expected]]);
	});

	it('says why a document could not be created', async () => {
		backend({ 'workspaces/ws-1/folders': [folder('one')], documents: 'requires edit' });
		await render();
		await click(row('one').querySelector('[data-testid="folder-add-page"]')!);
		expect(toasts.items.at(-1)!.message).toContain('requires edit');
	});

	it('drags a folder into another', async () => {
		const sent = backend({
			'workspaces/ws-1/folders': [folder('one'), folder('two')],
			'folders/two': folder('two')
		});
		await render();

		await drag(row('two'), row('one'));

		expect(sent).toEqual([['folders/two/location', { parent_folder_id: 'one' }]]);
	});

	// Regression: the drop also reached the Private section around the folder, which
	// moved the document out of it again.
	it('files a document dropped on a private folder there only', async () => {
		const inFolder = doc('filed', { folder_id: 'two' });
		const sent = backend({
			'workspaces/ws-1/folders': [folder('one'), folder('two')],
			'folders/two/documents': [inFolder],
			'documents/filed': inFolder
		});
		await render();
		await expand('two');

		await drag(all('folder-doc')[0].closest('[draggable]')!, row('one'));

		expect(sent).toEqual([['documents/filed/location', { folder_id: 'one' }]]);
	});

	describe('shared with me', () => {
		const theirs = { owner_id: 'bob' };
		const section = () => target.querySelector<HTMLElement>('nav[aria-label="Shared with me"]');
		const menuOf = async (name: string) => {
			await click(row(name).querySelector('[data-testid="folder-menu"]')!);
			const labels = [...target.querySelectorAll('[data-testid="context-menu"] button')];
			return labels.map((item) => item.textContent!.trim());
		};
		const share = (role: string) => ({
			'shared/folders': [{ ...folder('top', null, theirs), role }],
			'workspaces/ws-1/folders': [folder('top', null, theirs), folder('inner', 'top', theirs)],
			'folders/top/documents': [doc('plan', { folder_id: 'top', ...theirs })]
		});

		it('opens a shared folder and offers a reader nothing to change', async () => {
			backend(share('viewer'));
			await render();
			await expand('top');

			expect(section()!.contains(row('inner'))).toBe(true);
			expect(target.querySelector('[data-testid="document-tree"]')!.textContent).not.toContain('top');
			expect(names('folder-doc')).toEqual(['▤ plan']);
			for (const testid of ['folder-add-page', 'doc-add-child', 'doc-trash']) {
				expect(all(testid)).toEqual([]);
			}
			expect(await menuOf('top')).toEqual(['Open graph', 'Export (ZIP)']);
		});

		it('offers an editor to delete the folders inside, not the shared one', async () => {
			backend(share('editor'));
			await render();
			await expand('top');
			expect(all('folder-add-page')).toHaveLength(2);
			expect(await menuOf('top')).toEqual(['New folder', 'Open graph', 'Export (ZIP)']);
			expect(await menuOf('inner')).toContain('Delete folder');
		});

		// Regression: the folder inside had the role of the outer one.
		it('offers what a stronger share of a folder inside allows', async () => {
			const inner = (role: string) => ({
				...share('viewer'),
				'workspaces/ws-1/folders': [
					folder('top', null, { ...theirs, role: 'viewer' }),
					folder('inner', 'top', { ...theirs, role: role as Folder['role'] }),
					folder('deep', 'inner', { ...theirs, role: role as Folder['role'] })
				],
				'folders/inner/documents': [doc('draft', { folder_id: 'inner', ...theirs })]
			});
			backend(inner('editor'));
			await render();
			await expand('top');
			await expand('inner');
			expect(row('top').querySelector('[data-testid="folder-add-page"]')).toBeNull();
			expect(row('inner').querySelector('[data-testid="folder-add-page"]')).not.toBeNull();
			expect(all('doc-trash')).toHaveLength(1); // that of "draft", not of "plan"
			expect(await menuOf('inner')).toEqual(['New folder', 'Open graph', 'Export (ZIP)']);
			expect(await menuOf('deep')).toContain('Delete folder');

			unmount(instance!);
			backend(inner('owner'));
			await render();
			await expand('top');
			const menu = await menuOf('inner');
			expect(menu).toContain('Share');
			expect(menu).toContain('Delete folder');
		});

		// Regression: it was listed as private too.
		it('does not list a document of someone else as private', async () => {
			const plan = doc('plan', theirs);
			backend({ shared: [plan], 'documents?workspace_id=ws-1': [plan, doc('mine')] });
			await render();
			expect(names('tree-doc')).toEqual(['▤ mine']);
			expect(names('shared-doc')).toEqual(['👤 plan']);
		});

		it('links to the workspace of the document', async () => {
			backend({ shared: [doc('plan', { workspace_id: 'ws-2', ...theirs })] });
			await render();
			expect(all('shared-doc')[0].getAttribute('href')).toBe('/w/ws-2/d/plan');
		});

		it('is all there is without a role in the workspace', async () => {
			const refused = { 'documents?workspace_id=ws-1': REFUSED, 'workspaces/ws-1/private': REFUSED };
			backend({ ...share('viewer'), ...refused });
			await documentTree.open('ws-other');
			await render();

			expect(names('folder-name')).toEqual(['top']);
			for (const testid of ['new-document', 'open-search', 'new-teamspace', 'new-collection', 'document-tree']) {
				expect(all(testid)).toEqual([]);
			}
			const asked = vi.mocked(fetch).mock.calls.map(([url]) => String(url));
			expect(asked).not.toContain('/api/v1/workspaces/ws-1/collections');
		});

		it('says so when there is nothing', async () => {
			backend({ 'documents?workspace_id=ws-1': REFUSED });
			await render();
			expect(all('nothing-shared')).toHaveLength(1);
		});
	});

	// Regression: it was in no list, because its parent is not shown there.
	it('lists an own private document below one that is elsewhere', async () => {
		const taken = doc('taken', { parent_id: 'hidden' });
		backend({
			'documents?workspace_id=ws-1': [doc('mine')],
			'workspaces/ws-1/private': [doc('mine'), taken]
		});
		await render();
		expect(names('tree-doc')).toEqual(['▤ mine', '▤ taken']);
	});

	it('opens the Share dialog of a folder', async () => {
		backend({
			'workspaces/ws-1/folders': [folder('one')],
		});
		await render();
		await click(row('one').querySelector('[data-testid="folder-menu"]')!);
		all('folder-share')[0].dispatchEvent(new Event('mousedown', { bubbles: true }));
		await settle();
		expect(all('share-dialog')[0].textContent).toContain('Share “one”');
		expect(all('invite-user')).toHaveLength(1);
	});
});

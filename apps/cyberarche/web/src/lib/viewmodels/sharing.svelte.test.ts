import { beforeEach, describe, expect, it, vi } from 'vitest';

import { createSharing } from './sharing.svelte';

const LINK = (id: string, revoked = false) => ({
	id,
	document_id: 'doc-1',
	permission: 'view' as const,
	created_at: '2026-01-01T00:00:00Z',
	expires_at: null,
	revoked
});

const GRANT = (user_id: string, role = 'viewer') => ({
	user_id,
	role,
	granted_at: '2026-01-01T00:00:00Z'
});

const GRANTS = '/api/v1/documents/doc-1/grants';
const LINKS = '/api/v1/documents/doc-1/share-links';

/** An in-memory grants endpoint, so refreshes show what a change really did.
 * Any other URL (a workspace invite, say) is unrouted and fails the call. */
function grantsBackend(initial: ReturnType<typeof GRANT>[] = []) {
	let grants = initial;
	const calls: string[] = [];
	const reply = (body: unknown, status = 200) => ({
		ok: status < 400,
		status,
		json: async () => body
	});
	const fn = vi.fn(async (url: string, init?: RequestInit) => {
		const method = init?.method ?? 'GET';
		calls.push(`${method} ${url}`);
		if (url === LINKS) return reply([]);
		if (url === GRANTS && method === 'GET') return reply(grants);
		if (url === GRANTS && method === 'POST') {
			const { user_id, role } = JSON.parse(String(init!.body));
			const known = grants.some((g) => g.user_id === user_id);
			const granted = GRANT(user_id, role);
			grants = known
				? grants.map((g) => (g.user_id === user_id ? granted : g))
				: [...grants, granted];
			return reply(granted, 201);
		}
		if (url.startsWith(`${GRANTS}/`) && method === 'DELETE') {
			const userId = url.slice(GRANTS.length + 1);
			if (!grants.some((g) => g.user_id === userId)) return reply({ detail: 'no grant' }, 404);
			grants = grants.filter((g) => g.user_id !== userId);
			return reply(null, 204);
		}
		throw new Error(`unrouted: ${method} ${url}`);
	});
	vi.stubGlobal('fetch', fn);
	return { calls };
}

const COMMENT = (id: string, block_id = 'b-1', resolved = false) => ({
	id,
	block_id,
	author_id: 'alice',
	body: `Comment ${id}`,
	created_at: '2026-01-01T00:00:00Z',
	resolved
});

/** Routes fetch by URL+method so the VM's real request shapes are exercised. */
function routedFetch(routes: Record<string, unknown>) {
	return vi.fn(async (url: string, init?: RequestInit) => {
		const key = `${init?.method ?? 'GET'} ${url}`;
		const body = routes[key];
		if (body === undefined) throw new Error(`unrouted: ${key}`);
		return { ok: true, status: 200, json: async () => body };
	}) as unknown as typeof fetch;
}

/** Routes like routedFetch, but keys in `denied` respond 403. */
function deniedFetch(routes: Record<string, unknown>, denied: string[]) {
	return vi.fn(async (url: string, init?: RequestInit) => {
		const key = `${init?.method ?? 'GET'} ${url}`;
		if (denied.includes(key)) {
			return { ok: false, status: 403, json: async () => ({ detail: 'forbidden' }) };
		}
		const body = routes[key];
		if (body === undefined) throw new Error(`unrouted: ${key}`);
		return { ok: true, status: 200, json: async () => body };
	}) as unknown as typeof fetch;
}

describe('sharing ViewModel', () => {
	beforeEach(() => vi.restoreAllMocks());

	it('starts empty and exposes the document id', () => {
		const vm = createSharing('doc-1');

		expect(vm.documentId).toBe('doc-1');
		expect(vm.links).toEqual([]);
		expect(vm.comments).toEqual([]);
		expect(vm.error).toBeNull();
		expect(vm.invited).toBeNull();
	});

	it('load fetches the comments only, leaving access to the dialog', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({ 'GET /api/v1/documents/doc-1/comments': [COMMENT('c-1')] })
		);
		const vm = createSharing('doc-1');
		await vm.load();

		expect(vm.comments.map((c) => c.id)).toEqual(['c-1']);
		expect(vm.canManage).toBeNull();
		expect(vm.error).toBeNull();
	});

	it('load surfaces a comments failure', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['GET /api/v1/documents/doc-1/comments']));
		const vm = createSharing('doc-1');
		await vm.load();

		expect(vm.error).toMatch(/403/);
		expect(vm.comments).toEqual([]);
	});

	it('loadAccess lists grants and links for an owner', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({ [`GET ${GRANTS}`]: [GRANT('carol')], [`GET ${LINKS}`]: [LINK('link-1')] })
		);
		const vm = createSharing('doc-1');
		await vm.loadAccess();

		expect(vm.canManage).toBe(true);
		expect(vm.grants).toEqual([GRANT('carol')]);
		expect(vm.links.map((l) => l.id)).toEqual(['link-1']);
		expect(vm.error).toBeNull();
	});

	it('loadAccess treats a 403 as "not the owner", not as an error', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, [`GET ${GRANTS}`, `GET ${LINKS}`]));
		const vm = createSharing('doc-1');
		await vm.loadAccess();

		expect(vm.canManage).toBe(false);
		expect(vm.grants).toEqual([]);
		expect(vm.links).toEqual([]);
		expect(vm.error).toBeNull();
	});

	it('loadAccess surfaces other failures and leaves ownership unknown', async () => {
		vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('offline')));
		const vm = createSharing('doc-1');
		await vm.loadAccess();

		expect(vm.canManage).toBeNull();
		expect(vm.error).toBe('offline');
	});

	it('commentsFor filters by block and hides resolved comments', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/comments': [
					COMMENT('c-1', 'b-1'),
					COMMENT('c-2', 'b-2'),
					COMMENT('c-3', 'b-1', true)
				]
			})
		);
		const vm = createSharing('doc-1');
		await vm.load();

		expect(vm.commentsFor('b-1').map((c) => c.id)).toEqual(['c-1']);
		expect(vm.commentsFor('b-2').map((c) => c.id)).toEqual(['c-2']);
		expect(vm.commentsFor('b-none')).toEqual([]);
	});

	it('inviting grants on the document, never the workspace, and refreshes', async () => {
		const { calls } = grantsBackend();
		const vm = createSharing('doc-1');

		expect(await vm.grant('carol', 'viewer')).toBe(true);

		expect(vm.invited).toBe('carol');
		expect(vm.error).toBeNull();
		expect(vm.busy).toBe(false);
		expect(vm.grants).toEqual([GRANT('carol')]);
		expect(calls[0]).toBe(`POST ${GRANTS}`);
		expect(calls.filter((call) => call.includes('/workspaces/'))).toEqual([]);
	});

	it('a denied grant clears any prior invited user and keeps the error', async () => {
		grantsBackend();
		const vm = createSharing('doc-1');
		await vm.grant('carol', 'viewer');

		vi.stubGlobal(
			'fetch',
			deniedFetch({ [`GET ${GRANTS}`]: [GRANT('carol')], [`GET ${LINKS}`]: [] }, [
				`POST ${GRANTS}`
			])
		);

		expect(await vm.grant('mallory', 'owner')).toBe(false);
		expect(vm.invited).toBeNull();
		expect(vm.error).toMatch(/403/);
		expect(vm.grants).toEqual([GRANT('carol')]);
	});

	it('setRole changes the role without reporting an invitation', async () => {
		grantsBackend([GRANT('carol'), GRANT('dave')]);
		const vm = createSharing('doc-1');
		await vm.loadAccess();

		expect(await vm.setRole('carol', 'editor')).toBe(true);

		expect(vm.grants.map((g) => [g.user_id, g.role])).toEqual([
			['carol', 'editor'],
			['dave', 'viewer']
		]);
		expect(vm.invited).toBeNull();
	});

	it('removeGrant drops the person from the list', async () => {
		const { calls } = grantsBackend([GRANT('carol'), GRANT('dave')]);
		const vm = createSharing('doc-1');
		await vm.loadAccess();

		expect(await vm.removeGrant('carol')).toBe(true);

		expect(calls).toContain(`DELETE ${GRANTS}/carol`);
		expect(vm.grants.map((g) => g.user_id)).toEqual(['dave']);
	});

	it('removing a grant that is already gone shows the error and the current list', async () => {
		grantsBackend([GRANT('dave')]);
		const vm = createSharing('doc-1');

		expect(await vm.removeGrant('carol')).toBe(false);

		expect(vm.error).toMatch(/404/);
		expect(vm.grants.map((g) => g.user_id)).toEqual(['dave']);
	});

	it('an owner who gives up the role ends up without the controls, not with an error', async () => {
		vi.stubGlobal(
			'fetch',
			deniedFetch({ [`POST ${GRANTS}`]: GRANT('me') }, [`GET ${GRANTS}`, `GET ${LINKS}`])
		);
		const vm = createSharing('doc-1');

		expect(await vm.setRole('me', 'viewer')).toBe(true);
		expect(vm.canManage).toBe(false);
		expect(vm.error).toBeNull();
	});

	it('createLink appends the new link', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/grants': [],
				'GET /api/v1/documents/doc-1/share-links': [LINK('link-1')],
				'POST /api/v1/documents/doc-1/share-links': LINK('link-2')
			})
		);
		const vm = createSharing('doc-1');
		await vm.loadAccess();
		await vm.createLink('view');

		expect(vm.links.map((l) => l.id)).toEqual(['link-1', 'link-2']);
	});

	it('a denied createLink sets the error and adds nothing', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['POST /api/v1/documents/doc-1/share-links']));
		const vm = createSharing('doc-1');
		await vm.createLink('edit');

		expect(vm.links).toEqual([]);
		expect(vm.error).toMatch(/403/);
	});

	it('revokeLink swaps in the revoked link and leaves the others untouched', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/grants': [],
				'GET /api/v1/documents/doc-1/share-links': [LINK('link-1'), LINK('link-2')],
				'DELETE /api/v1/documents/doc-1/share-links/link-1': LINK('link-1', true)
			})
		);
		const vm = createSharing('doc-1');
		await vm.loadAccess();
		await vm.revokeLink('link-1');

		expect(vm.links.map((l) => [l.id, l.revoked])).toEqual([
			['link-1', true],
			['link-2', false]
		]);
	});

	it('a failed revokeLink keeps the link active and sets the error', async () => {
		vi.stubGlobal(
			'fetch',
			deniedFetch(
				{
					'GET /api/v1/documents/doc-1/grants': [],
					'GET /api/v1/documents/doc-1/share-links': [LINK('link-1')]
				},
				['DELETE /api/v1/documents/doc-1/share-links/link-1']
			)
		);
		const vm = createSharing('doc-1');
		await vm.loadAccess();
		await vm.revokeLink('link-1');

		expect(vm.links[0].revoked).toBe(false);
		expect(vm.error).toMatch(/403/);
	});

	it('linkUrl builds a share URL from the current origin', () => {
		const vm = createSharing('doc-1');

		expect(vm.linkUrl(LINK('link-1'))).toBe(`${location.origin}/share/link-1`);
	});

	it('comment appends the created comment', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/comments': [COMMENT('c-1')],
				'POST /api/v1/documents/doc-1/comments': COMMENT('c-2', 'b-2')
			})
		);
		const vm = createSharing('doc-1');
		await vm.load();
		await vm.comment('b-2', 'Comment c-2');

		expect(vm.comments.map((c) => c.id)).toEqual(['c-1', 'c-2']);
		expect(vm.commentsFor('b-2').map((c) => c.id)).toEqual(['c-2']);
	});

	it('a denied comment sets the error and adds nothing', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['POST /api/v1/documents/doc-1/comments']));
		const vm = createSharing('doc-1');
		await vm.comment('b-1', 'nope');

		expect(vm.comments).toEqual([]);
		expect(vm.error).toMatch(/403/);
	});

	it('resolve swaps in the resolved comment, hiding it from its block', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/comments': [COMMENT('c-1'), COMMENT('c-2')],
				'POST /api/v1/documents/doc-1/comments/c-1/resolve': COMMENT('c-1', 'b-1', true)
			})
		);
		const vm = createSharing('doc-1');
		await vm.load();
		await vm.resolve('c-1');

		expect(vm.comments.map((c) => [c.id, c.resolved])).toEqual([
			['c-1', true],
			['c-2', false]
		]);
		expect(vm.commentsFor('b-1').map((c) => c.id)).toEqual(['c-2']);
	});

	it('a failed resolve leaves the comment open and sets the error', async () => {
		vi.stubGlobal(
			'fetch',
			deniedFetch(
				{
					'GET /api/v1/documents/doc-1/comments': [COMMENT('c-1')]
				},
				['POST /api/v1/documents/doc-1/comments/c-1/resolve']
			)
		);
		const vm = createSharing('doc-1');
		await vm.load();
		await vm.resolve('c-1');

		expect(vm.comments[0].resolved).toBe(false);
		expect(vm.error).toMatch(/403/);
	});

	it('a successful action clears a previous error', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['POST /api/v1/documents/doc-1/comments']));
		const vm = createSharing('doc-1');
		await vm.comment('b-1', 'nope');
		expect(vm.error).toMatch(/403/);

		vi.stubGlobal(
			'fetch',
			routedFetch({ 'POST /api/v1/documents/doc-1/comments': COMMENT('c-1') })
		);
		await vm.comment('b-1', 'Comment c-1');

		expect(vm.error).toBeNull();
		expect(vm.comments.map((c) => c.id)).toEqual(['c-1']);
	});
});

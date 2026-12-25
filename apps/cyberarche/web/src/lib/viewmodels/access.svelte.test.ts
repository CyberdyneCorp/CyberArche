import { beforeEach, describe, expect, it, vi } from 'vitest';

import { createAccess, describeSource, type AccessVM } from './access.svelte';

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

/** Someone with a role on the document itself, as the list of access tells it. */
const PERSON = (user_id: string, role = 'viewer', ...elsewhere: object[]) => ({
	user_id,
	role,
	sources: [{ kind: 'document', id: 'doc-1', name: 'Doc', role }, ...elsewhere]
});

const DOCUMENT = { kind: 'document', id: 'doc-1', name: 'Doc' } as const;
const ACCESS = '/api/v1/documents/doc-1/access';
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
		if (url === ACCESS) return reply(grants.map((g) => PERSON(g.user_id, g.role)));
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

const given = (vm: AccessVM) => vm.given.map((p) => [p.user_id, p.granted]);

describe('access ViewModel', () => {
	beforeEach(() => vi.restoreAllMocks());

	it('load lists grants and links for an owner', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({ [`GET ${ACCESS}`]: [PERSON('carol')], [`GET ${LINKS}`]: [LINK('link-1')] })
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(vm.canManage).toBe(true);
		expect(given(vm)).toEqual([['carol', 'viewer']]);
		expect(vm.links.map((l) => l.id)).toEqual(['link-1']);
		expect(vm.error).toBeNull();
	});

	it('load treats a 403 as "not the owner", not as an error', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, [`GET ${ACCESS}`, `GET ${LINKS}`]));
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(vm.canManage).toBe(false);
		expect(vm.given).toEqual([]);
		expect(vm.links).toEqual([]);
		expect(vm.error).toBeNull();
	});

	it('load surfaces other failures and leaves ownership unknown', async () => {
		vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new Error('offline')));
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(vm.canManage).toBeNull();
		expect(vm.error).toBe('offline');
	});

	it('inviting grants on the document, never the workspace, and refreshes', async () => {
		const { calls } = grantsBackend();
		const vm = createAccess(DOCUMENT);

		expect(await vm.grant('carol', 'viewer')).toBe(true);

		expect(vm.invited).toBe('carol');
		expect(vm.error).toBeNull();
		expect(vm.busy).toBe(false);
		expect(given(vm)).toEqual([['carol', 'viewer']]);
		expect(calls[0]).toBe(`POST ${GRANTS}`);
		expect(calls.filter((call) => call.includes('/workspaces/'))).toEqual([]);
	});

	it('a denied grant clears any prior invited user and keeps the error', async () => {
		grantsBackend();
		const vm = createAccess(DOCUMENT);
		await vm.grant('carol', 'viewer');

		vi.stubGlobal(
			'fetch',
			deniedFetch({ [`GET ${ACCESS}`]: [PERSON('carol')], [`GET ${LINKS}`]: [] }, [
				`POST ${GRANTS}`
			])
		);

		expect(await vm.grant('mallory', 'owner')).toBe(false);
		expect(vm.invited).toBeNull();
		expect(vm.error).toMatch(/403/);
		expect(given(vm)).toEqual([['carol', 'viewer']]);
	});

	it('setRole changes the role without reporting an invitation', async () => {
		grantsBackend([GRANT('carol'), GRANT('dave')]);
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(await vm.setRole('carol', 'editor')).toBe(true);

		expect(given(vm)).toEqual([
			['carol', 'editor'],
			['dave', 'viewer']
		]);
		expect(vm.invited).toBeNull();
	});

	it('remove drops the person from the list', async () => {
		const { calls } = grantsBackend([GRANT('carol'), GRANT('dave')]);
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(await vm.remove('carol')).toBe(true);

		expect(calls).toContain(`DELETE ${GRANTS}/carol`);
		expect(vm.given.map((p) => p.user_id)).toEqual(['dave']);
	});

	it('removing a grant that is already gone shows the error and the current list', async () => {
		grantsBackend([GRANT('dave')]);
		const vm = createAccess(DOCUMENT);

		expect(await vm.remove('carol')).toBe(false);

		expect(vm.error).toMatch(/404/);
		expect(vm.given.map((p) => p.user_id)).toEqual(['dave']);
	});

	it('an owner who gives up the role ends up without the controls, not with an error', async () => {
		vi.stubGlobal(
			'fetch',
			deniedFetch({ [`POST ${GRANTS}`]: GRANT('me') }, [`GET ${ACCESS}`, `GET ${LINKS}`])
		);
		const vm = createAccess(DOCUMENT);

		expect(await vm.setRole('me', 'viewer')).toBe(true);
		expect(vm.canManage).toBe(false);
		expect(vm.error).toBeNull();
	});

	it('createLink appends the new link', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/access': [],
				'GET /api/v1/documents/doc-1/share-links': [LINK('link-1')],
				'POST /api/v1/documents/doc-1/share-links': LINK('link-2')
			})
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();
		await vm.createLink('view');

		expect(vm.links.map((l) => l.id)).toEqual(['link-1', 'link-2']);
	});

	it('a denied createLink sets the error and adds nothing', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['POST /api/v1/documents/doc-1/share-links']));
		const vm = createAccess(DOCUMENT);
		await vm.createLink('edit');

		expect(vm.links).toEqual([]);
		expect(vm.error).toMatch(/403/);
	});

	it('revokeLink swaps in the revoked link and leaves the others untouched', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/documents/doc-1/access': [],
				'GET /api/v1/documents/doc-1/share-links': [LINK('link-1'), LINK('link-2')],
				'DELETE /api/v1/documents/doc-1/share-links/link-1': LINK('link-1', true)
			})
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();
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
					'GET /api/v1/documents/doc-1/access': [],
					'GET /api/v1/documents/doc-1/share-links': [LINK('link-1')]
				},
				['DELETE /api/v1/documents/doc-1/share-links/link-1']
			)
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();
		await vm.revokeLink('link-1');

		expect(vm.links[0].revoked).toBe(false);
		expect(vm.error).toMatch(/403/);
	});

	it('linkUrl builds a share URL from the current origin', () => {
		const vm = createAccess(DOCUMENT);

		expect(vm.linkUrl(LINK('link-1'))).toBe(`${location.origin}/share/link-1`);
	});

	const FROM_FOLDER = { kind: 'folder', id: 'f-1', name: 'Plans', role: 'editor' } as const;

	it('tells access given here from access that comes from elsewhere', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				[`GET ${ACCESS}`]: [
					{ ...PERSON('ada', 'viewer', FROM_FOLDER), role: 'editor' },
					{ user_id: 'bob', role: 'editor', sources: [FROM_FOLDER] }
				],
				[`GET ${LINKS}`]: []
			})
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect(vm.given).toEqual([
			{ user_id: 'ada', role: 'editor', granted: 'viewer', elsewhere: [FROM_FOLDER] }
		]);
		expect(vm.inherited).toEqual([
			{ user_id: 'bob', role: 'editor', granted: null, elsewhere: [FROM_FOLDER] }
		]);
	});

	it('a folder has no links, and its own grant counts as given here', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({
				'GET /api/v1/folders/f-1/access': [
					{ user_id: 'ada', role: 'editor', sources: [FROM_FOLDER] }
				]
			})
		);
		const vm = createAccess({ kind: 'folder', id: 'f-1', name: 'Plans' });
		await vm.load(); // asking for links would be unrouted

		expect(vm.error).toBeNull();
		expect(given(vm)).toEqual([['ada', 'editor']]);
	});

	it('an owner from another organization still manages the roles given here', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn(async (url: string) => {
				const known = url !== ACCESS;
				const body = url === GRANTS ? [GRANT('carol')] : [];
				return { ok: known, status: known ? 200 : 404, json: async () => body };
			})
		);
		const vm = createAccess(DOCUMENT);
		await vm.load();

		expect([vm.canManage, vm.complete, vm.error]).toEqual([true, false, null]);
		expect(given(vm)).toEqual([['carol', 'viewer']]);
	});

	it('says that the directory cannot be reached', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn(async (_: string, init?: RequestInit) => {
				const ok = init?.method !== 'POST';
				return { ok, status: ok ? 200 : 503, json: async () => [] };
			})
		);
		const vm = createAccess(DOCUMENT);
		expect(await vm.grant('carol', 'viewer')).toBe(false);
		expect(vm.error).toBe('The directory cannot be reached. Try again later.');
	});

	it.each([
		['workspace', 'Acme', 'Write from the workspace “Acme”'],
		['teamspace', null, 'Write from its teamspace'],
		['folder', 'Plans', 'Write from the folder “Plans”'],
		['folder', null, 'Write from a folder above it'],
		['link', null, 'Write from a share link'],
		['private_owner', 'Plans', 'Owns the folder “Plans”'],
		['private_owner', null, 'Owns a folder above it']
	] as const)('describes access from a %s named %s', (kind, name, text) => {
		expect(describeSource({ kind, id: 'x', name, role: 'editor' }, DOCUMENT)).toBe(text);
	});

	it('describes the owner of the item itself', () => {
		const source = { kind: 'private_owner', id: 'doc-1', name: 'Doc', role: 'owner' } as const;
		expect(describeSource(source, DOCUMENT)).toBe('Owns this document');
	});
});

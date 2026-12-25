import { beforeEach, describe, expect, it, vi } from 'vitest';

import { createSharing } from './sharing.svelte';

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
		expect(vm.comments).toEqual([]);
		expect(vm.error).toBeNull();
	});

	it('load fetches the comments', async () => {
		vi.stubGlobal(
			'fetch',
			routedFetch({ 'GET /api/v1/documents/doc-1/comments': [COMMENT('c-1')] })
		);
		const vm = createSharing('doc-1');
		await vm.load();

		expect(vm.comments.map((c) => c.id)).toEqual(['c-1']);
		expect(vm.error).toBeNull();
	});

	it('load surfaces a comments failure', async () => {
		vi.stubGlobal('fetch', deniedFetch({}, ['GET /api/v1/documents/doc-1/comments']));
		const vm = createSharing('doc-1');
		await vm.load();

		expect(vm.error).toMatch(/403/);
		expect(vm.comments).toEqual([]);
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

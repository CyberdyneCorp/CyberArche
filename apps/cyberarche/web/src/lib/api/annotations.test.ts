import { afterEach, expect, it, vi } from 'vitest';

import {
	changeAnnotation,
	createAnnotation,
	deleteAnnotation,
	listAnnotations
} from './annotations';

afterEach(() => vi.unstubAllGlobals());

it('uses the endpoints of the document', async () => {
	const calls: unknown[] = [];
	vi.stubGlobal('fetch', async (url: string, init?: RequestInit) => {
		calls.push([init?.method ?? 'GET', url, init?.body && JSON.parse(String(init.body))]);
		return { ok: true, status: 200, json: async () => [] };
	});
	const anchor = { block_id: 'b1', start: 0, end: 1, quote: 'a', prefix: '', suffix: '' };
	const base = '/api/v1/documents/doc-1/annotations';

	await listAnnotations('doc-1');
	await createAnnotation('doc-1', { anchor, colour: 'pink', note: 'why?' });
	await changeAnnotation('doc-1', 'a1', { note: null });
	await deleteAnnotation('doc-1', 'a1');

	expect(calls).toEqual([
		['GET', base, undefined],
		['POST', base, { anchor, colour: 'pink', note: 'why?' }],
		['PATCH', `${base}/a1`, { note: null }],
		['DELETE', `${base}/a1`, undefined]
	]);
});

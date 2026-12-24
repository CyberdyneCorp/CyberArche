import { beforeEach, describe, expect, it, vi } from 'vitest';

import { ApiError } from './http';
import { loadFile, uploadImage } from './files';

const UPLOADED = { id: 'file-1', url: '/files/file-1', content_type: 'image/png' };

function mockFetch(status: number, body: unknown) {
	return vi.fn(async () => ({
		ok: status < 400,
		status,
		json: async () => body
	})) as unknown as typeof fetch;
}

describe('files API', () => {
	beforeEach(() => vi.restoreAllMocks());

	it('uploadImage POSTs the file as multipart form data', async () => {
		const fetchMock = mockFetch(200, UPLOADED);
		vi.stubGlobal('fetch', fetchMock);
		const file = new File(['png-bytes'], 'shot.png', { type: 'image/png' });

		const uploaded = await uploadImage('doc-1', file);

		expect(uploaded).toEqual(UPLOADED);
		const [url, init] = (fetchMock as ReturnType<typeof vi.fn>).mock.calls[0];
		expect(url).toBe('/api/v1/documents/doc-1/files');
		expect(init.method).toBe('POST');
		expect(init.body).toBeInstanceOf(FormData);
		expect(init.body.get('file')).toBe(file);
		// The Content-Type must stay unset so fetch adds the multipart boundary.
		expect(new Headers(init.headers).get('Content-Type')).toBeNull();
	});

	it('uploadImage surfaces an ApiError on rejection', async () => {
		vi.stubGlobal('fetch', mockFetch(413, { detail: 'too large' }));
		const file = new File(['x'], 'big.png', { type: 'image/png' });

		await expect(uploadImage('doc-1', file)).rejects.toThrow(ApiError);
		await expect(uploadImage('doc-1', file)).rejects.toThrow('413: too large');
	});

	const STORED = '/api/v1/workspaces/ws-1/files/abc';
	const THROUGH = '/api/v1/documents/doc-1/files/abc';

	it.each<[string, string, string[], string[]]>([
		['reads a stored address through the document', STORED, [THROUGH], [THROUGH]],
		['falls back to the stored address', STORED, [STORED], [THROUGH, STORED]],
		['leaves any other address alone', '/api/v1/other', ['/api/v1/other'], ['/api/v1/other']]
	])('loadFile %s', async (_, url, served, asked) => {
		const blob = new Blob(['x']);
		const fetchMock = vi.fn(async (requested: string) => {
			const ok = served.includes(requested);
			return { ok, status: ok ? 200 : 404, statusText: '', blob: async () => blob };
		});
		vi.stubGlobal('fetch', fetchMock);

		expect(await loadFile('doc-1', url)).toBe(blob);
		expect(fetchMock.mock.calls.map(([requested]) => requested)).toEqual(asked);
	});
});

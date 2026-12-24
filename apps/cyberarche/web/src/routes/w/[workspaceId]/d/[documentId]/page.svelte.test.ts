import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import * as annotationsApi from '$lib/api/annotations';
import * as documentsApi from '$lib/api/documents';
import { ApiError } from '$lib/api/http';
import type { ShareRole } from '$lib/api/sharing';
import { documentTree } from '$lib/viewmodels/document-tree.svelte';
import { historyModal } from '$lib/viewmodels/historyModal.svelte';
import { toasts } from '$lib/viewmodels/toasts.svelte';
import Page from './+page.svelte';

/** What the document page itself makes of the caller's level: the title, the
 * status, and the notice about edits that were not saved. */

vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ page: { params: { workspaceId: 'ws-1', documentId: 'doc-1' } } }));
vi.mock('$lib/editor/blocks', () => ({ registerBuiltinBlocks: vi.fn() }));
vi.mock('$lib/api/documents', () => ({
	getDocument: vi.fn(),
	getDocumentPath: vi.fn(async () => []),
	backlinks: vi.fn(async () => [])
}));
vi.mock('$lib/viewmodels/session.svelte', () => ({
	session: { getAccessToken: () => 'token', tryRefresh: async () => false, userId: 'alice' }
}));
vi.mock('$lib/viewmodels/document-tree.svelte', () => ({ documentTree: { rename: vi.fn() } }));
vi.mock('$lib/viewmodels/connectors.svelte', () => ({
	createConnectors: () => ({ load: vi.fn(), items: [], tools: [] })
}));
vi.mock('$lib/api/annotations', async (original) => ({
	...(await original<typeof annotationsApi>()),
	listAnnotations: vi.fn(async () => [])
}));
vi.mock('$lib/viewmodels/sharing.svelte', () => ({
	createSharing: () => ({ load: vi.fn(), commentsFor: () => [] })
}));

vi.mock('$lib/api/snapshots', () => ({
	listSnapshots: vi.fn(async () => [
		{ id: 's1', seq: 1, label: 'Draft', created_at: '2026-01-01T00:00:00Z' }
	])
}));

class FakeSocket {
	static OPEN = 1;
	static last: FakeSocket;
	readyState = 1;
	sent: Uint8Array[] = [];
	onmessage: ((event: { data: unknown }) => void) | null = null;
	onclose: ((event: { code: number }) => void) | null = null;
	constructor() {
		FakeSocket.last = this;
	}
	send(data: Uint8Array) {
		this.sent.push(data);
	}
	close() {}
	access(role: ShareRole) {
		this.onmessage!({ data: JSON.stringify({ type: 'access', role }) });
		flushSync();
	}
	state(text: string) {
		const doc = new Y.Doc();
		const data = { id: 'b1', type: 'text', data: { text } };
		doc.getArray('blocks').insert(0, [new Y.Map<unknown>(Object.entries(data))]);
		this.onmessage!({ data: new Uint8Array([0, ...Y.encodeStateAsUpdate(doc)]).buffer });
		flushSync();
	}
}

describe('document page by level of access', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		vi.clearAllMocks();
		vi.stubGlobal('WebSocket', FakeSocket);
		target = document.createElement('div');
		document.body.appendChild(target);
	});
	afterEach(() => {
		historyModal.close();
		unmount(instance);
		target.remove();
		vi.unstubAllGlobals();
	});

	async function open(role?: ShareRole) {
		vi.mocked(documentsApi.getDocument).mockResolvedValue({
			id: 'doc-1',
			workspace_id: 'ws-1',
			title: 'Plan',
			role
		} as documentsApi.DocumentWithRole);
		instance = mount(Page, { target });
		flushSync();
		await vi.waitFor(() => {
			flushSync();
			expect(title()).not.toBeNull();
		});
	}
	const find = (testid: string) => target.querySelector<HTMLElement>(`[data-testid="${testid}"]`);
	const title = () => find('doc-title') as HTMLInputElement;
	async function retitle(text: string) {
		title().value = text;
		title().dispatchEvent(new Event('input', { bubbles: true }));
		title().dispatchEvent(new Event('blur'));
		await Promise.resolve();
		await Promise.resolve();
		flushSync();
	}

	it.each([undefined, 'viewer', 'commenter', 'annotator'] as const)(
		'the title is locked with the role %s',
		async (role) => {
			await open(role);
			expect(title().readOnly).toBe(true);
			expect(find('read-only')).not.toBeNull();
		}
	);

	it('an editor renames the document, and keeps the role', async () => {
		await open('editor');
		expect(title().readOnly).toBe(false);
		await retitle('New plan');
		expect(documentTree.rename).toHaveBeenCalledWith('doc-1', 'New plan');
		expect(title().readOnly).toBe(false);
		expect(find('read-only')).toBeNull();
	});

	it('follows the role told by the connection', async () => {
		await open('editor');
		FakeSocket.last.access('viewer');
		expect(title().readOnly).toBe(true);
		FakeSocket.last.access('editor');
		expect(title().readOnly).toBe(false);
	});

	it('puts the title back when Write was lost while typing it', async () => {
		await open('editor');
		title().value = 'New plan';
		title().dispatchEvent(new Event('input', { bubbles: true }));
		FakeSocket.last.access('viewer');
		await retitle('New plan');
		expect(documentTree.rename).not.toHaveBeenCalled();
		expect(title().value).toBe('Plan');
	});

	it('puts the title back when the server refuses it', async () => {
		vi.mocked(documentTree.rename).mockRejectedValueOnce(new ApiError(403, 'not authorized'));
		const failed = vi.spyOn(toasts, 'error');
		await open('editor');
		await retitle('New plan');
		await vi.waitFor(() => expect(failed).toHaveBeenCalledWith('403: not authorized'));
		flushSync();
		expect(title().value).toBe('Plan');
	});

	it.each([
		['the network is down', new TypeError('Failed to fetch')],
		['the server is down', new ApiError(503, 'unavailable')]
	])('keeps the typed title when %s, and tries again', async (_, failure) => {
		vi.mocked(documentTree.rename).mockRejectedValueOnce(failure);
		const failed = vi.spyOn(toasts, 'error');
		await open('editor');
		await retitle('New plan');
		await vi.waitFor(() => expect(failed).toHaveBeenCalled());
		flushSync();
		expect(title().value).toBe('New plan');

		title().dispatchEvent(new Event('blur'));
		expect(documentTree.rename).toHaveBeenCalledTimes(2);
		expect(documentTree.rename).toHaveBeenLastCalledWith('doc-1', 'New plan');
	});

	it('shows a reader the saved title, not one that was never saved', async () => {
		vi.mocked(documentTree.rename).mockRejectedValueOnce(new TypeError('Failed to fetch'));
		await open('editor');
		await retitle('New plan');
		expect(title().value).toBe('New plan');
		FakeSocket.last.access('viewer');
		expect(title().value).toBe('Plan');
	});

	it.each([
		['viewer', true],
		['editor', false]
	] as const)('the panels beside the document follow the role %s', async (role, readOnly) => {
		await open(role);
		find('agent-toggle')!.click();
		historyModal.open();
		await vi.waitFor(() => {
			flushSync();
			expect(find('history-version')).not.toBeNull();
		});
		expect(find('history-restore') === null).toBe(readOnly);
		const panel = find('agent-panel')!;
		expect(panel.querySelector('input[type="file"]') === null).toBe(readOnly);
	});

	it('reads the annotations at first, on each connection, and when they change', async () => {
		await open('viewer');
		const reads = () => vi.mocked(annotationsApi.listAnnotations).mock.calls.length;
		expect(reads()).toBe(1);
		FakeSocket.last.access('viewer');
		FakeSocket.last.state('text');
		expect(reads()).toBe(2);
		FakeSocket.last.onmessage!({ data: JSON.stringify({ type: 'annotations_changed' }) });
		flushSync();
		expect(reads()).toBe(3);

		expect(find('annotations-panel')).toBeNull();
		find('annotations-toggle')!.click();
		flushSync();
		expect(find('annotations-panel')).not.toBeNull();
	});

	it('tells of edits that were not saved and copies the text', async () => {
		const writeText = vi.fn(async () => {});
		vi.stubGlobal('navigator', { clipboard: { writeText } });
		await open('editor');
		FakeSocket.last.access('editor');
		FakeSocket.last.state('typed too late');
		expect(find('unsent-edits')).toBeNull();

		FakeSocket.last.onmessage!({
			data: JSON.stringify({ type: 'error', error: 'NotAuthorized' })
		});
		flushSync();

		find('copy-unsent')!.click();
		expect(writeText).toHaveBeenCalledWith('# Plan\n\ntyped too late\n');
	});

	const closed = () => find('document-closed')?.textContent?.trim();

	it('closes the document when access ends', async () => {
		await open('viewer');
		FakeSocket.last.access('viewer');
		FakeSocket.last.state('secret');
		FakeSocket.last.onclose!({ code: 4403 });
		flushSync();
		expect(closed()).toBe('You no longer have access to this document.');
		expect(target.textContent).not.toContain('secret');
	});

	it('keeps edits that were not saved on screen when access ends', async () => {
		await open('editor');
		FakeSocket.last.access('editor');
		FakeSocket.last.state('typed too late');
		FakeSocket.last.onmessage!({ data: JSON.stringify({ type: 'error', error: 'NotAuthorized' }) });
		FakeSocket.last.onclose!({ code: 4403 });
		flushSync();
		expect(closed()).toBeUndefined();
		expect(find('unsent-edits')).not.toBeNull();
	});

	// Regression: the page said "Loading…" for ever.
	it.each([
		[new ApiError(403, 'no'), 'you do not have access'],
		[new ApiError(404, 'no'), 'does not exist'],
		[new TypeError('Failed to fetch'), 'could not be loaded']
	])('tells why a document does not open: %s', async (failure, text) => {
		vi.mocked(documentsApi.getDocument).mockRejectedValue(failure);
		instance = mount(Page, { target });
		await vi.waitFor(() => {
			flushSync();
			expect(closed()).toContain(text);
		});
	});
});

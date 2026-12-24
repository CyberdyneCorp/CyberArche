import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import * as documents from '$lib/api/documents';
import * as files from '$lib/api/files';
import DatabaseBlock from './DatabaseBlock.svelte';
import ImageBlock from './ImageBlock.svelte';

/** What blocks create belongs where their document is. */

const goto = vi.hoisted(() => vi.fn());
vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({ page: { params: { workspaceId: 'ws-1', documentId: 'doc-1' } } }));
vi.mock('$lib/api/documents', () => ({ createDocument: vi.fn(), getDocument: vi.fn() }));
vi.mock('$lib/api/files', () => ({ uploadImage: vi.fn(), loadFile: vi.fn() }));

describe('blocks that create files and pages', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		vi.clearAllMocks();
		target = document.createElement('div');
		document.body.append(target);
	});
	afterEach(() => {
		unmount(instance);
		target.remove();
	});

	const editor = () => ({
		doc: new Y.Doc(),
		documentId: 'doc-1',
		readOnly: false,
		updateData: vi.fn(),
		focus: vi.fn()
	});
	const find = (testid: string) => target.querySelector<HTMLElement>(`[data-testid="${testid}"]`)!;
	async function settle() {
		await new Promise((resolve) => setTimeout(resolve));
		flushSync();
	}

	it.each([
		[{ teamspace_id: null, folder_id: 'f-1' }, undefined, 'f-1'],
		[{ teamspace_id: 'ts-1', folder_id: null }, 'ts-1', undefined]
	])('creates the page of a row in %j', async (place, teamspace, folder) => {
		vi.mocked(documents.getDocument).mockResolvedValue(place as documents.DocumentWithRole);
		vi.mocked(documents.createDocument).mockResolvedValue({ id: 'row' } as documents.Document);
		const block = { id: 'b1', type: 'database', data: {} };
		instance = mount(DatabaseBlock, { target, props: { block, editor: editor() } as never });
		flushSync();
		if (!target.querySelector('[title="Open as page"]')) find('db-add-row').click();
		flushSync();
		target.querySelector<HTMLElement>('[title="Open as page"]')!.click();
		await settle();

		expect(documents.getDocument).toHaveBeenCalledWith('doc-1');
		expect(documents.createDocument).toHaveBeenCalledExactlyOnceWith(
			'ws-1',
			'Untitled',
			undefined,
			teamspace,
			folder
		);
		expect(goto).toHaveBeenCalledWith('/w/ws-1/d/row');
	});

	it('uploads an image to its document', async () => {
		const uploaded = { url: '/api/v1/files/x' } as Awaited<ReturnType<typeof files.uploadImage>>;
		vi.mocked(files.uploadImage).mockResolvedValue(uploaded);
		const block = { id: 'b1', type: 'image', data: {} };
		const vm = editor();
		instance = mount(ImageBlock, { target, props: { block, editor: vm } as never });
		flushSync();
		const image = new File(['x'], 'x.png', { type: 'image/png' });
		const input = find('image-file-input');
		Object.defineProperty(input, 'files', { value: [image] });
		input.dispatchEvent(new Event('change', { bubbles: true }));
		await settle();

		expect(files.uploadImage).toHaveBeenCalledExactlyOnceWith('doc-1', image);
		expect(vm.updateData).toHaveBeenCalledWith('b1', { url: '/api/v1/files/x' });
	});
});

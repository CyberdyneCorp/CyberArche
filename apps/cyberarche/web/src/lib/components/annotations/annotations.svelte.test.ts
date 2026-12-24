import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import * as api from '$lib/api/annotations';
import { ApiError } from '$lib/api/http';
import type { ShareRole } from '$lib/api/sharing';
import BlockEditor from '$lib/components/editor/BlockEditor.svelte';
import { makeAnchor } from '$lib/editor/anchor';
import { registerBuiltinBlocks } from '$lib/editor/blocks';
import { createAnnotations, type AnnotationsVM } from '$lib/viewmodels/annotations.svelte';
import { dialogs } from '$lib/viewmodels/dialogs.svelte';
import { createEditor, type EditorVM } from '$lib/viewmodels/editor.svelte';
import AnnotationsPanel from './AnnotationsPanel.svelte';

/** Highlights and notes in the real editor: only the server and what jsdom lacks,
 * layout and painting, are stand-ins. */

vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ page: { params: { workspaceId: 'ws-1', documentId: 'doc-1' } } }));
vi.mock('$lib/api/annotations', async (original) => ({
	...(await original<typeof api>()),
	listAnnotations: vi.fn(async () => stored),
	createAnnotation: vi.fn(),
	changeAnnotation: vi.fn(),
	deleteAnnotation: vi.fn()
}));
vi.mock('$lib/viewmodels/dialogs.svelte', () => ({ dialogs: { confirm: vi.fn() } }));
vi.mock('@cyberdynecorp/excalidraw-svelte/math', () => ({ Point: class {} }));
vi.mock('@cyberdynecorp/excalidraw-svelte', () => ({ EditorStore: class {} }));
vi.mock('@cyberdynecorp/excalidraw-yjs', () => ({ YjsCollab: class {} }));

let stored: api.Annotation[] = [];

class FakeSocket {
	static OPEN = 1;
	static last: FakeSocket;
	readyState = 1;
	sent: Uint8Array[] = [];
	onmessage: ((event: { data: unknown }) => void) | null = null;
	constructor() {
		FakeSocket.last = this;
	}
	send(data: Uint8Array) {
		this.sent.push(data);
	}
	close() {}
	access(role: ShareRole) {
		this.onmessage!({ data: JSON.stringify({ type: 'access', role }) });
	}
	update(doc: Y.Doc) {
		this.onmessage!({ data: new Uint8Array([0, ...Y.encodeStateAsUpdate(doc)]).buffer });
	}
	get updates() {
		return this.sent.filter((sent) => sent[0] === 0x00);
	}
}

const FIRST = 'some **bold** text';
const SECOND = 'second block';

function annotation(id: string, changes: Partial<api.Annotation> = {}): api.Annotation {
	return {
		id,
		document_id: 'doc-1',
		author_id: 'alice',
		anchor: makeAnchor('b1', FIRST, 7, 18),
		colour: 'yellow',
		note: 'why?',
		created_at: '',
		updated_at: '',
		...changes
	};
}

describe('highlights and notes', () => {
	let target: HTMLElement;
	let mounted: Record<string, unknown>[];
	let editor: EditorVM;
	let annotations: AnnotationsVM;
	let server: Y.Doc;
	const highlights = new Map<string, Set<Range>>();

	beforeAll(() => {
		vi.stubGlobal('WebSocket', FakeSocket);
		vi.stubGlobal('CSS', { escape: (text: string) => text, highlights });
		vi.stubGlobal('Highlight', class extends Set<Range> { priority = 0; });
		// Every range is one box, as wide as its text.
		Range.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 100, 10);
		Range.prototype.getClientRects = function () {
			return [new DOMRect(0, 0, String(this).length, 10)] as unknown as DOMRectList;
		};
		Element.prototype.scrollIntoView = vi.fn();
		registerBuiltinBlocks();
	});
	beforeEach(() => {
		vi.clearAllMocks();
		stored = [];
		highlights.clear();
		mounted = [];
		target = document.createElement('div');
		document.body.append(target);
	});
	afterEach(() => {
		mounted.forEach((instance) => unmount(instance));
		editor.destroy();
		target.remove();
	});

	const settle = async () => {
		for (let turn = 0; turn < 5; turn++) {
			await Promise.resolve();
			flushSync();
		}
	};

	async function open(role: ShareRole, { panel = false } = {}) {
		const session = { getAccessToken: () => 'token', tryRefresh: async () => false };
		editor = createEditor('doc-1', session, 'alice');
		annotations = createAnnotations(editor);
		mounted.push(mount(BlockEditor, { target, props: { editor, annotations } }));
		if (panel) {
			mounted.push(mount(AnnotationsPanel, { target, props: { annotations, onclose: vi.fn() } }));
		}
		server = new Y.Doc();
		const blocks = [
			['b1', FIRST],
			['b2', SECOND]
		].map(([id, text]) => new Y.Map(Object.entries({ id, type: 'paragraph', data: { text } })));
		server.getArray('blocks').insert(0, blocks);
		FakeSocket.last.access(role);
		FakeSocket.last.update(server);
		await annotations.load();
		await settle();
	}
	/** Someone else changes the first block. */
	async function retype(text: string) {
		server.getArray<Y.Map<unknown>>('blocks').get(0).set('data', { text });
		FakeSocket.last.update(server);
		await settle();
	}

	const all = (testid: string) => [
		...target.querySelectorAll<HTMLElement>(`[data-testid="${testid}"]`)
	];
	const find = (testid: string) => all(testid)[0] ?? null;
	const editable = (index = 0) => target.querySelectorAll<HTMLElement>('.editable')[index];
	const painted = () =>
		Object.fromEntries([...highlights].map(([name, ranges]) => [name, [...ranges].map(String)]));

	async function click(element: Element) {
		for (const type of ['pointerdown', 'mousedown', 'pointerup', 'click']) {
			element.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true }));
		}
		await settle();
	}
	async function clickText(x: number) {
		for (const type of ['pointerdown', 'pointerup', 'click']) {
			editable().dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: x, clientY: 5 }));
		}
		await settle();
	}
	async function press(element: Element, key: string, init: KeyboardEventInit = {}) {
		const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init });
		element.dispatchEvent(event);
		await settle();
	}
	async function select(from: Node, start: number, to: Node, end: number) {
		window.getSelection()!.setBaseAndExtent(from, start, to, end);
		document.dispatchEvent(new Event('selectionchange'));
		await settle();
	}
	const selectBold = () => {
		const bold = editable().querySelector('strong')!.firstChild!;
		return select(bold, 0, editable().lastChild!, 5);
	};
	async function type(element: HTMLElement, value: string) {
		(element as HTMLTextAreaElement).value = value;
		element.dispatchEvent(new Event('input', { bubbles: true }));
		await settle();
	}

	it('an annotator highlights rendered text, and the document stays as it is', async () => {
		await open('annotator');
		const html = editable().innerHTML;
		const blocks = JSON.stringify(editor.blocks);
		const created = annotation('a1', { colour: 'green', note: null });
		vi.mocked(api.createAnnotation).mockImplementationOnce(async () => {
			stored = [created];
			return created;
		});

		await selectBold();
		await click(find('highlight-green'));

		expect(api.createAnnotation).toHaveBeenCalledWith('doc-1', {
			anchor: {
				block_id: 'b1',
				start: 7,
				end: 18,
				quote: 'bold** text',
				prefix: 'some **',
				suffix: ''
			},
			colour: 'green',
			note: null
		});
		expect(painted()).toEqual({ 'annotation-green': ['bold text'] });
		expect(find('annotation-toolbar')).toBeNull();
		expect(editable().innerHTML).toBe(html);
		expect(editable().getAttribute('contenteditable')).toBe('false');
		expect(JSON.stringify(editor.blocks)).toBe(blocks);
		expect(FakeSocket.last.updates).toHaveLength(0);
		expect(editor.unsentEdits).toBe(false);
	});

	it('writes a note in a colour, and keeps it when saving fails', async () => {
		await open('annotator');
		await selectBold();
		await click(find('highlight-note'));
		expect(painted()).toEqual({ 'annotation-draft': ['bold text'] });
		const input = find('note-input');
		expect(document.activeElement).toBe(input);
		await type(input, 'is this right?');
		target.querySelector<HTMLInputElement>('input[value="pink"]')!.click();

		vi.mocked(api.createAnnotation).mockRejectedValueOnce(new ApiError(409, 'gone'));
		await click(find('note-save'));
		expect(find('annotation-error').textContent).toContain('Select it again');
		expect((find('note-input') as HTMLTextAreaElement).value).toBe('is this right?');

		await click(find('note-save'));
		expect(api.createAnnotation).toHaveBeenLastCalledWith(
			'doc-1',
			expect.objectContaining({ colour: 'pink', note: 'is this right?' })
		);
		expect(find('note-form')).toBeNull();
		expect(painted()).toEqual({});
	});

	it.each(['viewer', 'commenter'] as const)(
		'a %s sees the highlights and notes, and is offered no change',
		async (role) => {
			stored = [annotation('a1', { author_id: 'bob' })];
			await open(role, { panel: true });
			expect(painted()).toEqual({ 'annotation-yellow': ['bold text'] });
			expect(find('annotation-note').textContent).toBe('why?');
			await selectBold();
			expect(find('annotation-toolbar')).toBeNull();
			for (const testid of ['annotation-edit', 'annotation-delete', 'annotation-attach']) {
				expect(find(testid), testid).toBeNull();
			}
		}
	);

	it('an editor highlights the source while editing, below the AI bubble', async () => {
		await open('editor');
		editable().focus();
		await settle();
		await select(editable().firstChild!, 5, editable().firstChild!, 13);
		expect(find('selection-menu')).not.toBeNull();
		await click(find('highlight-blue'));
		expect(api.createAnnotation).toHaveBeenCalledWith(
			'doc-1',
			expect.objectContaining({ anchor: expect.objectContaining({ quote: '**bold**' }) })
		);
		expect(document.activeElement).toBe(editable());
	});

	it('follows the text as it changes, also where a word inside is corrected', async () => {
		stored = [annotation('a1')];
		await open('viewer');
		await retype('Now some **bold** text');
		expect(painted()).toEqual({ 'annotation-yellow': ['bold text'] });
		await retype('It says something else');
		expect(painted()).toEqual({});
		await retype('some **bald** text');
		expect(painted()).toEqual({ 'annotation-yellow-changed': ['bald text'] });
	});

	it('is painted again when the text is drawn anew', async () => {
		stored = [annotation('a1')];
		await open('editor');
		editable().focus();
		await settle();
		expect(painted()).toEqual({ 'annotation-yellow': ['bold** text'] });
		editable().blur();
		await settle();
		expect(painted()).toEqual({ 'annotation-yellow': ['bold text'] });
		FakeSocket.last.access('viewer');
		await settle();
		const [range] = highlights.get('annotation-yellow')!;
		expect(editable().contains(range.startContainer)).toBe(true);
	});

	it('opens the note from the text, the innermost one, and closes it again', async () => {
		stored = [
			annotation('outer', { anchor: makeAnchor('b1', FIRST, 0, 18), note: 'outer note' }),
			annotation('inner', { anchor: makeAnchor('b1', FIRST, 7, 11), note: 'inner note' })
		];
		await open('viewer');
		await clickText(3);
		expect(find('annotation-popover').textContent).toContain('inner note');
		expect(painted()['annotation-active']).toEqual(['bold']);
		await press(document.body, 'Escape');
		expect(find('annotation-popover')).toBeNull();
		await clickText(8);
		expect(find('annotation-popover').textContent).toContain('outer note');
		await clickText(90);
		expect(find('annotation-popover')).toBeNull();
		expect(painted()['annotation-active']).toBeUndefined();
	});

	it('keeps a note open while it is being changed', async () => {
		stored = [annotation('a1')];
		await open('annotator');
		await clickText(3);
		await click(find('annotation-edit'));
		await clickText(90);
		expect(find('note-form')).not.toBeNull();
		await type(find('note-input'), ' ');
		await click(find('note-save'));
		expect(api.changeAnnotation).toHaveBeenCalledWith('doc-1', 'a1', {
			colour: 'yellow',
			note: null
		});
		expect(find('note-form')).toBeNull();
	});

	// Regression: what was typed was lost when someone else changed the text.
	it('keeps a note open while it is being written and its text goes', async () => {
		stored = [annotation('a1')];
		await open('annotator');
		await clickText(3);
		await click(find('annotation-edit'));
		await type(find('note-input'), 'a long note');
		await retype('nothing of it is left');
		expect((find('note-input') as HTMLTextAreaElement).value).toBe('a long note');
		expect(find('annotation-status').textContent).toBe('Text not found');

		await click(find('note-save'));
		expect(api.changeAnnotation).toHaveBeenCalledWith('doc-1', 'a1', {
			colour: 'yellow',
			note: 'a long note'
		});
		await press(document.body, 'Escape');
		expect(find('annotation-popover')).toBeNull();
	});

	it('closes a note that is only read when its text goes', async () => {
		stored = [annotation('a1')];
		await open('annotator');
		await clickText(3);
		await retype('nothing of it is left');
		expect(find('annotation-popover')).toBeNull();
	});

	it('writing a note does not undo changes to the document', async () => {
		await open('editor');
		const undo = vi.spyOn(editor, 'undo');
		await selectBold();
		await click(find('highlight-note'));
		await press(find('note-input'), 'z', { ctrlKey: true });
		expect(undo).not.toHaveBeenCalled();
		await press(find('note-input'), 'Escape');
		expect(find('note-form')).toBeNull();
	});

	it('is reached and left with the keyboard', async () => {
		await open('annotator');
		await selectBold();
		await press(document.body, 'h', { code: 'KeyH', ctrlKey: true, altKey: true });
		expect(document.activeElement).toBe(find('highlight-yellow'));
		document.dispatchEvent(new Event('selectionchange'));
		await settle();
		expect(find('annotation-toolbar')).not.toBeNull();
		await press(document.activeElement!, 'Escape');
		expect(find('annotation-toolbar')).toBeNull();
	});

	it('tells why a selection cannot be highlighted', async () => {
		await open('annotator');
		await select(editable(0).firstChild!, 0, editable(1).firstChild!, 3);
		expect(find('annotation-toolbar').textContent).toContain('within one block');
		await retype('a'.repeat(1001));
		await select(editable().firstChild!, 0, editable().firstChild!, 1001);
		expect(find('annotation-toolbar').textContent).toContain('at most 1000 characters');
		expect(find('highlight-yellow')).toBeNull();
	});

	it('closes when the access to annotate ends', async () => {
		await open('annotator');
		await selectBold();
		await click(find('highlight-note'));
		FakeSocket.last.access('viewer');
		await settle();
		expect(find('annotation-toolbar')).toBeNull();
		expect(painted()).toEqual({});
	});

	it('waits for the selection to end before it opens', async () => {
		await open('annotator');
		editable().dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }));
		await selectBold();
		expect(find('annotation-toolbar')).toBeNull();
		editable().dispatchEvent(new MouseEvent('pointerup', { bubbles: true }));
		await settle();
		expect(find('annotation-toolbar')).not.toBeNull();
	});

	it('does not close other text that was selected while saving', async () => {
		await open('annotator');
		let finish = () => {};
		vi.mocked(api.createAnnotation).mockReturnValueOnce(
			new Promise((resolve) => (finish = () => resolve(annotation('a1'))))
		);
		await selectBold();
		await click(find('highlight-yellow'));
		await select(editable(1).firstChild!, 0, editable(1).firstChild!, 6);
		finish();
		await settle();
		await click(find('highlight-pink'));
		expect(api.createAnnotation).toHaveBeenLastCalledWith(
			'doc-1',
			expect.objectContaining({ anchor: expect.objectContaining({ quote: 'second' }) })
		);
	});

	describe('panel', () => {
		it('lists a detached annotation with its text, and its author attaches it again', async () => {
			stored = [annotation('a1')];
			await open('annotator', { panel: true });
			expect(find('annotations-detached')).toBeNull();
			await retype('nothing of it is left');
			expect(find('annotations-detached').textContent).toContain('bold** text');
			expect(find('annotation-status').textContent).toBe('Text not found');

			await click(find('annotation-attach'));
			expect(find('attaching')).not.toBeNull();
			await select(editable(1).firstChild!, 0, editable(1).firstChild!, 6);
			await click(find('attach-here'));
			expect(api.changeAnnotation).toHaveBeenCalledWith('doc-1', 'a1', {
				anchor: makeAnchor('b2', SECOND, 0, 6)
			});
			expect(find('attaching')).toBeNull();
		});

		// Regression: the card was drawn anew in the other list, without what was typed.
		it('keeps what is being written when the text goes and comes back', async () => {
			stored = [
				annotation('a0', { anchor: makeAnchor('b1', FIRST, 0, 4) }),
				annotation('a1')
			];
			await open('annotator', { panel: true });
			await click(all('annotation-edit')[1]);
			const input = find('note-input');
			await type(input, 'a long note');
			await retype('nothing of it is left');
			expect(find('note-input')).toBe(input);
			expect((input as HTMLTextAreaElement).value).toBe('a long note');
			expect(document.activeElement).toBe(input);
			await retype(FIRST);
			expect(find('note-input')).toBe(input);

			await retype('nothing of it is left');
			await click(find('note-save'));
			expect(find('note-form')).toBeNull();
			const detached = find('annotations-detached').querySelectorAll('[data-testid="annotation"]');
			expect(detached).toHaveLength(2);

			await click(find('annotation-edit'));
			await type(find('note-input'), 'another');
			await retype(FIRST);
			expect((find('note-input') as HTMLTextAreaElement).value).toBe('another');
		});

		it('calls nothing detached before the text is known', async () => {
			stored = [annotation('a1')];
			await open('viewer');
			editor.destroy();
			const session = { getAccessToken: () => 'token', tryRefresh: async () => false };
			editor = createEditor('doc-1', session, 'alice');
			annotations = createAnnotations(editor);
			mounted.push(mount(AnnotationsPanel, { target, props: { annotations, onclose: vi.fn() } }));
			await annotations.load();
			await settle();
			expect(find('annotations-panel').textContent).toContain('Loading');
			expect(find('annotation')).toBeNull();
		});

		it('brings the text of an annotation into view', async () => {
			stored = [annotation('a1')];
			await open('viewer', { panel: true });
			await click(target.querySelector('button.quote')!);
			expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
			expect(painted()['annotation-active']).toEqual(['bold text']);
		});

		it('an owner deletes the annotation of someone else after confirming', async () => {
			stored = [annotation('a1', { author_id: 'bob' })];
			await open('owner', { panel: true });
			expect(find('annotation-edit')).toBeNull();
			vi.mocked(dialogs.confirm).mockResolvedValueOnce(false);
			await click(find('annotation-delete'));
			expect(api.deleteAnnotation).not.toHaveBeenCalled();
			vi.mocked(dialogs.confirm).mockResolvedValueOnce(true);
			await click(find('annotation-delete'));
			expect(api.deleteAnnotation).toHaveBeenCalledWith('doc-1', 'a1');
		});
	});
});

import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';

import type { ShareRole } from '$lib/api/sharing';
import { registerBuiltinBlocks } from '$lib/editor/blocks';
import { allBlockDefinitions } from '$lib/editor/registry';
import { createEditor, type EditorVM } from '$lib/viewmodels/editor.svelte';
import { documentTree } from '$lib/viewmodels/document-tree.svelte';
import { linkIndex } from '$lib/viewmodels/link-index.svelte';
import type { SharingVM } from '$lib/viewmodels/sharing.svelte';
import BlockEditor from './BlockEditor.svelte';

/** Every block type in one document, seen by people with different levels. */

vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ page: { params: { workspaceId: 'ws-1', documentId: 'doc-1' } } }));
vi.mock('mermaid', () => ({
	default: { initialize: vi.fn(), render: vi.fn(async () => ({ svg: '<svg></svg>' })) }
}));
vi.mock('$lib/api/collections', () => ({ createCollection: vi.fn(() => new Promise(() => {})) }));
// Drawing needs a canvas, which jsdom lacks. What matters here is what is bound to
// which document, and what a pointer does.
const drawn = vi.hoisted(() => vi.fn());
vi.mock('@cyberdynecorp/excalidraw-svelte/math', () => ({ Point: class {} }));
vi.mock('@cyberdynecorp/excalidraw-svelte', () => ({
	EditorStore: class {
		revision = 0;
		activeTool = 'selection';
		editingText = null;
		scene = { files: {} };
		loadDocument() {}
		setTheme() {}
		render() {}
		renderOverlay() {}
		trackPointer() {}
		panZoom() {}
		onChange = () => () => {};
		pointer = drawn;
		doubleClickAt = drawn;
	}
}));
vi.mock('@cyberdynecorp/excalidraw-yjs', () => ({
	YjsCollab: class {
		constructor(
			_store: unknown,
			private doc: Y.Doc,
			private options: { elementsKey: string }
		) {}
		start() {
			this.doc.getMap(this.options.elementsKey).set('seed', { id: 'seed' });
		}
		stop() {}
	}
}));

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
		flushSync();
	}
	state(doc: Y.Doc) {
		this.onmessage!({ data: new Uint8Array([0, ...Y.encodeStateAsUpdate(doc)]).buffer });
		flushSync();
	}
	get updates() {
		return this.sent.filter((sent) => sent[0] === 0x00);
	}
}

const SAVED: Record<string, Record<string, unknown>> = {
	paragraph: { text: 'some **text**' },
	code: { source: 'print(1)', language: 'python' },
	latex: { source: 'x^2' },
	mermaid: { source: 'flowchart LR' },
	table: { header: ['A'], rows: [['1']] },
	image: { url: 'https://example.test/a.png', alt: 'caption' },
	embed: { url: 'https://vimeo.com/1' },
	whiteboard: {
		elements: { s1: { id: 's1', kind: 'rect', x: 0, y: 0, w: 9, h: 9, label: 'shape' } }
	},
	database: {
		db: {
			properties: [{ id: 'p1', name: 'Name', type: 'text' }],
			rows: [{ id: 'r1', values: { p1: 'row' } }]
		}
	}
};

function documentWith(blocks: { id: string; type: string; data: Record<string, unknown> }[]) {
	const doc = new Y.Doc();
	const maps = blocks.map((block) => new Y.Map<unknown>(Object.entries(block)));
	doc.getArray('blocks').insert(0, maps);
	return doc;
}
const everyType = () =>
	allBlockDefinitions().map((d) => ({ id: d.type, type: d.type, data: SAVED[d.type] ?? d.create() }));
const everyTypeEmpty = () =>
	allBlockDefinitions().map((d) => ({ id: d.type, type: d.type, data: {} }));

const COMMENT = { id: 'c1', block_id: 'paragraph', author_id: 'bob', body: 'why?', resolved: false };
const sharing = {
	documentId: 'doc-1',
	commentsFor: (id: string) => (id === COMMENT.block_id ? [COMMENT] : []),
	comment: vi.fn(),
	resolve: vi.fn()
} as unknown as SharingVM;

describe('BlockEditor by level of access', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;
	let editor: EditorVM;

	beforeAll(() => {
		vi.stubGlobal('WebSocket', FakeSocket);
		vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
		Object.defineProperty(navigator, 'clipboard', {
			value: { writeText: vi.fn() },
			configurable: true
		});
		vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
		HTMLCanvasElement.prototype.setPointerCapture = vi.fn();
		HTMLCanvasElement.prototype.releasePointerCapture = vi.fn();
		registerBuiltinBlocks();
	});
	beforeEach(() => {
		drawn.mockClear();
		target = document.createElement('div');
		document.body.appendChild(target);
	});
	afterEach(() => {
		unmount(instance);
		editor.destroy();
		target.remove();
		vi.useRealTimers();
	});

	function open(role: ShareRole, blocks = everyType()) {
		editor = createEditor(
			'doc-1',
			{ getAccessToken: () => 'token', tryRefresh: async () => false },
			'alice'
		);
		instance = mount(BlockEditor, { target, props: { editor, sharing } });
		FakeSocket.last.access(role);
		FakeSocket.last.state(documentWith(blocks));
	}
	const all = (selector: string) => [...target.querySelectorAll<HTMLElement>(selector)];
	const find = (testid: string) => all(`[data-testid="${testid}"]`);
	const editables = () =>
		all(
			'[contenteditable="true"], input:not([disabled]), textarea:not([readonly]), select:not([disabled])'
		);
	const poke = (element: Element) => {
		for (const type of ['pointerdown', 'pointermove', 'pointerup', 'click', 'dblclick']) {
			element.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true }));
		}
		for (const key of ['Enter', 'Backspace', 'a']) {
			element.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
		}
		flushSync();
	};

	it.each([
		['saved blocks', everyType],
		['empty blocks', everyTypeEmpty]
	])('a viewer finds nothing to edit in %s and sends no update', (_, blocks) => {
		vi.useFakeTimers();
		open('viewer', blocks());
		expect(target.querySelectorAll('.row')).toHaveLength(allBlockDefinitions().length);
		const shown = JSON.stringify(editor.blocks);

		expect(editables()).toEqual([]);
		for (const element of all('*')) if (element.isConnected) poke(element);
		vi.advanceTimersByTime(2000); // blocks save a copy of their content with a delay

		expect(editables()).toEqual([]);
		expect(drawn).not.toHaveBeenCalled();
		expect(JSON.stringify(editor.blocks)).toBe(shown);
		expect(FakeSocket.last.updates).toHaveLength(0);
		expect(editor.unsentEdits).toBe(false);
	});

	it('a viewer sees the content of every block that keeps it apart', () => {
		open('viewer');
		expect(target.textContent).toContain('shape'); // whiteboard
		expect(find('database-block')[0].querySelector<HTMLInputElement>('.cell')!.value).toBe('row');
		expect(find('image-caption')[0].textContent).toBe('caption');
	});

	it('a viewer gets no block controls, menus, or page for a database row', () => {
		open('viewer');
		for (const testid of ['append-block', 'block-delete', 'add-row', 'wb-tool-rect', 'ex-tool-text']) {
			expect(find(testid), testid).toEqual([]);
		}
		expect(all('[title="Add block below"], [title="Move up"], [title="Open as page"]')).toEqual([]);

		all('.body')[0].dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
		flushSync();
		expect(find('context-menu')).toEqual([]);
	});

	it('becomes editable, and read-only again, as the role changes', () => {
		open('viewer');

		FakeSocket.last.access('editor');
		expect(find('append-block')).toHaveLength(1);
		const text = target.querySelector<HTMLElement>('[data-block-id="paragraph"] .editable')!;
		expect(text.getAttribute('contenteditable')).toBe('true');
		text.focus();
		text.textContent = 'typed';
		text.dispatchEvent(new Event('input', { bubbles: true }));
		expect(editor.blocks.find((b) => b.id === 'paragraph')!.data.text).toBe('typed');
		const sent = FakeSocket.last.updates.length;
		expect(sent).toBeGreaterThan(1);

		FakeSocket.last.access('viewer');
		expect(editables()).toEqual([]);
		expect(target.textContent).toContain('typed');
		expect(FakeSocket.last.updates).toHaveLength(sent);
		expect(editor.unsentEdits).toBe(false);
	});

	it('a block that keeps its content apart sends it once its reader may edit', () => {
		open('viewer');
		FakeSocket.last.access('editor');
		const server = new Y.Doc();
		const received = () => {
			for (const sent of FakeSocket.last.updates) Y.applyUpdate(server, sent.slice(1));
			return server;
		};
		expect(received().getMap('excalidraw:excalidraw').has('seed')).toBe(true);

		const rows = find('database-block')[0].querySelectorAll('.cell').length;
		find('db-add-row')[0].click();
		flushSync();
		expect(find('database-block')[0].querySelectorAll('.cell')).toHaveLength(rows + 1);
		find('wb-tool-rect')[0].click();
		flushSync();
		const at = { bubbles: true, clientX: 200, clientY: 200 };
		find('wb-canvas')[0].dispatchEvent(new MouseEvent('pointerdown', at));
		flushSync();
		expect(find('wb-shape')).toHaveLength(2);

		const shapes = [...received().getMap<{ kind: string }>('wb:whiteboard').values()];
		expect(shapes.map((shape) => shape.kind)).toEqual(['rect', 'rect']);
		const stored = [...server.getMap<object>('db:database').values()];
		expect(stored.filter((entry) => 'order' in entry)).toHaveLength(2); // the rows
	});

	it('a link to a missing page creates it, but not for a viewer', async () => {
		const created = { id: 'new', workspace_id: 'ws-1' };
		const create = vi.spyOn(documentTree, 'create').mockResolvedValue(created as never);
		vi.spyOn(linkIndex, 'refresh').mockResolvedValue(undefined as never);
		const link = { id: 'p', type: 'paragraph', data: { text: 'see [[Missing page]]' } };
		open('viewer', [link]);

		target.querySelector<HTMLElement>('.wikilink')!.click();
		expect(create).not.toHaveBeenCalled();

		FakeSocket.last.access('editor');
		target.querySelector<HTMLElement>('.wikilink')!.click();
		expect(create).toHaveBeenCalledWith('Missing page');
	});

	it('a viewer reads comments, and a commenter also writes them', () => {
		open('viewer');
		expect(find('block-comments')).toHaveLength(1); // only where there are some
		find('block-comments')[0].click();
		flushSync();
		expect(find('comment-thread')[0].textContent).toContain('why?');
		expect([...find('comment-input'), ...find('resolve-comment')]).toEqual([]);

		FakeSocket.last.access('commenter');
		expect(find('block-comments')).toHaveLength(allBlockDefinitions().length);
		expect(find('comment-input')).toHaveLength(1);
		expect(find('resolve-comment')).toHaveLength(1);
		expect(find('append-block')).toEqual([]);
	});
});

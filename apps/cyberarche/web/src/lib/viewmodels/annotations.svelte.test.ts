import { flushSync } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import * as api from '$lib/api/annotations';
import { ApiError } from '$lib/api/http';
import { makeAnchor } from '$lib/editor/anchor';
import { createAnnotations } from './annotations.svelte';

vi.mock('$lib/api/annotations');

const TEXT = 'The quick brown fox';

function annotation(id: string, quote: string, changes: Partial<api.Annotation> = {}): api.Annotation {
	const start = TEXT.indexOf(quote);
	return {
		id,
		document_id: 'doc-1',
		author_id: 'alice',
		anchor: makeAnchor('b1', TEXT, start, start + quote.length),
		colour: 'yellow',
		note: null,
		created_at: '',
		updated_at: '',
		...changes
	};
}

const paragraph = (id: string, text: unknown) => ({ id, type: 'paragraph', data: { text } });

function open(options: { canAnnotate?: boolean; isOwner?: boolean } = {}) {
	const editor = $state({
		documentId: 'doc-1',
		userId: 'alice',
		blocks: [paragraph('b1', TEXT)] as ReturnType<typeof paragraph>[],
		ready: true,
		canAnnotate: options.canAnnotate ?? true,
		isOwner: options.isOwner ?? false
	});
	return { editor, vm: createAnnotations(editor) };
}

const ids = (items: { id: string }[]) => items.map((item) => item.id);
const anchor = makeAnchor('b1', TEXT, 0, 3);

describe('annotations view model', () => {
	beforeEach(() => {
		vi.resetAllMocks();
		vi.mocked(api.listAnnotations).mockResolvedValue([]);
	});

	it('lists annotations in the order of the text, and those without it apart', async () => {
		vi.mocked(api.listAnnotations).mockResolvedValue([
			annotation('fox', 'fox'),
			annotation('quick', 'quick'),
			annotation('whole', 'The quick brown')
		]);
		const { editor, vm } = open();
		await vm.load();
		expect(ids(vm.attached)).toEqual(['whole', 'quick', 'fox']);
		expect(vm.count).toBe(3);

		editor.blocks = [paragraph('b0', 'a fox!'), paragraph('b1', 'nothing left')];
		expect(vm.attached).toEqual([]);
		expect(ids(vm.detached)).toEqual(['fox', 'quick', 'whole']);

		editor.blocks = [paragraph('b1', `😀 ${TEXT}`)];
		expect(vm.attached.map(({ place }) => place!.start)).toEqual([3, 7, 19]);
		expect(vm.detached).toEqual([]);
		expect(api.changeAnnotation).not.toHaveBeenCalled(); // readers cause no writes
	});

	it('gives no text for blocks that have none', () => {
		const { editor, vm } = open();
		editor.blocks = [paragraph('b1', 'text'), paragraph('b2', undefined), paragraph('b3', 7)];
		expect(['b1', 'b2', 'b3', 'b4'].map(vm.sourceOf)).toEqual(['text', null, null, null]);
	});

	it('creates, changes and deletes, and reads the list again', async () => {
		const { vm } = open();
		expect(await vm.create(anchor, 'green')).toBe(true);
		expect(api.createAnnotation).toHaveBeenCalledWith('doc-1', {
			anchor,
			colour: 'green',
			note: null
		});
		expect(await vm.update('a1', { note: null })).toBe(true);
		expect(api.changeAnnotation).toHaveBeenCalledWith('doc-1', 'a1', { note: null });
		expect(await vm.remove('a1')).toBe(true);
		expect(api.deleteAnnotation).toHaveBeenCalledWith('doc-1', 'a1');
		expect(api.listAnnotations).toHaveBeenCalledTimes(3);
		expect(vm.busy).toBe(false);
	});

	it('does one change at a time', async () => {
		let finish = () => {};
		vi.mocked(api.createAnnotation).mockReturnValue(
			new Promise((resolve) => (finish = () => resolve(annotation('a1', 'fox'))))
		);
		const { vm } = open();
		const first = vm.create(anchor, 'green');
		expect(vm.busy).toBe(true);
		expect(await vm.create(anchor, 'green')).toBe(false);
		finish();
		expect(await first).toBe(true);
		expect(api.createAnnotation).toHaveBeenCalledTimes(1);
	});

	it.each([
		[new ApiError(409, 'the selected text is no longer in the block'), 'Select it again'],
		[new ApiError(422, 'a note holds at most 8192 bytes'), 'a note holds at most 8192 bytes'],
		[new TypeError('Failed to fetch'), 'Failed to fetch']
	])('tells why a change failed, also after the list is read: %s', async (failure, message) => {
		vi.mocked(api.createAnnotation).mockRejectedValue(failure);
		const { vm } = open();
		expect(await vm.create(anchor, 'blue')).toBe(false);
		await vm.load();
		expect(vm.error).toContain(message);
		vm.clearError();
		expect(vm.error).toBeNull();
	});

	it('keeps the list when it cannot be read, until it can again', async () => {
		vi.mocked(api.listAnnotations).mockResolvedValueOnce([annotation('a1', 'fox')]);
		const { vm } = open();
		await vm.load();
		vi.mocked(api.listAnnotations).mockRejectedValueOnce(new TypeError('Failed to fetch'));
		await vm.load();
		expect(vm.error).toBe('Failed to fetch');
		expect(vm.count).toBe(1);
		await vm.load();
		expect(vm.error).toBeNull();
		expect(vm.count).toBe(0);
	});

	it('ignores an older answer that arrives last', async () => {
		let answer = (_: api.Annotation[]) => {};
		vi.mocked(api.listAnnotations)
			.mockReturnValueOnce(new Promise((resolve) => (answer = resolve)))
			.mockResolvedValueOnce([annotation('new', 'fox')]);
		const { vm } = open();
		const old = vm.load();
		await vm.load();
		answer([]);
		await old;
		expect(vm.count).toBe(1);
	});

	it.each([
		['the author who may annotate', { canAnnotate: true }, 'alice', true, true],
		['the author who can only read by now', { canAnnotate: false }, 'alice', false, true],
		['someone else', { canAnnotate: true }, 'bob', false, false],
		['an owner', { canAnnotate: true, isOwner: true }, 'bob', false, true]
	])('%s', (_, access, author_id, change, remove) => {
		const { vm } = open(access);
		const item = annotation('a1', 'fox', { author_id });
		expect(vm.canChange(item)).toBe(change);
		expect(vm.canDelete(item)).toBe(remove);
	});

	it('attaches an annotation to other text, and waits on after a failure', async () => {
		vi.mocked(api.listAnnotations).mockResolvedValue([
			annotation('mine', 'fox'),
			annotation('theirs', 'fox', { author_id: 'bob' })
		]);
		const { editor, vm } = open();
		await vm.load();
		vm.startAttaching('theirs');
		expect(vm.attaching).toBeNull();
		expect(await vm.attach(anchor)).toBe(false);

		vm.startAttaching('mine');
		vi.mocked(api.changeAnnotation).mockRejectedValueOnce(new ApiError(409, 'gone'));
		expect(await vm.attach(anchor)).toBe(false);
		expect(vm.attaching?.id).toBe('mine');
		expect(await vm.attach(anchor)).toBe(true);
		expect(api.changeAnnotation).toHaveBeenLastCalledWith('doc-1', 'mine', { anchor });
		expect(vm.attaching).toBeNull();

		vm.startAttaching('mine');
		editor.canAnnotate = false;
		expect(vm.attaching).toBeNull();
	});

	it('follows the text that a note is being written for', () => {
		const { editor, vm } = open();
		expect(vm.draftPlace).toBeNull();
		vm.setDraft(makeAnchor('b1', TEXT, 4, 9));
		editor.blocks = [paragraph('b1', `Oh. ${TEXT}`)];
		flushSync();
		expect(vm.draftPlace).toMatchObject({ start: 8, end: 13 });
	});

	it('asks to show an annotation each time it is chosen', () => {
		const { vm } = open();
		vm.reveal('a1');
		const first = vm.revealed;
		vm.reveal('a1');
		expect(vm.revealed).not.toBe(first);
		expect(vm.activeId).toBe('a1');
	});
});

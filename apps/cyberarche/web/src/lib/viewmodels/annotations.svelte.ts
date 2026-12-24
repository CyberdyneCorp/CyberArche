/** Annotations ViewModel (annotations spec): the highlights and notes of one
 * document, and where each of them is in the text now. Nothing here writes to the
 * document, whatever happens to the text. */

import { untrack } from 'svelte';

import {
	changeAnnotation,
	createAnnotation,
	deleteAnnotation,
	listAnnotations,
	type Anchor,
	type Annotation,
	type AnnotationChanges,
	type AnnotationColour
} from '$lib/api/annotations';
import { ApiError } from '$lib/api/http';
import { resolveAnchor, type Place } from '$lib/editor/anchor';
import type { EditorVM } from '$lib/viewmodels/editor.svelte';

export interface PlacedAnnotation extends Annotation {
	/** Null when its text is gone: the annotation is detached. */
	place: Place | null;
}

type AnnotatedEditor = Pick<
	EditorVM,
	'documentId' | 'userId' | 'blocks' | 'ready' | 'canAnnotate' | 'isOwner'
>;

function messageOf(error: unknown): string {
	if (error instanceof ApiError && error.status === 409) {
		return 'This text has changed in the meantime. Select it again.';
	}
	return error instanceof ApiError ? String(error.detail) : (error as Error).message;
}

export function createAnnotations(editor: AnnotatedEditor) {
	const { documentId, userId } = editor;
	let list = $state.raw<Annotation[]>([]);
	let error = $state<string | null>(null);
	let loadError = $state<string | null>(null);
	let busy = $state(false);
	let activeId = $state<string | null>(null);
	let attachingId = $state<string | null>(null);
	let draft = $state.raw<Anchor | null>(null);
	let revealed = $state.raw<{ id: string } | null>(null);
	let latestLoad = 0;

	const texts = $derived(
		new Map(
			editor.blocks.flatMap(({ id, data }): [string, string][] =>
				typeof data?.text === 'string' ? [[id, data.text]] : []
			)
		)
	);
	const placed = $derived<PlacedAnnotation[]>(
		list.map((annotation) => ({ ...annotation, place: resolveAnchor(annotation.anchor, texts) }))
	);
	const attached = $derived.by(() => {
		const order = new Map([...texts.keys()].map((id, index) => [id, index]));
		const position = ({ place }: PlacedAnnotation) => order.get(place!.blockId)!;
		return placed
			.filter((item) => item.place)
			.sort((a, b) => position(a) - position(b) || a.place!.start - b.place!.start);
	});
	const detached = $derived(placed.filter((item) => !item.place));

	const canChange = (annotation: Annotation) =>
		editor.canAnnotate && annotation.author_id === userId;

	const attaching = $derived(
		placed.find((item) => item.id === attachingId && canChange(item)) ?? null
	);

	/** Several loads can be under way; only the last one started counts. */
	async function refresh(): Promise<void> {
		const load = ++latestLoad;
		try {
			const loaded = await listAnnotations(documentId);
			if (load !== latestLoad) return;
			list = loaded;
			loadError = null;
		} catch (err) {
			if (load === latestLoad) loadError = messageOf(err);
		}
	}

	async function change(action: () => Promise<unknown>): Promise<boolean> {
		if (busy) return false;
		busy = true;
		error = null;
		try {
			await action();
			return true;
		} catch (err) {
			error = messageOf(err);
			return false;
		} finally {
			// Also after a failure: the annotation may be gone.
			await refresh();
			busy = false;
		}
	}

	return {
		userId,
		/** Until the text is known, no annotation can be called detached. */
		get ready() {
			return editor.ready;
		},
		get count() {
			return list.length;
		},
		/** Those with a place, in the order of the document. */
		get attached() {
			return attached;
		},
		get detached() {
			return detached;
		},
		get error() {
			return error ?? loadError;
		},
		get busy() {
			return busy;
		},
		get canAnnotate() {
			return editor.canAnnotate;
		},
		canChange,
		canDelete: (annotation: Annotation) => editor.isOwner || annotation.author_id === userId,

		/** The stored text of a block; null for a block without text. */
		sourceOf: (blockId: string): string | null => texts.get(blockId) ?? null,

		/** The selection that a note is being written for, and where it is now. */
		get draftPlace(): Place | null {
			return draft && resolveAnchor(draft, texts);
		},
		setDraft(anchor: Anchor | null) {
			draft = anchor;
		},

		/** Views load from effects, which must not follow the access token. */
		load: () => untrack(refresh),
		clearError() {
			error = null;
		},

		create: (anchor: Anchor, colour: AnnotationColour, note: string | null = null) =>
			change(() => createAnnotation(documentId, { anchor, colour, note })),
		update: (id: string, changes: AnnotationChanges) =>
			change(() => changeAnnotation(documentId, id, changes)),
		remove: (id: string) => change(() => deleteAnnotation(documentId, id)),

		/** The annotation that waits for a new selection. */
		get attaching() {
			return attaching;
		},
		startAttaching(id: string) {
			error = null;
			attachingId = id;
		},
		stopAttaching() {
			attachingId = null;
		},
		async attach(anchor: Anchor): Promise<boolean> {
			const target = attaching;
			if (!target) return false;
			const done = await change(() => changeAnnotation(documentId, target.id, { anchor }));
			if (done) attachingId = null;
			return done;
		},

		/** The annotation that is emphasized in the text. */
		get activeId() {
			return activeId;
		},
		activate(id: string | null) {
			activeId = id;
		},
		/** A new object with each request to bring an annotation into view. */
		get revealed() {
			return revealed;
		},
		reveal(id: string) {
			activeId = id;
			revealed = { id };
		}
	};
}

export type AnnotationsVM = ReturnType<typeof createAnnotations>;

/** Editor ViewModel (block-editor spec 5.7): owns the Y.Doc binding,
 * block operations, undo/redo, focus, presence, and connection status.
 * Views render blocks through the registry and call commands here. */

import * as Y from 'yjs';

import {
	ArcheProvider,
	type PresencePeer,
	type ProviderStatus,
	type TokenSource
} from '$lib/crdt/provider';
import { replicaOf, type Replica } from '$lib/crdt/replica';
import { canAnnotate, canComment, canEdit } from '$lib/access';
import type { ShareRole } from '$lib/api/sharing';
import {
	allBlockDefinitions,
	markdownTransforms,
	newBlock,
	type BlockData,
	type BlockDefinition
} from '$lib/editor/registry';
import { linkIndex } from '$lib/viewmodels/link-index.svelte';
import { continueWriting, transformText } from '$lib/api/agent';

const LOCAL_ORIGIN = 'local';
// How long typing must pause before we ask the model to continue the block.
const CONTINUE_DEBOUNCE_MS = 600;
const PEER_COLORS = ['var(--rose)', 'var(--teal)', 'var(--blue)', 'var(--ok)'];

export function colorFor(userId: string): string {
	let hash = 0;
	for (const char of userId) hash = (hash * 31 + char.charCodeAt(0)) | 0;
	return PEER_COLORS[Math.abs(hash) % PEER_COLORS.length];
}

/** Replace the `[start, end)` slice of `text` with `replacement`. The inline
 * "Ask AI" transform applies its result over the selection this way, so the
 * edit goes through the normal (undoable, CRDT-synced) text-update path. */
export function spliceText(
	text: string,
	start: number,
	end: number,
	replacement: string
): string {
	return text.slice(0, start) + replacement + text.slice(end);
}

/** A single-block text selection eligible for the inline "Ask AI" transform. */
export interface SelectionTarget {
	blockId: string;
	start: number;
	end: number;
}

export function createEditor(
	documentId: string,
	tokens: TokenSource,
	userId: string,
	/** The role in the document's response, used until the connection tells one. */
	initialRole: ShareRole | null = null
) {
	const provider = new ArcheProvider(documentId, tokens, undefined, initialRole);
	const yblocks = provider.doc.getArray<Y.Map<unknown>>('blocks');
	const undoManager = new Y.UndoManager(yblocks, {
		trackedOrigins: new Set([LOCAL_ORIGIN])
	});

	let blocks = $state<BlockData[]>([]);
	let status = $state<ProviderStatus>('connecting');
	let peers = $state<PresencePeer[]>([]);
	let focusedId = $state<string | null>(null);
	let canUndo = $state(false);
	let canRedo = $state(false);
	// Bumped on every undo/redo so focused contenteditable fields re-sync their
	// DOM from the model. Remote edits do NOT bump it (they stay caret-safe per
	// the block-level LWW rule, D-9), so only a local undo/redo forces a refresh.
	let historyRevision = $state(0);
	let role = $state<ShareRole | null>(initialRole);
	// The server refused an edit or the connection; holds until it tells a role.
	let denied = $state(false);
	const readOnly = $derived(denied || !canEdit(role));
	let accessEnded = $state(false);
	let unsentEdits = $state(false);
	let ready = $state(false);
	let annotationsRevision = $state(0);
	let replica: Replica | null = null; // what blocks write to while read-only
	let slashFor = $state<string | null>(null); // block id with an open slash menu
	let slashQuery = $state('');
	let linkFor = $state<string | null>(null); // block id with an open [[ menu
	let linkQuery = $state('');
	// Inline "Ask AI" transform: pending while the LLM call is in flight.
	let selectionPending = $state(false);
	// "Continue writing" ghost text: the dimmed suggestion shown at a block's end.
	// `basedOn` is the block text the suggestion was computed for — accept re-checks
	// it so a stale suggestion is never inserted after the block has changed.
	let ghost = $state<{ blockId: string; basedOn: string; text: string } | null>(null);
	let continueTimer: ReturnType<typeof setTimeout> | null = null;
	let continueToken = 0; // bumped per request so late responses can be discarded

	function mirror(): void {
		blocks = yblocks.toArray().map((item) => item.toJSON() as BlockData);
	}
	function textOf(id: string): string {
		const block = blocks.find((b) => b.id === id);
		return String((block?.data as { text?: string })?.text ?? '');
	}
	async function fetchContinuation(
		blockId: string,
		precedingText: string,
		token: number
	): Promise<void> {
		const { text } = await continueWriting(documentId, precedingText);
		// Discard if superseded by a newer request, empty, or the block changed.
		if (token !== continueToken || !text || textOf(blockId) !== precedingText) return;
		ghost = { blockId, basedOn: precedingText, text };
	}
	function refreshHistory(): void {
		canUndo = undoManager.undoStack.length > 0;
		canRedo = undoManager.redoStack.length > 0;
	}

	yblocks.observeDeep(mirror);
	mirror();
	undoManager.on('stack-item-added', refreshHistory);
	undoManager.on('stack-item-popped', refreshHistory);

	provider.onStatus = (next) => (status = next);
	provider.onPeers = (next) => (peers = next.filter((p) => p.user_id !== userId));
	provider.onUnsent = (next) => (unsentEdits = next);
	provider.onDenied = () => {
		denied = true;
		closeEditing();
	};
	provider.onAccessEnded = () => (accessEnded = true);
	provider.onAccess = (next) => {
		role = next;
		denied = false;
		if (readOnly) closeEditing();
		else if (provider.synced) vm.ensureNotEmpty();
	};
	provider.onAnnotationsChanged = () => annotationsRevision++;
	provider.onSynced = () => {
		ready = true;
		annotationsRevision++; // changes made while disconnected were not told
		// Seed an empty document only once the server state is known.
		vm.ensureNotEmpty();
	};

	function closeEditing(): void {
		focusedId = null;
		vm.closeSlash();
		vm.closeLink();
		vm.dismissContinuation();
	}

	function indexOf(id: string): number {
		return yblocks.toArray().findIndex((item) => item.get('id') === id);
	}

	function toYMap(block: BlockData): Y.Map<unknown> {
		const map = new Y.Map<unknown>();
		map.set('id', block.id);
		map.set('type', block.type);
		map.set('data', block.data);
		return map;
	}

	/** Every command changes the document through here. */
	function transact(fn: () => void): void {
		if (readOnly) return;
		provider.doc.transact(fn, LOCAL_ORIGIN);
	}

	const vm = {
		get blocks() {
			return blocks;
		},
		get status() {
			return status;
		},
		get peers() {
			return peers;
		},
		get focusedId() {
			return focusedId;
		},
		get canUndo() {
			return canUndo;
		},
		get canRedo() {
			return canRedo;
		},
		/** Increments on each undo/redo; contenteditable fields watch it to force
		 * a DOM re-sync even while focused. */
		get historyRevision() {
			return historyRevision;
		},
		/** True until the caller's role is known, and while it is below `editor`. */
		get readOnly() {
			return readOnly;
		},
		get canComment() {
			return canComment(role);
		},
		get canAnnotate() {
			return canAnnotate(role);
		},
		get isOwner() {
			return role === 'owner';
		},
		/** Whether the document's content has been received from the server. */
		get ready() {
			return ready;
		},
		/** Increments when the annotations have to be read again. */
		get annotationsRevision() {
			return annotationsRevision;
		},
		/** The caller may not read the document any more. */
		get accessEnded() {
			return accessEnded;
		},
		/** The document on screen has edits that the server will not take. */
		get unsentEdits() {
			return unsentEdits;
		},
		/** The shared Y.Doc — heavy blocks (whiteboard) attach their own
		 * fine-grained structures to it. While read-only it is a copy that is never
		 * sent, so blocks must take it again when `readOnly` changes. */
		get doc() {
			if (!readOnly) return provider.doc;
			replica ??= replicaOf(provider.doc);
			return replica.doc;
		},
		userId,
		documentId,

		/** Insert a new block after `afterId` (or append); returns its id. */
		insertAfter(afterId: string | null, type: string): string {
			const block = newBlock(type);
			transact(() => {
				const index = afterId === null ? yblocks.length : indexOf(afterId) + 1;
				yblocks.insert(index === 0 ? yblocks.length : index, [toYMap(block)]);
			});
			focusedId = block.id;
			return block.id;
		},

		/** Append already-typed blocks (e.g. an agent answer) to the local
		 * document as one undo step. Applying locally — not via the server —
		 * means they appear immediately and sync through the normal update
		 * flow, so an offline connection no longer hides an insert. */
		insertBlocks(incoming: BlockData[]): void {
			if (incoming.length === 0) return;
			undoManager.stopCapturing();
			transact(() => {
				for (const block of incoming) {
					yblocks.insert(yblocks.length, [toYMap(block)]);
				}
			});
			undoManager.stopCapturing();
			if (incoming.length > 0) focusedId = incoming[incoming.length - 1].id;
		},

		updateData(id: string, patch: Record<string, unknown>): void {
			const index = indexOf(id);
			if (index < 0) return;
			const map = yblocks.get(index);
			transact(() => {
				map.set('data', { ...(map.get('data') as object), ...patch });
			});
		},

		/** Turn a block into another type (markdown shortcuts, slash menu). */
		transform(id: string, type: string, data: Record<string, unknown>): void {
			const index = indexOf(id);
			if (index < 0) return;
			const map = yblocks.get(index);
			transact(() => {
				map.set('type', type);
				map.set('data', data);
			});
			focusedId = id;
		},

		/** Change a heading's level (H1–H4), turning a non-heading into a heading
		 * first while preserving its text. */
		setHeadingLevel(id: string, level: number): void {
			const block = blocks.find((b) => b.id === id);
			if (!block) return;
			if (block.type === 'heading') {
				vm.updateData(id, { level });
			} else {
				const text = String((block.data as { text?: string })?.text ?? '');
				vm.transform(id, 'heading', { text, level });
			}
			focusedId = id;
		},

		/** Turn a text-family block into another text-family type, preserving its
		 * text (Text/list/to-do/quote/callout — all keyed on `data.text`). */
		turnInto(id: string, type: string): void {
			const block = blocks.find((b) => b.id === id);
			if (!block) return;
			const text = String((block.data as { text?: string })?.text ?? '');
			vm.transform(id, type, { ...newBlock(type).data, text });
		},

		/** Insert a copy of a block just after it, with a fresh id. One undo step. */
		duplicate(id: string): string | null {
			const index = indexOf(id);
			if (index < 0) return null;
			const snapshot = yblocks.get(index).toJSON() as BlockData;
			const copy: BlockData = {
				id: crypto.randomUUID().replaceAll('-', ''),
				type: snapshot.type,
				data: structuredClone(snapshot.data)
			};
			undoManager.stopCapturing();
			transact(() => yblocks.insert(index + 1, [toYMap(copy)]));
			undoManager.stopCapturing();
			focusedId = copy.id;
			return copy.id;
		},

		/** Toggle a wrapping inline marker (e.g. `**` bold, `*` italic, `` ` ``
		 * code, `~~` strike) around the `[start, end)` slice of a text block's
		 * markdown source. Unwraps when the slice is already wrapped (markers just
		 * inside or just outside the selection). Returns the selection offsets over
		 * the updated source so the caller can restore the highlight. */
		toggleMark(
			id: string,
			marker: string,
			start: number,
			end: number
		): { start: number; end: number } {
			if (start >= end) return { start, end };
			const block = blocks.find((b) => b.id === id);
			const text = String((block?.data as { text?: string })?.text ?? '');
			const len = marker.length;
			const before = text.slice(0, start);
			const sel = text.slice(start, end);
			const after = text.slice(end);
			if (sel.length >= 2 * len && sel.startsWith(marker) && sel.endsWith(marker)) {
				vm.updateData(id, { text: before + sel.slice(len, -len) + after });
				return { start, end: end - 2 * len };
			}
			if (before.endsWith(marker) && after.startsWith(marker)) {
				vm.updateData(id, { text: before.slice(0, -len) + sel + after.slice(len) });
				return { start: start - len, end: end - len };
			}
			vm.updateData(id, { text: before + marker + sel + marker + after });
			return { start: start + len, end: end + len };
		},

		remove(id: string): { previousId: string | null } {
			const index = indexOf(id);
			if (index < 0) return { previousId: null };
			const previous = index > 0 ? (yblocks.get(index - 1).get('id') as string) : null;
			// Close the capture window first: Yjs merges operations within
			// ~500ms into one undo step, so a quick type-then-delete would be
			// undone as a single action and the block could not be recovered.
			// A deletion is always its own undo step (block-editor spec).
			undoManager.stopCapturing();
			transact(() => yblocks.delete(index, 1));
			undoManager.stopCapturing();
			focusedId = previous;
			return { previousId: previous };
		},

		/** Merge a block's text into the end of the previous block, then remove
		 * it (Backspace at block start). Returns the previous block's id and the
		 * caret offset (the join point). One undo step. No-op at the first block. */
		mergeWithPrevious(id: string): { previousId: string; caret: number } | null {
			const index = indexOf(id);
			if (index <= 0) return null;
			const previous = yblocks.get(index - 1);
			const current = yblocks.get(index);
			const previousData = (previous.get('data') as { text?: string }) ?? {};
			const currentData = (current.get('data') as { text?: string }) ?? {};
			const joinAt = (previousData.text ?? '').length;
			undoManager.stopCapturing();
			transact(() => {
				previous.set('data', {
					...previousData,
					text: (previousData.text ?? '') + (currentData.text ?? '')
				});
				yblocks.delete(index, 1);
			});
			undoManager.stopCapturing();
			const previousId = previous.get('id') as string;
			focusedId = previousId;
			return { previousId, caret: joinAt };
		},

		move(id: string, direction: -1 | 1): void {
			const index = indexOf(id);
			const target = index + direction;
			if (index < 0 || target < 0 || target >= yblocks.length) return;
			transact(() => {
				const snapshot = yblocks.get(index).toJSON() as BlockData;
				yblocks.delete(index, 1);
				yblocks.insert(target, [toYMap(snapshot)]);
			});
		},

		/** Split a paragraph-like block at a text offset (Enter mid-text). */
		splitText(id: string, before: string, after: string): string {
			vm.updateData(id, { text: before });
			const newId = vm.insertAfter(id, 'paragraph');
			vm.updateData(newId, { text: after });
			return newId;
		},

		focus(id: string | null): void {
			focusedId = id;
			if (id !== slashFor) vm.closeSlash();
			if (id !== linkFor) vm.closeLink();
			if (id !== ghost?.blockId) vm.dismissContinuation();
			provider.broadcastPresence(id, userId, colorFor(userId));
		},

		// ---- wikilink autocomplete (document-links spec) --------------------

		get linkFor() {
			return linkFor;
		},
		get linkQuery() {
			return linkQuery;
		},
		get linkMatches() {
			return linkIndex.matches(linkQuery);
		},
		closeLink(): void {
			linkFor = null;
			linkQuery = '';
		},
		/** Replace the in-progress `[[query` with `[[Title]]` and close the menu. */
		applyLink(title: string): void {
			const id = linkFor;
			if (!id) return;
			const block = blocks.find((b) => b.id === id);
			const text = String((block?.data as { text?: string })?.text ?? '');
			vm.updateData(id, { text: text.replace(/\[\[([^[\]]*)$/, `[[${title}]]`) });
			vm.closeLink();
			focusedId = id;
			historyRevision++; // force the focused field to re-sync from the model
		},

		// ---- slash menu + markdown shortcuts (block-editor spec 5.2) --------

		get slashFor() {
			return slashFor;
		},
		get slashQuery() {
			return slashQuery;
		},
		get slashMatches(): BlockDefinition[] {
			const query = slashQuery.toLowerCase();
			return allBlockDefinitions().filter(
				(d) =>
					!d.hidden &&
					(d.label.toLowerCase().includes(query) || d.type.includes(query))
			);
		},
		closeSlash(): void {
			slashFor = null;
			slashQuery = '';
		},
		applySlash(type: string): void {
			if (!slashFor) return;
			const id = slashFor;
			vm.closeSlash();
			const definition = newBlock(type);
			vm.transform(id, type, definition.data);
		},

		/** Route text input from paragraph-like blocks: opens the slash menu
		 * on "/", applies markdown-style prefixes, otherwise stores text. */
		handleTextInput(id: string, text: string): void {
			// Wikilink autocomplete: an unclosed `[[` at the caret (end of text).
			const linkOpen = /\[\[([^[\]]*)$/.exec(text);
			if (linkOpen) {
				linkFor = id;
				linkQuery = linkOpen[1];
				vm.closeSlash();
				vm.updateData(id, { text });
				return;
			}
			vm.closeLink();
			if (text.startsWith('/')) {
				slashFor = id;
				slashQuery = text.slice(1);
				vm.updateData(id, { text });
				return;
			}
			vm.closeSlash();
			for (const definition of markdownTransforms()) {
				const match = definition.markdownPrefix!.exec(text);
				if (match) {
					const rest = text.slice(match[0].length);
					vm.transform(id, definition.type, {
						...(definition.fromMarkdown?.(match) ?? definition.create()),
						text: rest
					});
					return;
				}
			}
			vm.updateData(id, { text });
		},

		// ---- inline "Ask AI" on selection (inline-ai-selection spec) --------

		/** True while a selection transform's LLM call is in flight. */
		get selectionPending() {
			return selectionPending;
		},

		/** Transform the selected `[start, end)` slice of a block via the LLM
		 * (rewrite/shorten/expand/fix/translate) and apply the result in place
		 * over the selection, through the same text-update path typing uses — so
		 * it is one undo step and syncs via the CRDT. Returns true on success. */
		async transformSelection(
			target: SelectionTarget,
			action: string,
			langTarget?: string
		): Promise<boolean> {
			if (readOnly || selectionPending) return false;
			const block = blocks.find((b) => b.id === target.blockId);
			const text = String((block?.data as { text?: string })?.text ?? '');
			const selected = text.slice(target.start, target.end);
			if (!selected.trim()) return false;
			selectionPending = true;
			try {
				const { text: result } = await transformText(
					documentId,
					action,
					selected,
					langTarget
				);
				vm.updateData(target.blockId, {
					text: spliceText(text, target.start, target.end, result)
				});
				focusedId = target.blockId;
				historyRevision++; // force the focused field to re-sync from the model
				return true;
			} finally {
				selectionPending = false;
			}
		},

		// ---- "continue writing" ghost text (continue-writing spec) ----------

		/** The block currently showing a ghost suggestion, or null. */
		get ghostFor(): string | null {
			return ghost?.blockId ?? null;
		},
		/** The dimmed continuation text to render after the caret (empty if none). */
		get ghostSuggestion(): string {
			return ghost?.text ?? '';
		},

		/** After typing pauses at the end of a non-empty block, ask the model to
		 * continue it and show the result as ghost text. Debounced; any new call
		 * (i.e. any further edit) drops the current suggestion and pending request,
		 * so a stale suggestion never lingers. */
		requestContinuation(blockId: string, precedingText: string): void {
			if (readOnly) return;
			vm.dismissContinuation();
			if (!precedingText.trim()) return;
			const token = ++continueToken;
			continueTimer = setTimeout(() => {
				continueTimer = null;
				void fetchContinuation(blockId, precedingText, token);
			}, CONTINUE_DEBOUNCE_MS);
		},

		/** Accept the ghost: append it to the block through the normal (undoable,
		 * CRDT-synced) text path. Re-checks the block still matches what the
		 * suggestion was computed for, so a changed block is never corrupted. */
		acceptContinuation(): void {
			if (!ghost) return;
			const { blockId, basedOn, text } = ghost;
			vm.dismissContinuation();
			const current = textOf(blockId);
			if (current !== basedOn) return; // stale — the block changed; drop it
			vm.updateData(blockId, { text: current + text });
			focusedId = blockId;
			historyRevision++; // force the focused field to re-sync from the model
		},

		/** Clear the ghost suggestion and cancel any pending request. */
		dismissContinuation(): void {
			if (continueTimer) {
				clearTimeout(continueTimer);
				continueTimer = null;
			}
			continueToken++; // invalidate any in-flight response
			ghost = null;
		},

		undo(): void {
			if (readOnly) return;
			undoManager.undo();
			refreshHistory();
			historyRevision++;
		},
		redo(): void {
			if (readOnly) return;
			undoManager.redo();
			refreshHistory();
			historyRevision++;
		},

		/** Seed an empty document with one paragraph so typing can start. */
		ensureNotEmpty(): void {
			if (!readOnly && yblocks.length === 0) vm.insertAfter(null, 'paragraph');
		},

		destroy(): void {
			vm.dismissContinuation();
			yblocks.unobserveDeep(mirror);
			replica?.stop();
			provider.destroy();
		}
	};
	return vm;
}

export type EditorVM = ReturnType<typeof createEditor>;

import { createRawSnippet, flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { documentTree } from '$lib/viewmodels/document-tree.svelte';
import { linkIndex } from '$lib/viewmodels/link-index.svelte';
import Layout from './+layout.svelte';
import Page from './+page.svelte';

/** What the pages of a workspace do for someone without a role in it. */

const hidden = vi.hoisted(() => () => ({ default: () => ({}) }));
vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ page: { params: { workspaceId: 'ws-1' } } }));
vi.mock('$lib/components/Sidebar.svelte', hidden);
vi.mock('$lib/components/GraphModal.svelte', hidden);
vi.mock('$lib/components/CommandPalette.svelte', hidden);
vi.mock('$lib/components/MeetingNotesModal.svelte', hidden);
vi.mock('$lib/components/SettingsModal.svelte', hidden);
vi.mock('$lib/components/WorkspaceChat.svelte', hidden);
vi.mock('$lib/viewmodels/session.svelte', () => ({
	session: { restoring: false, isAuthenticated: true, userId: 'me' }
}));
vi.mock('$lib/viewmodels/workspaces.svelte', () => ({ workspaces: { loaded: true } }));
vi.mock('$lib/viewmodels/teamspaces.svelte', () => ({
	createTeamspaces: () => ({ load: async () => {} })
}));
vi.mock('$lib/viewmodels/link-index.svelte', () => ({
	linkIndex: { load: vi.fn(), clear: vi.fn() }
}));

describe('workspace pages', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown> | null = null;

	beforeEach(() => {
		vi.clearAllMocks();
		target = document.createElement('div');
	});
	afterEach(() => {
		if (instance) unmount(instance);
		instance = null;
		vi.unstubAllGlobals();
	});

	/** The tree of a workspace that no other test has opened. */
	async function answer(workspace: string, status: number) {
		const reply = { ok: status < 400, status, json: async () => [] };
		vi.stubGlobal('fetch', vi.fn(async () => reply));
		await documentTree.open(workspace);
	}

	it.each([
		[200, true],
		[403, false]
	])('index the documents only for a member (%i: %s)', async (status, loads) => {
		await answer(`other-${status}`, status);
		const children = createRawSnippet(() => ({ render: () => '<p>page</p>' }));
		instance = mount(Layout, { target, props: { children } as never });
		await vi.waitFor(() => expect(documentTree.workspaceId).toBe('ws-1'));
		const settled = loads ? linkIndex.load : linkIndex.clear;
		await vi.waitFor(() => expect(settled).toHaveBeenCalled());
		await new Promise((resolve) => setTimeout(resolve, 5));
		expect(vi.mocked(linkIndex.load).mock.calls.length > 0).toBe(loads);
	});

	it.each([
		[200, false],
		[403, true]
	])('tell that only shared items are there (%i: %s)', async (status, told) => {
		await answer('ws-1', status);
		instance = mount(Page, { target });
		flushSync();
		expect(target.querySelector('[data-testid="shared-only"]') !== null).toBe(told);
		expect(target.textContent!.includes('New document')).toBe(!told);
	});
});

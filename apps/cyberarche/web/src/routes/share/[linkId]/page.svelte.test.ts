import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import Page from './+page.svelte';

const state = vi.hoisted(() => ({ goto: vi.fn(), signedIn: true }));
vi.mock('$app/navigation', () => ({ goto: state.goto }));
vi.mock('$app/state', () => ({ page: { params: { linkId: 'link-1' } } }));
vi.mock('$lib/viewmodels/session.svelte', () => ({
	session: {
		restoring: false,
		get isAuthenticated() {
			return state.signedIn;
		}
	}
}));

describe('share link page', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		target = document.createElement('div');
		state.goto.mockReset();
		state.signedIn = true;
	});
	afterEach(() => {
		unmount(instance);
		vi.unstubAllGlobals();
	});

	async function open(status = 200) {
		const answers: Record<string, unknown> = {
			'POST /api/v1/share-links/link-1/open': { document_id: 'doc-1', title: 'Plan' },
			'GET /api/v1/documents/doc-1': { id: 'doc-1', workspace_id: 'ws-2' }
		};
		const fetchMock = vi.fn(async (url: string, init?: RequestInit) => ({
			ok: status < 400,
			status,
			json: async () => answers[`${init?.method ?? 'GET'} ${url}`]
		}));
		vi.stubGlobal('fetch', fetchMock);
		instance = mount(Page, { target });
		flushSync();
		await new Promise((resolve) => setTimeout(resolve));
		flushSync();
		return fetchMock;
	}

	it('opens the link and goes to the document in its workspace', async () => {
		await open();
		expect(state.goto).toHaveBeenCalledWith('/w/ws-2/d/doc-1', { replaceState: true });
	});

	it('asks to sign in first, and to come back', async () => {
		state.signedIn = false;
		expect(await open()).not.toHaveBeenCalled();
		expect(state.goto).toHaveBeenCalledWith('/signin?next=%2Fshare%2Flink-1', {
			replaceState: true
		});
	});

	it.each([
		[403, 'revoked or have expired'],
		[404, 'no longer there'],
		[500, 'Try again later']
	])('explains a link that does not open (%i)', async (status, text) => {
		await open(status);
		expect(target.querySelector('[role="alert"]')!.textContent).toContain(text);
		expect(state.goto).not.toHaveBeenCalled();
	});
});

import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { dialogs } from '$lib/viewmodels/dialogs.svelte';
import { configureAuth } from '$lib/api/http';
import { createSession } from '$lib/viewmodels/session.svelte';
import { createSharing, type SharingVM } from '$lib/viewmodels/sharing.svelte';

// The dialog spins up two org-directory view-models on mount (picker search and
// email lookup); stub them so it mounts without touching the network.
const orgUsersStub = vi.hoisted(() => ({
	current: {} as Record<string, unknown>,
	directory: {} as Record<string, unknown>
}));
vi.mock('$lib/viewmodels/orgUsers.svelte', () => ({
	createOrgUsers: (options?: { loadAll?: boolean }) =>
		options?.loadAll ? orgUsersStub.directory : orgUsersStub.current
}));

import ConfirmDialog from './ConfirmDialog.svelte';
import ShareDialog from './ShareDialog.svelte';

const USER = (id: string, email: string | null = `${id}@acme.dev`) => ({
	id,
	email,
	avatar_url: null,
	is_active: true
});

const GRANT = (user_id: string, role = 'viewer') => ({
	user_id,
	role,
	granted_at: '2026-01-01T00:00:00Z'
});

function sharingStub(overrides: Record<string, unknown> = {}) {
	return {
		documentId: 'doc-1',
		grants: [],
		links: [],
		comments: [],
		error: null,
		invited: null,
		busy: false,
		canManage: true,
		loadAccess: vi.fn(),
		grant: vi.fn().mockResolvedValue(true),
		setRole: vi.fn().mockResolvedValue(true),
		removeGrant: vi.fn().mockResolvedValue(true),
		linkUrl: () => '',
		createLink: vi.fn(),
		revokeLink: vi.fn(),
		...overrides
	} as unknown as SharingVM;
}

describe('ShareDialog', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown> | null = null;

	beforeEach(() => {
		target = document.createElement('div');
		document.body.appendChild(target);
		orgUsersStub.current = {
			users: [],
			total: 0,
			loading: false,
			unavailable: false,
			error: null,
			load: vi.fn(),
			search: vi.fn()
		};
		orgUsersStub.directory = { users: [], load: vi.fn() };
	});
	afterEach(() => {
		dialogs.cancel();
		if (instance) unmount(instance);
		instance = null;
		target.remove();
		vi.clearAllMocks();
		vi.unstubAllGlobals();
	});

	function render(sharing: SharingVM) {
		const onclose = vi.fn();
		instance = mount(ShareDialog, { target, props: { sharing, onclose } });
		flushSync();
		return { onclose };
	}

	function find<T extends HTMLElement>(testid: string): T | null {
		return target.querySelector<T>(`[data-testid="${testid}"]`);
	}

	/** Let pending promises settle, then flush the resulting updates. */
	async function settle() {
		await new Promise((resolve) => setTimeout(resolve));
		flushSync();
	}

	function input(): HTMLInputElement {
		return target.querySelector<HTMLInputElement>('[data-testid="invite-user"]')!;
	}

	function type(value: string) {
		const field = input();
		field.value = value;
		field.dispatchEvent(new Event('input', { bubbles: true }));
		flushSync();
	}

	function submitInvite() {
		input().closest('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
		flushSync();
	}

	it('searches the directory as you type and invites the picked user', () => {
		orgUsersStub.current.users = [USER('u-ada', 'ada@acme.dev'), USER('u-bob', 'bob@acme.dev')];
		const sharing = sharingStub();
		render(sharing);

		expect(input().getAttribute('role')).toBe('combobox');
		type('ada');
		expect(orgUsersStub.current.search).toHaveBeenCalledWith('ada');

		const options = target.querySelectorAll<HTMLButtonElement>(
			'[data-testid="invite-user-option"]'
		);
		expect(options).toHaveLength(2);
		expect(options[0].textContent).toContain('ada@acme.dev');
		options[0].click();
		flushSync();
		expect(input().value).toBe('ada@acme.dev');

		submitInvite();
		expect(sharing.grant).toHaveBeenCalledWith('u-ada', 'editor');
	});

	it('gives someone the level Annotate, now or later', () => {
		orgUsersStub.current.users = [USER('u-ada')];
		const grants = [{ user_id: 'u-bob', role: 'viewer', granted_at: '2026-01-01T00:00:00Z' }];
		const sharing = sharingStub({ grants });
		render(sharing);

		type('ada');
		find<HTMLButtonElement>('invite-user-option')!.click();
		const choose = (testid: string) => {
			const select = find<HTMLSelectElement>(testid)!;
			select.value = 'annotator';
			select.dispatchEvent(new Event('change', { bubbles: true }));
			flushSync();
		};
		choose('invite-role');
		submitInvite();
		expect(sharing.grant).toHaveBeenCalledWith('u-ada', 'annotator');
		choose('grant-role');
		expect(sharing.setRole).toHaveBeenCalledWith('u-bob', 'annotator');
	});

	it('selecting with the keyboard fills the invite target', () => {
		orgUsersStub.current.users = [USER('u-ada'), USER('u-bob')];
		const sharing = sharingStub();
		render(sharing);

		type('a');
		const field = input();
		field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
		field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
		flushSync();

		submitInvite();
		expect(sharing.grant).toHaveBeenCalledWith('u-bob', 'editor');
	});

	it('falls back to raw-id entry when the directory is unavailable', () => {
		orgUsersStub.current.unavailable = true;
		const sharing = sharingStub();
		render(sharing);

		expect(input().placeholder).toContain('User id');
		type('raw-user-1');
		submitInvite();

		expect(sharing.grant).toHaveBeenCalledWith('raw-user-1', 'editor');
		// No way back to the picker while the directory is down.
		expect(target.querySelector('[data-testid="invite-user-search-directory"]')).toBeNull();
	});

	it('lets an org user switch to manual id entry and back', () => {
		orgUsersStub.current.users = [USER('u-ada')];
		const sharing = sharingStub();
		render(sharing);

		target
			.querySelector<HTMLButtonElement>('[data-testid="invite-user-manual"]')!
			.click();
		flushSync();
		expect(input().placeholder).toContain('User id');

		type('raw-user-2');
		submitInvite();
		expect(sharing.grant).toHaveBeenCalledWith('raw-user-2', 'editor');

		target
			.querySelector<HTMLButtonElement>('[data-testid="invite-user-search-directory"]')!
			.click();
		flushSync();
		expect(input().getAttribute('role')).toBe('combobox');
	});

	it('does not invite without a selected target', () => {
		orgUsersStub.current.users = [USER('u-ada')];
		const sharing = sharingStub();
		render(sharing);

		type('ada');
		submitInvite();

		expect(sharing.grant).not.toHaveBeenCalled();
	});

	it('inviting from a document never calls the workspace invite', async () => {
		const calls: string[] = [];
		vi.stubGlobal(
			'fetch',
			vi.fn(async (url: string, init?: RequestInit) => {
				calls.push(`${init?.method ?? 'GET'} ${url}`);
				return { ok: true, status: 200, json: async () => [] };
			})
		);
		orgUsersStub.current.unavailable = true;
		render(createSharing('doc-1'));
		await settle();

		type('carol');
		submitInvite();
		await settle();

		expect(calls).toContain('POST /api/v1/documents/doc-1/grants');
		expect(calls.filter((call) => call.includes('/workspaces/'))).toEqual([]);
		expect(find('invite-ok')!.textContent).toContain('carol');
		expect(input().value).toBe('');
	});

	it('keeps the typed target when the invitation fails', async () => {
		orgUsersStub.current.unavailable = true;
		render(sharingStub({ grant: vi.fn().mockResolvedValue(false) }));

		type('carol');
		submitInvite();
		await settle();

		expect(input().value).toBe('carol');
	});

	it('states what an invitation covers and what revoking a link does', () => {
		render(sharingStub());

		expect(find('invite-scope')!.textContent).toContain('this document only');
		expect(find('link-scope')!.textContent).toContain('removes the access it gave');
	});

	it('lists people by directory email, or by id when it is unknown', () => {
		orgUsersStub.directory.users = [USER('u-ada', 'ada@acme.dev'), USER('u-anon', null)];
		render(
			sharingStub({ grants: [GRANT('u-ada', 'editor'), GRANT('u-anon'), GRANT('u-outside')] })
		);

		const rows = [...target.querySelectorAll('[data-testid="document-grant"]')];
		expect(rows.map((row) => row.querySelector('.who')!.textContent)).toEqual([
			'ada@acme.dev',
			'u-anon',
			'u-outside'
		]);
		const role = find<HTMLSelectElement>('grant-role')!;
		expect(role.value).toBe('editor');
		expect(role.getAttribute('aria-label')).toBe('Role for ada@acme.dev');
		expect(find('grant-remove')!.getAttribute('aria-label')).toBe(
			'Remove access for ada@acme.dev'
		);
	});

	function pickRole(value: string): HTMLSelectElement {
		const select = find<HTMLSelectElement>('grant-role')!;
		select.value = value;
		select.dispatchEvent(new Event('change', { bubbles: true }));
		return select;
	}

	it('changes a role', async () => {
		const sharing = sharingStub({ grants: [GRANT('u-ada')] });
		render(sharing);

		pickRole('editor');
		await settle();

		expect(sharing.setRole).toHaveBeenCalledWith('u-ada', 'editor');
	});

	it('restores the role select when the change is rejected', async () => {
		render(
			sharingStub({ grants: [GRANT('u-ada')], setRole: vi.fn().mockResolvedValue(false) })
		);

		const select = pickRole('owner');
		await settle();

		expect(select.value).toBe('viewer');
	});

	it('asks before removing a person', async () => {
		const sharing = sharingStub({ grants: [GRANT('u-ada')] });
		render(sharing);

		find('grant-remove')!.click();
		expect(dialogs.current?.message).toContain('u-ada');
		dialogs.cancel();
		await settle();
		expect(sharing.removeGrant).not.toHaveBeenCalled();

		find('grant-remove')!.click();
		dialogs.accept();
		await settle();
		expect(sharing.removeGrant).toHaveBeenCalledWith('u-ada');
	});

	it('explains to a non-owner that the owner manages access, without an error', () => {
		const sharing = sharingStub({ canManage: false });
		render(sharing);

		expect(sharing.loadAccess).toHaveBeenCalledOnce();
		expect(find('owner-only')!.textContent).toContain('Only an owner');
		expect(find('invite-user')).toBeNull();
		expect(find('create-link')).toBeNull();
		expect(target.querySelector('[role="alert"]')).toBeNull();
		expect(orgUsersStub.current.load).not.toHaveBeenCalled();
		expect(orgUsersStub.directory.load).not.toHaveBeenCalled();
	});

	it('shows a failure to load access', () => {
		render(sharingStub({ canManage: null, error: 'offline' }));

		expect(target.querySelector('[role="alert"]')!.textContent).toBe('offline');
		expect(find('owner-only')).toBeNull();
	});

	it('Escape closes the dialog, but not while a confirmation is open', () => {
		const { onclose } = render(sharingStub({ grants: [GRANT('u-ada')] }));
		const escape = () =>
			window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));

		find('grant-remove')!.click();
		escape();
		expect(onclose).not.toHaveBeenCalled();

		dialogs.cancel();
		escape();
		expect(onclose).toHaveBeenCalledOnce();
	});

	// Regression: the confirmation never had the focus, so Escape did nothing.
	it('Escape closes only the confirmation, and gives the focus back', async () => {
		const confirmation = mount(ConfirmDialog, { target });
		const sharing = sharingStub({ grants: [GRANT('u-ada')] });
		const { onclose } = render(sharing);
		const remove = find('grant-remove')!;
		remove.focus();
		remove.click();
		flushSync();

		expect(document.activeElement).toBe(find('confirm-dialog'));
		document.activeElement!.dispatchEvent(
			new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
		);
		await settle();

		expect(find('confirm-dialog')).toBeNull();
		expect(document.activeElement).toBe(remove);
		expect(onclose).not.toHaveBeenCalled();
		expect(sharing.removeGrant).not.toHaveBeenCalled();
		unmount(confirmation);
	});

	// Regression: the refresh loaded the dialog again and cleared the outcome.
	it.each([
		[201, 'invite-ok', 'carol'],
		[422, null, 'nope']
	])('shows the outcome (%i) of an invitation during which the token expired', async (status, testid, text) => {
		let expired = false;
		const reply = (body: unknown, code = 200) => ({
			ok: code < 400,
			status: code,
			json: async () => body
		});
		let grantLoads = 0;
		vi.stubGlobal(
			'fetch',
			vi.fn(async (url: string, init?: RequestInit) => {
				if (url.includes('/auth/')) {
					expired = false;
					return reply({ access_token: `token-${Math.random()}` });
				}
				if (expired) return reply({ detail: 'expired' }, 401);
				if (init?.method === 'POST') {
					return reply(status === 201 ? GRANT('carol') : { detail: 'nope' }, status);
				}
				if (url.endsWith('/grants')) grantLoads += 1;
				return reply([]);
			})
		);
		const session = createSession();
		await session.tryRefresh();
		orgUsersStub.current.unavailable = true;
		render(createSharing('doc-1'));
		await settle();

		type('carol');
		expired = true;
		submitInvite();
		await settle();
		await settle();

		const shown = testid ? find(testid) : target.querySelector('[role="alert"]');
		expect(shown!.textContent).toContain(text);
		// Once on opening, and once after the change.
		expect(grantLoads).toBe(2);
		configureAuth({ getAccessToken: () => null, tryRefresh: async () => false });
	});
});

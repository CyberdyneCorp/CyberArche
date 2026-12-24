import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { dialogs } from '$lib/viewmodels/dialogs.svelte';
import { configureAuth } from '$lib/api/http';
import { createSession } from '$lib/viewmodels/session.svelte';
import { createAccess, type AccessVM, type Person } from '$lib/viewmodels/access.svelte';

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

const GRANT = (
	user_id: string,
	granted: Person['granted'] = 'viewer',
	elsewhere: Person['elsewhere'] = []
): Person => ({ user_id, role: granted ?? elsewhere[0].role, granted, elsewhere });

const FROM_FOLDER = { kind: 'folder', id: 'f-1', name: 'Plans', role: 'editor' } as const;
const DOCUMENT = { kind: 'document', id: 'doc-1', name: 'Doc' } as const;

function accessStub(overrides: Record<string, unknown> = {}) {
	return {
		target: DOCUMENT,
		given: [],
		inherited: [],
		complete: true,
		links: [],
		error: null,
		invited: null,
		busy: false,
		canManage: true,
		load: vi.fn(),
		grant: vi.fn().mockResolvedValue(true),
		setRole: vi.fn().mockResolvedValue(true),
		remove: vi.fn().mockResolvedValue(true),
		linkUrl: () => '',
		createLink: vi.fn(),
		revokeLink: vi.fn(),
		...overrides
	} as unknown as AccessVM;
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

	function render(access: AccessVM) {
		const onclose = vi.fn();
		instance = mount(ShareDialog, { target, props: { access, onclose } });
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

	/** Search for someone and take the first person found. */
	function pick(query: string) {
		type(query);
		find('invite-user-option')!.click();
		flushSync();
	}

	function submitInvite() {
		input().closest('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
		flushSync();
	}

	it('searches the directory as you type and invites the picked user', () => {
		orgUsersStub.current.users = [USER('u-ada', 'ada@acme.dev'), USER('u-bob', 'bob@acme.dev')];
		const access = accessStub();
		render(access);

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
		expect(access.grant).toHaveBeenCalledWith('u-ada', 'editor');
	});

	it('gives someone the level Annotate, now or later', () => {
		orgUsersStub.current.users = [USER('u-ada')];
		const given = [GRANT('u-bob')];
		const access = accessStub({ given });
		render(access);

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
		expect(access.grant).toHaveBeenCalledWith('u-ada', 'annotator');
		choose('grant-role');
		expect(access.setRole).toHaveBeenCalledWith('u-bob', 'annotator');
	});

	it('selecting with the keyboard fills the invite target', () => {
		orgUsersStub.current.users = [USER('u-ada'), USER('u-bob')];
		const access = accessStub();
		render(access);

		type('a');
		const field = input();
		field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }));
		field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
		flushSync();

		submitInvite();
		expect(access.grant).toHaveBeenCalledWith('u-bob', 'editor');
	});

	it('says that the directory cannot be reached, and offers no other way to invite', () => {
		orgUsersStub.current.unavailable = true;
		const access = accessStub();
		render(access);

		expect(find('invite-user-problem')!.textContent).toBe(
			'The directory cannot be reached. Try again later.'
		);
		type('raw-user-1');
		submitInvite();
		expect(access.grant).not.toHaveBeenCalled();
		expect(target.textContent).not.toMatch(/user id/i);
	});

	it('does not invite without a selected target', () => {
		orgUsersStub.current.users = [USER('u-ada')];
		const access = accessStub();
		render(access);

		type('ada');
		submitInvite();

		expect(access.grant).not.toHaveBeenCalled();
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
		orgUsersStub.current.users = [USER('carol', null)];
		render(createAccess(DOCUMENT));
		await settle();

		pick('carol');
		submitInvite();
		await settle();

		expect(calls).toContain('POST /api/v1/documents/doc-1/grants');
		expect(calls.filter((call) => call.includes('/workspaces/'))).toEqual([]);
		expect(find('invite-ok')!.textContent).toContain('carol');
		expect(input().value).toBe('');
	});

	it('keeps the picked person when the invitation fails', async () => {
		orgUsersStub.current.users = [USER('carol', null)];
		render(accessStub({ grant: vi.fn().mockResolvedValue(false) }));

		pick('carol');
		submitInvite();
		await settle();

		expect(input().value).toBe('carol');
	});

	it('states what an invitation covers and what revoking a link does', () => {
		render(accessStub());

		expect(find('invite-scope')!.textContent).toContain('this document only');
		expect(find('link-scope')!.textContent).toContain('removes the access it gave');
		expect(find('strongest-wins')!.textContent).toMatch(/a lower role here does not reduce/);
	});

	it('lists people by directory email, or by id when it is unknown', () => {
		orgUsersStub.directory.users = [USER('u-ada', 'ada@acme.dev'), USER('u-anon', null)];
		render(
			accessStub({ given: [GRANT('u-ada', 'editor'), GRANT('u-anon'), GRANT('u-outside')] })
		);

		const rows = [...target.querySelectorAll('[data-testid="access-given"]')];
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
		const access = accessStub({ given: [GRANT('u-ada')] });
		render(access);

		pickRole('editor');
		await settle();

		expect(access.setRole).toHaveBeenCalledWith('u-ada', 'editor');
	});

	it('restores the role select when the change is rejected', async () => {
		render(
			accessStub({ given: [GRANT('u-ada')], setRole: vi.fn().mockResolvedValue(false) })
		);

		const select = pickRole('owner');
		await settle();

		expect(select.value).toBe('viewer');
	});

	it('asks before removing a person', async () => {
		const access = accessStub({ given: [GRANT('u-ada')] });
		render(access);

		find('grant-remove')!.click();
		expect(dialogs.current?.message).toContain('u-ada');
		dialogs.cancel();
		await settle();
		expect(access.remove).not.toHaveBeenCalled();

		find('grant-remove')!.click();
		dialogs.accept();
		await settle();
		expect(access.remove).toHaveBeenCalledWith('u-ada');
	});

	it('explains to a non-owner that the owner manages access, without an error', () => {
		const access = accessStub({ canManage: false });
		render(access);

		expect(access.load).toHaveBeenCalledOnce();
		expect(find('owner-only')!.textContent).toContain('Only an owner');
		expect(find('invite-user')).toBeNull();
		expect(find('create-link')).toBeNull();
		expect(target.querySelector('[role="alert"]')).toBeNull();
		expect(orgUsersStub.current.load).not.toHaveBeenCalled();
		expect(orgUsersStub.directory.load).not.toHaveBeenCalled();
	});

	it('shows a failure to load access', () => {
		render(accessStub({ canManage: null, error: 'offline' }));

		expect(target.querySelector('[role="alert"]')!.textContent).toBe('offline');
		expect(find('owner-only')).toBeNull();
	});

	it('Escape closes the dialog, but not while a confirmation is open', () => {
		const { onclose } = render(accessStub({ given: [GRANT('u-ada')] }));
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
		const access = accessStub({ given: [GRANT('u-ada')] });
		const { onclose } = render(access);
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
		expect(access.remove).not.toHaveBeenCalled();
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
		let loads = 0;
		vi.stubGlobal(
			'fetch',
			vi.fn(async (url: string, init?: RequestInit) => {
				if (url.includes('/auth/')) {
					expired = false;
					return reply({ access_token: `token-${Math.random()}` });
				}
				if (expired) return reply({ detail: 'expired' }, 401);
				if (init?.method === 'POST') {
					return reply(status === 201 ? {} : { detail: 'nope' }, status);
				}
				if (url.endsWith('/access')) loads += 1;
				return reply([]);
			})
		);
		const session = createSession();
		await session.tryRefresh();
		orgUsersStub.current.users = [USER('carol', null)];
		render(createAccess(DOCUMENT));
		await settle();

		pick('carol');
		expired = true;
		submitInvite();
		await settle();
		await settle();

		const shown = testid ? find(testid) : target.querySelector('[role="alert"]');
		expect(shown!.textContent).toContain(text);
		// Once on opening, and once after the change.
		expect(loads).toBe(2);
		configureAuth({ getAccessToken: () => null, tryRefresh: async () => false });
	});

	it('shows who has access and from where', () => {
		orgUsersStub.directory.users = [USER('u-ada'), USER('u-bob')];
		render(
			accessStub({
				given: [GRANT('u-ada', 'viewer', [FROM_FOLDER])],
				inherited: [
					GRANT('u-bob', null, [
						FROM_FOLDER,
						{ kind: 'link', id: 'l', name: null, role: 'viewer' }
					])
				]
			})
		);

		const [given, inherited] = [find('access-given')!, find('access-inherited')!];
		expect(given.textContent).toContain('Also: Write from the folder “Plans”');
		expect(inherited.textContent).toContain('u-bob@acme.dev');
		expect(inherited.querySelector('.chip')!.textContent).toBe('Write');
		expect(inherited.textContent).toContain(
			'Write from the folder “Plans” · Read from a share link'
		);
		expect(inherited.querySelector('select, button')).toBeNull();
	});

	it.each<[string, Partial<Record<string, unknown>>, Person, string]>([
		['nothing', {}, GRANT('u-ada'), 'no longer have access'],
		['a folder', {}, GRANT('u-ada', 'viewer', [FROM_FOLDER]), 'still have access: Write from the folder “Plans”'],
		['what cannot be known', { complete: false }, GRANT('u-ada'), 'from elsewhere stays']
	])('says before removing a person that %s is left', (_, state, person, text) => {
		render(accessStub({ given: [person], ...state }));
		find('grant-remove')!.click();
		expect(dialogs.current?.message).toContain(text);
	});

	it('a folder is shared with everything in it, and has no links', () => {
		render(accessStub({ target: { kind: 'folder', id: 'f-1', name: 'Plans' } }));

		expect(target.querySelector('h2')!.textContent).toBe('Share “Plans”');
		expect(find('invite-scope')!.textContent).toMatch(/everything in this folder.*added\s+later/s);
		expect(find('create-link')).toBeNull();
		const levels = [...find<HTMLSelectElement>('invite-role')!.options].map((o) => o.text);
		expect(levels).toEqual(['Read', 'Comment', 'Annotate', 'Write', 'Owner']);
	});

	it('says that access from elsewhere is not known', () => {
		render(accessStub({ complete: false }));
		expect(find('incomplete')).not.toBeNull();
	});
});

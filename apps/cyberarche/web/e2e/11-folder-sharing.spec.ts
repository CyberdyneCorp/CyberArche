import { expect, test, type Browser, type Page } from '@playwright/test';

import { API, authHeaders, loadSession, signIn } from './session';

/** What is shared with someone who has no role in the workspace.
 *
 * Needs a second account in the same organization as the first one. */

const EMAIL = process.env.CYBERARCHE_IT_EMAIL ?? '';
const PASSWORD = process.env.CYBERARCHE_IT_PASSWORD ?? '';
const OTHER_EMAIL = process.env.CYBERARCHE_IT_OTHER_EMAIL ?? '';
const OTHER_PASSWORD = process.env.CYBERARCHE_IT_OTHER_PASSWORD ?? '';

test.skip(
	!EMAIL || !PASSWORD || !OTHER_EMAIL || !OTHER_PASSWORD,
	'CYBERARCHE_IT_EMAIL / _PASSWORD and _OTHER_EMAIL / _OTHER_PASSWORD not configured'
);

/** Lost access is noticed at the next check of the connection, every 20 s. */
const NEXT_CHECK = { timeout: 30_000 };
const PNG = Buffer.from(
	'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC',
	'base64'
);

test.describe.configure({ mode: 'serial' });

test.describe('sharing with someone outside the workspace', () => {
	let owner: Page;
	let other: Page;

	async function signInBoth(browser: Browser) {
		({ page: owner } = await signIn(browser, EMAIL, PASSWORD));
		({ page: other } = await signIn(browser, OTHER_EMAIL, OTHER_PASSWORD));
	}
	test.beforeAll(async ({ browser }) => signInBoth(browser));
	test.afterAll(async () => {
		await owner?.context().close();
		await other?.context().close();
	});

	test('a shared folder opens what is nested in it until the share is removed', async ({
		request
	}) => {
		test.setTimeout(150_000);
		const create = async (path: string, data: Record<string, unknown>) => {
			const headers = authHeaders(loadSession());
			const response = await request.post(`${API}/api/v1/${path}`, { data, headers });
			expect(response.ok(), path).toBe(true);
			return response.json();
		};
		const workspace_id = (await create('workspaces', { name: 'Folder sharing E2E' })).id;
		const folders = `workspaces/${workspace_id}/folders`;
		const name = `Plans ${Date.now()}`;
		const outer = await create(folders, { name });
		const inner = await create(folders, { name: 'Drafts', parent_folder_id: outer.id });
		const nested = await create('documents', {
			workspace_id,
			title: 'Nested plan',
			folder_id: inner.id
		});

		await owner.goto(`/w/${workspace_id}/d/${nested.id}`);
		await owner.locator('.editable').first().fill('Written by the owner');
		await owner.getByTestId('append-block').click();
		await owner.keyboard.type('/image');
		await owner.keyboard.press('Enter');
		await owner
			.getByTestId('image-file-input')
			.setInputFiles({ name: 'dot.png', mimeType: 'image/png', buffer: PNG });
		await expect(owner.getByTestId('auth-image')).toBeVisible();

		const row = owner.getByTestId('folder-row').filter({ hasText: name });
		await row.hover();
		await row.getByTestId('folder-menu').click();
		await owner.getByTestId('folder-share').click();
		const dialog = owner.getByTestId('share-dialog');
		await dialog.getByTestId('invite-user').fill(OTHER_EMAIL);
		await dialog.getByTestId('invite-user-option').filter({ hasText: OTHER_EMAIL }).click();
		await dialog.getByTestId('invite-role').selectOption('viewer');
		await dialog.getByRole('button', { name: 'Invite' }).click();
		await expect(dialog.getByTestId('access-given').filter({ hasText: OTHER_EMAIL })).toBeVisible();
		await dialog.getByLabel('Close').click();

		await other.goto(`/w/${workspace_id}`);
		await expect(other.getByTestId('shared-only')).toBeVisible();
		await expect(other.getByTestId('new-document')).toHaveCount(0);
		const shared = other.getByRole('navigation', { name: 'Shared with me' });
		for (const folder of [name, 'Drafts']) {
			await shared
				.getByTestId('folder-row')
				.filter({ hasText: folder })
				.getByLabel('Expand')
				.click();
		}
		await shared.getByText('Nested plan').click();
		await expect(other.locator('.editable').first()).toHaveText('Written by the owner');
		await expect(other.getByTestId('read-only')).toBeVisible();
		await expect(other.getByTestId('auth-image')).toBeVisible();

		// The document tells its owner where the access comes from.
		await owner.getByTestId('share-open').click();
		const inherited = dialog.getByTestId('access-inherited').filter({ hasText: OTHER_EMAIL });
		await expect(inherited).toContainText(`Read from the folder “${name}”`);
		await dialog.getByLabel('Close').click();

		await row.hover();
		await row.getByTestId('folder-menu').click();
		await owner.getByTestId('folder-share').click();
		await dialog
			.getByTestId('access-given')
			.filter({ hasText: OTHER_EMAIL })
			.getByTestId('grant-remove')
			.click();
		await owner.getByTestId('dialog-confirm').click();
		await expect(dialog.getByTestId('no-grants')).toBeVisible();

		await expect(other.getByTestId('document-closed')).toHaveText(
			/You no longer have access/,
			NEXT_CHECK
		);
		await expect(other.locator('.editable')).toHaveCount(0);
		await other.reload();
		await expect(other.getByTestId('document-closed')).toContainText('do not have access');
	});

	test('a share link opens its document, also after signing in, until it is revoked', async ({
		browser,
		request
	}) => {
		const headers = authHeaders(loadSession());
		const post = async (path: string, data: Record<string, unknown> = {}) =>
			(await request.post(`${API}/api/v1/${path}`, { data, headers })).json();
		const workspace = await post('workspaces', { name: 'Share link E2E' });
		const document = await post('documents', { workspace_id: workspace.id, title: 'Linked' });
		const links = `documents/${document.id}/share-links`;
		const link = await post(links, { permission: 'view' });

		await other.goto(`/share/${link.id}`);
		await expect(other).toHaveURL(`/w/${workspace.id}/d/${document.id}`);
		await expect(other.getByTestId('doc-title')).toHaveValue('Linked');

		const visitor = await (await browser.newContext()).newPage();
		await visitor.goto(`/share/${link.id}`);
		await expect(visitor).toHaveURL(`/signin?next=${encodeURIComponent(`/share/${link.id}`)}`);
		await visitor.context().close();

		await request.delete(`${API}/api/v1/${links}/${link.id}`, { headers });
		await other.goto(`/share/${link.id}`);
		await expect(other.getByTestId('share-link-problem')).toContainText('does not work');
	});
});

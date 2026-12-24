import { expect, test, type Page } from '@playwright/test';

import { API, authHeaders, countUpdates, loadSession, signIn } from './session';

/** Highlights of someone who may annotate but not edit, while an editor changes the
 * text under them. Needs a second account in the same organization. */

const EMAIL = process.env.CYBERARCHE_IT_EMAIL ?? '';
const PASSWORD = process.env.CYBERARCHE_IT_PASSWORD ?? '';
const OTHER_EMAIL = process.env.CYBERARCHE_IT_OTHER_EMAIL ?? '';
const OTHER_PASSWORD = process.env.CYBERARCHE_IT_OTHER_PASSWORD ?? '';

test.skip(
	!EMAIL || !PASSWORD || !OTHER_EMAIL || !OTHER_PASSWORD,
	'CYBERARCHE_IT_EMAIL / _PASSWORD and _OTHER_EMAIL / _OTHER_PASSWORD not configured'
);

/** The text painted in one style; painting adds nothing to the page's elements. */
const painted = (page: Page, style: string) =>
	page.evaluate((name) => [...(CSS.highlights.get(name) ?? [])].map(String), `annotation-${style}`);

/** Where `text` is on screen in the first block. */
const boxOf = (page: Page, text: string) =>
	page
		.locator('.editable')
		.first()
		.evaluate((editable, wanted) => {
			const walker = document.createTreeWalker(editable, NodeFilter.SHOW_TEXT);
			for (let node = walker.nextNode(); node; node = walker.nextNode()) {
				const at = node.textContent!.indexOf(wanted);
				if (at === -1) continue;
				const range = document.createRange();
				range.setStart(node, at);
				range.setEnd(node, at + wanted.length);
				const { left, right, top, height } = range.getBoundingClientRect();
				return { left, right, middle: top + height / 2 };
			}
			throw new Error(`not shown: ${wanted}`);
		}, text);

async function selectWithMouse(page: Page, text: string) {
	const box = await boxOf(page, text);
	await page.mouse.move(box.left + 1, box.middle);
	await page.mouse.down();
	await page.mouse.move(box.right - 1, box.middle, { steps: 5 });
	await page.mouse.up();
}

test('an annotator highlights without typing, and the highlight follows the text', async ({
	browser,
	request
}) => {
	test.setTimeout(90_000);
	const headers = authHeaders(loadSession());
	const create = async (path: string, data: Record<string, unknown>) => {
		const response = await request.post(`${API}/api/v1/${path}`, { data, headers });
		expect(response.ok(), path).toBe(true);
		return response.json();
	};
	const workspace = await create('workspaces', { name: 'Annotations E2E' });
	const document = await create('documents', { workspace_id: workspace.id, title: 'Notes' });
	const url = `/w/${workspace.id}/d/${document.id}`;
	const { page: owner } = await signIn(browser, EMAIL, PASSWORD);
	const { page: other, userId } = await signIn(browser, OTHER_EMAIL, OTHER_PASSWORD);
	await create(`documents/${document.id}/grants`, { user_id: userId, role: 'annotator' });

	await owner.goto(url);
	const written = owner.locator('.editable').first();
	await written.fill('😀 The **quick** brown fox jumps');
	await owner.getByTestId('doc-title').click();

	const sent = countUpdates(other);
	await other.goto(url);
	const text = other.locator('.editable').first();
	await expect(text).toHaveText('😀 The quick brown fox jumps');

	await test.step('highlight with a note', async () => {
		await selectWithMouse(other, 'brown fox');
		await other.getByTestId('highlight-note').click();
		await other.getByRole('radio', { name: 'green' }).click();
		await other.getByTestId('note-input').fill('Which fox?');
		await other.getByTestId('note-save').click();
		await expect.poll(() => painted(other, 'green')).toEqual(['brown fox']);
		await expect.poll(() => painted(owner, 'green')).toEqual(['brown fox']);
	});

	await test.step('the note opens from the text', async () => {
		const { left, middle } = await boxOf(owner, 'brown fox');
		await owner.mouse.click(left + 5, middle);
		await expect(owner.getByTestId('annotation-popover')).toContainText('Which fox?');
	});

	await test.step('an annotator still cannot type', async () => {
		await text.click();
		await other.keyboard.type('nope');
		await expect(text).toHaveText('😀 The quick brown fox jumps');
		await expect(text).toHaveAttribute('contenteditable', 'false');
	});

	await test.step('the highlight stays on its words when the text changes', async () => {
		await written.fill('Look: 😀 The **quick** brown fox jumps');
		await expect(text).toHaveText('Look: 😀 The quick brown fox jumps');
		await expect.poll(() => painted(other, 'green')).toEqual(['brown fox']);

		await written.fill('Look: 😀 The **quick** red fox jumps');
		await expect.poll(() => painted(other, 'green-changed')).toEqual(['red fox']);
	});

	await test.step('without its text it is listed, and returns with it', async () => {
		await other.getByTestId('annotations-toggle').click();
		await written.fill('Something else');
		await expect(other.getByTestId('annotations-detached')).toContainText('brown fox');
		await written.fill('The brown fox jumps');
		await expect(other.getByTestId('annotations-attached')).toContainText('Which fox?');
		await expect.poll(() => painted(other, 'green')).toEqual(['brown fox']);
	});

	await test.step('highlight with the keyboard', async () => {
		await text.evaluate((element) => window.getSelection()!.selectAllChildren(element));
		await expect(other.getByTestId('annotation-toolbar')).toBeVisible();
		await other.keyboard.press('Control+Alt+KeyH');
		await expect(other.getByTestId('highlight-yellow')).toBeFocused();
		await other.keyboard.press('Enter');
		await expect.poll(() => painted(other, 'yellow')).toEqual(['The brown fox jumps']);
	});

	expect(sent.updates).toBe(0);
	await owner.context().close();
	await other.context().close();
});

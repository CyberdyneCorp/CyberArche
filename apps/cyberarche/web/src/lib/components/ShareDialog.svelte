<script lang="ts">
	import { untrack } from 'svelte';
	import { ROLE_LABELS, WEAKEST_FIRST } from '$lib/access';
	import type { SharePermission, ShareRole } from '$lib/api/sharing';
	import { describeSource, type AccessVM, type Person } from '$lib/viewmodels/access.svelte';
	import { dialogs } from '$lib/viewmodels/dialogs.svelte';
	import { createOrgUsers } from '$lib/viewmodels/orgUsers.svelte';
	import OrgUserPicker from './OrgUserPicker.svelte';

	let { access, onclose }: { access: AccessVM; onclose: () => void } = $props();

	const kind = $derived(access.target.kind);

	const orgUsers = createOrgUsers();
	// Separate from the picker's list, which shrinks to the current search.
	const directory = createOrgUsers({ loadAll: true });
	const emails = $derived(new Map(directory.users.map((user) => [user.id, user.email])));

	$effect(() => {
		void access.load();
	});
	$effect(() => {
		if (!access.canManage) return;
		untrack(() => {
			void orgUsers.load();
			void directory.load();
		});
	});

	let picker = $state<OrgUserPicker | null>(null);
	let inviteTarget = $state<string | null>(null);
	let inviteRole = $state<ShareRole>('editor');
	let linkPermission = $state<SharePermission>('view');
	let copied = $state<string | null>(null);

	async function invite() {
		if (!inviteTarget) return;
		if (await access.grant(inviteTarget, inviteRole)) picker?.clear();
	}

	function labelOf(userId: string): string {
		return emails.get(userId) ?? userId;
	}

	const sourcesOf = (person: Person) =>
		person.elsewhere.map((source) => describeSource(source, access.target)).join(' · ');

	async function changeRole(person: Person, event: Event) {
		const select = event.currentTarget as HTMLSelectElement;
		const ok = await access.setRole(person.user_id, select.value as ShareRole);
		if (ok) return;
		// A rejected change leaves the role as it was, so Svelte won't rewrite
		// the select — restore the DOM value by hand.
		const current = access.given.find((p) => p.user_id === person.user_id);
		if (current?.granted) select.value = current.granted;
	}

	function afterRemoval(person: Person): string {
		if (!access.complete) return 'Any access they have from elsewhere stays.';
		if (person.elsewhere.length === 0) return 'They will no longer have access.';
		return `They still have access: ${sourcesOf(person)}.`;
	}

	async function confirmRemove(person: Person) {
		const ok = await dialogs.confirm({
			title: 'Remove access',
			message: `Remove the access given to ${labelOf(person.user_id)} on this ${kind}? ${afterRemoval(person)}`,
			confirmLabel: 'Remove',
			danger: true
		});
		if (ok) await access.remove(person.user_id);
	}

	function onKeydown(event: KeyboardEvent) {
		// While the confirmation is open, Escape belongs to it.
		if (event.key !== 'Escape' || event.defaultPrevented || dialogs.current) return;
		onclose();
	}

	async function copy(url: string, id: string) {
		await navigator.clipboard.writeText(url);
		copied = id;
		setTimeout(() => (copied = null), 1500);
	}
</script>

<svelte:window onkeydown={onKeydown} />

{#snippet levels()}
	{#each WEAKEST_FIRST as role (role)}
		<option value={role}>{ROLE_LABELS[role]}</option>
	{/each}
{/snippet}

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={onclose}>
	<div
		class="dialog"
		role="dialog"
		aria-label="Share"
		data-testid="share-dialog"
		onclick={(event) => event.stopPropagation()}
	>
		<header>
			<h2 title={access.target.name}>Share “{access.target.name}”</h2>
			<button class="close" aria-label="Close" onclick={onclose}>✕</button>
		</header>

		{#if access.canManage}
			<section>
				<h3>Invite to this {kind}</h3>
				<p class="hint" data-testid="invite-scope">
					{#if kind === 'folder'}
						The invitation covers everything in this folder, at any depth, also what is added
						later.
					{:else}
						The invitation covers this document only. To share several, share the folder they are
						in.
					{/if}
					To add people to the whole workspace, use Settings › Members.
				</p>
				<form
					class="row"
					onsubmit={async (event) => {
						event.preventDefault();
						await invite();
					}}
				>
					<OrgUserPicker
						bind:this={picker}
						{orgUsers}
						testid="invite-user"
						onselect={(userId) => (inviteTarget = userId)}
					/>
					<select
						class="input"
						aria-label="Role for the invited person"
						bind:value={inviteRole}
						data-testid="invite-role"
					>
						{@render levels()}
					</select>
					<button
						class="btn btn-primary"
						type="submit"
						disabled={!inviteTarget || access.busy}>Invite</button
					>
				</form>
				{#if access.invited}
					<p class="ok" role="status" data-testid="invite-ok">
						Invited {labelOf(access.invited)}
					</p>
				{/if}
			</section>

			<section>
				<h3>Given access here</h3>
				<p class="hint" data-testid="strongest-wins">
					The strongest access counts: a lower role here does not reduce what someone has from
					elsewhere.
				</p>
				<ul class="people">
					{#each access.given as person (person.user_id)}
						<li data-testid="access-given">
							<div class="person">
								<span class="who" title={labelOf(person.user_id)}>{labelOf(person.user_id)}</span>
								<select
									class="input grant-role"
									aria-label={`Role for ${labelOf(person.user_id)}`}
									value={person.granted}
									disabled={access.busy}
									data-testid="grant-role"
									onchange={(event) => changeRole(person, event)}
								>
									{@render levels()}
								</select>
								<button
									class="mini danger"
									aria-label={`Remove access for ${labelOf(person.user_id)}`}
									disabled={access.busy}
									data-testid="grant-remove"
									onclick={() => confirmRemove(person)}>Remove</button
								>
							</div>
							{#if person.elsewhere.length > 0}
								<p class="source" data-testid="access-source">Also: {sourcesOf(person)}</p>
							{/if}
						</li>
					{:else}
						<li class="hint" data-testid="no-grants">Nobody has been given access directly yet.</li>
					{/each}
				</ul>
			</section>

			<section>
				<h3>Other people with access</h3>
				{#if !access.complete}
					<p class="hint" data-testid="incomplete">
						Only people of the organization can see who has access from elsewhere.
					</p>
				{:else}
					<ul class="people inherited">
						{#each access.inherited as person (person.user_id)}
							<li data-testid="access-inherited">
								<div class="person">
									<span class="who" title={labelOf(person.user_id)}>{labelOf(person.user_id)}</span>
									<span class="chip">{ROLE_LABELS[person.role]}</span>
								</div>
								<p class="source" data-testid="access-source">{sourcesOf(person)}</p>
							</li>
						{:else}
							<li class="hint">Nobody else has access.</li>
						{/each}
					</ul>
				{/if}
			</section>

			{#if kind === 'document'}
				<section>
					<h3>Anyone in your organization with the link</h3>
					<p class="hint" data-testid="link-scope">
						Revoking a link removes the access it gave, including for people who already opened it.
					</p>
					<div class="row">
						<select
							class="input"
							aria-label="Link permission"
							bind:value={linkPermission}
							data-testid="link-permission"
						>
							<option value="view">Can view</option>
							<option value="comment">Can comment</option>
							<option value="edit">Can edit</option>
						</select>
						<button
							class="btn btn-secondary"
							data-testid="create-link"
							onclick={() => access.createLink(linkPermission)}>Create link</button
						>
					</div>
					{#each access.links as link (link.id)}
						<div class="link-row" class:revoked={link.revoked} data-testid="share-link">
							<span class="chip">{link.permission}</span>
							<code class="url">{access.linkUrl(link)}</code>
							{#if link.revoked}
								<span class="chip">revoked</span>
							{:else}
								<button class="mini" onclick={() => copy(access.linkUrl(link), link.id)}>
									{copied === link.id ? 'Copied ✓' : 'Copy'}
								</button>
								<button
									class="mini danger"
									data-testid="revoke-link"
									onclick={() => access.revokeLink(link.id)}>Revoke</button
								>
							{/if}
						</div>
					{/each}
				</section>
			{/if}
		{:else if access.canManage === false}
			<p class="hint" data-testid="owner-only">
				Only an owner of this {kind} can see and change who has access. Ask the owner to share it
				or to change your role.
			</p>
		{:else if !access.error}
			<p class="hint">Loading access…</p>
		{/if}

		{#if access.error}
			<p class="error" role="alert">{access.error}</p>
		{/if}
	</div>
</div>

<style>
	.backdrop {
		position: fixed;
		inset: 0;
		background: rgba(20, 16, 10, 0.35);
		display: grid;
		place-items: center;
		z-index: 80;
	}
	.dialog {
		width: 460px;
		background: var(--bg1);
		border-radius: var(--r-dialog);
		box-shadow: var(--sh3);
		padding: 18px 20px;
		max-height: calc(100vh - 32px);
		overflow-y: auto;
	}
	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
	}
	h2 {
		margin: 0;
		font-size: 16px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.close {
		color: var(--tx3);
	}
	section {
		margin-top: 14px;
	}
	h3 {
		margin: 0 0 8px;
		font-size: 10.5px;
		text-transform: uppercase;
		letter-spacing: 0.08em;
		color: var(--tx3);
	}
	.row {
		display: flex;
		align-items: flex-start;
		gap: 6px;
	}
	.hint {
		margin: 0 0 8px;
		font-size: 12px;
		color: var(--tx3);
	}
	.people {
		list-style: none;
		margin: 0;
		padding: 0;
	}
	/* A whole workspace can be in this list. */
	.people.inherited {
		max-height: 180px;
		overflow-y: auto;
	}
	.person {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 8px;
	}
	.source {
		margin: 2px 0 0;
		font-size: 11.5px;
		color: var(--tx3);
	}
	.who {
		flex: 1;
		font-size: 12.5px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.grant-role {
		width: auto;
	}
	.ok {
		color: var(--ok);
		margin: 6px 0 0;
	}
	.link-row {
		display: flex;
		align-items: center;
		gap: 8px;
		margin-top: 8px;
	}
	.link-row.revoked {
		opacity: 0.55;
	}
	.url {
		flex: 1;
		font-size: 11px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--tx2);
	}
	.mini {
		font-size: 11px;
		color: var(--acc-strong);
	}
	.mini.danger {
		color: var(--rose);
	}
	.error {
		color: var(--rose);
	}
</style>

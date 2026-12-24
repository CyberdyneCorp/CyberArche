/** Organization user directory (org-directory spec): identity data proxied
 * from CyberdyneAuth — searchable, paginated, scoped to the caller's org. */
import { ApiError, get } from './http';

export const DIRECTORY_UNREACHABLE = 'The directory cannot be reached. Try again later.';

/** What to show when giving access failed. Nobody can be given access while the
 * directory cannot confirm that they belong to the organization (503). */
export const accessErrorMessage = (error: unknown): string =>
	error instanceof ApiError && error.status === 503
		? DIRECTORY_UNREACHABLE
		: (error as Error).message;

export interface OrgUser {
	id: string;
	email: string | null;
	avatar_url: string | null;
	is_active: boolean;
}

export interface OrgUsersPage {
	users: OrgUser[];
	total: number;
	page: number;
	page_size: number;
}

export const listOrgUsers = (search = '', page = 1, pageSize = 50) =>
	get<OrgUsersPage>(
		`/api/v1/org/users?${new URLSearchParams({
			search,
			page: String(page),
			page_size: String(pageSize)
		})}`
	);

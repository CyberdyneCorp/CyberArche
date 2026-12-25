//! Lists ask the database the same number of questions however many documents they
//! filter (permissions-sharing spec). Skipped without `TEST_DATABASE_URL`.

use crate::empty_database::{EmptyDatabase, run_sql};
use crate::support::Service;
use cyberarche_application::kernel::CallerContext;
use cyberarche_domain::ids::DocumentId;
use cyberarche_postgres::migrate;
use std::cell::RefCell;
use std::fmt::{Debug, Write};
use tracing::field::{Field, Visit};
use tracing::{Event, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::{Layer, registry};

thread_local! {
    /// The statements that sqlx reported in this thread, which is that of one test.
    static STATEMENTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Set for all threads. A subscriber of one thread alone misses events that another
/// thread, running a test without one, was the first to report.
struct Statements;

struct Text(String);

impl Visit for Text {
    fn record_debug(&mut self, _: &Field, value: &dyn Debug) {
        write!(self.0, "{value:?} ").unwrap();
    }
}

impl<S: Subscriber> Layer<S> for Statements {
    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
        metadata.target() == "sqlx::query"
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut text = Text(String::new());
        event.record(&mut text);
        STATEMENTS.with_borrow_mut(|statements| statements.push(text.0));
    }
}

impl Statements {
    /// How many there were since the last call. Reading the content of documents
    /// is not about access and is left out.
    fn take() -> usize {
        let statements = STATEMENTS.take();
        let about_content = |text: &&String| text.contains("crdt_updates");
        statements.len() - statements.iter().filter(about_content).count()
    }
}

fn bob() -> CallerContext {
    CallerContext::new("bob", "acme")
}

/// For each number a teamspace with a live and a trashed document, a private
/// document that bob has a grant on and a link to, below one hidden from him, and a
/// private folder shared with him, with a folder and in that a document.
fn rows(count: usize) -> String {
    let document = |id: &str, parent: &str, teamspace: &str, trashed: bool| {
        format!(
            "INSERT INTO documents (id, workspace_id, tenant_id, title, parent_id, position,
                 created_by, created_at, updated_at, trashed, teamspace_id)
             SELECT '{id}-' || n, 'ws', 'acme', 'Plan {id} ' || n, {parent}, n,
                 'alice', now(), now(), {trashed}, {teamspace}
             FROM numbers;"
        )
    };
    let teamspace = "'space-' || n";
    let documents = [
        document("team", "NULL", teamspace, false),
        document("trashed", "NULL", teamspace, true),
        document("hidden", "NULL", "NULL", false),
        document("shared", "'hidden-' || n", "NULL", false),
    ];
    format!(
        "BEGIN;
         CREATE TEMP TABLE numbers AS SELECT generate_series(1, {count}) AS n;
         INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws', 'acme', 'WS', 'alice', now());
         INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
         VALUES ('ws', 'bob', 'viewer', now());
         INSERT INTO teamspaces
             (id, workspace_id, tenant_id, name, icon, created_by, created_at)
         SELECT 'space-' || n, 'ws', 'acme', 'Team', 'T', 'alice', now() FROM numbers;
         INSERT INTO teamspace_memberships (teamspace_id, user_id, role, granted_at)
         SELECT 'space-' || n, 'bob', 'viewer', now() FROM numbers;
         {}
         INSERT INTO favorites (user_id, document_id)
         SELECT 'bob', 'team-' || n FROM numbers;
         INSERT INTO document_grants (document_id, user_id, role, granted_at)
         SELECT 'shared-' || n, 'bob', 'viewer', now() FROM numbers;
         INSERT INTO share_links (id, document_id, permission, created_by, created_at)
         SELECT 'link-' || n, 'shared-' || n, 'comment', 'alice', now() FROM numbers;
         INSERT INTO share_link_openings (share_link_id, document_id, user_id, opened_at)
         SELECT 'link-' || n, 'shared-' || n, 'bob', now() FROM numbers;
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, owner_id,
             created_at, parent_folder_id)
         SELECT kind || n, 'ws', 'acme', kind, 'alice', 'alice', now(),
             CASE kind WHEN 'inner-' THEN 'outer-' || n END
         FROM numbers, unnest(ARRAY['outer-', 'inner-']) AS kind;
         INSERT INTO folder_grants (folder_id, user_id, role, granted_by, granted_at)
         SELECT 'outer-' || n, 'bob', 'viewer', 'alice', now() FROM numbers;
         INSERT INTO documents (id, workspace_id, tenant_id, title, position, created_by,
             owner_id, created_at, updated_at, folder_id)
         SELECT 'filed-' || n, 'ws', 'acme', 'Plan filed', n, 'alice', 'alice',
             now(), now(), 'inner-' || n
         FROM numbers;
         COMMIT;",
        documents.concat()
    )
}

/// A service with `rows(count)`.
async fn start(count: usize) -> Option<(Service, EmptyDatabase)> {
    let database = EmptyDatabase::create().await?;
    migrate(&database.url).await.unwrap();
    run_sql(&database.url, rows(count)).await;
    Some((Service::on(&database).await, database))
}

/// Each list with its length and the number of queries it took.
async fn measure(service: &Service) -> Vec<(&'static str, usize, usize)> {
    let cases = &service.container.cases;
    let (bob, workspace, limit) = (bob(), "ws".into(), 1_000);
    let everything = service
        .container
        .repositories
        .documents
        .list_in_workspace(&bob.tenant_id, &workspace);
    let everything = everything.await.unwrap();
    Statements::take();
    let mut measured = Vec::new();
    let mut note = |list, length| measured.push((list, length, Statements::take()));

    let access = &cases.sharing.access;
    let roles = access.document_roles(&bob, &everything).await.unwrap();
    note("roles", roles.into_iter().flatten().count());
    let documents = &cases.documents;
    let found = documents.children(&bob, &workspace, None).await;
    note("children", found.unwrap().len());
    let found = documents.list_trashed(&bob, &workspace).await;
    note("trash", found.unwrap().len());
    let found = documents.search(&bob, "plan", limit).await;
    note("title search", found.unwrap().len());
    let found = documents.search_in_workspace(&bob, &workspace, "", limit);
    note("title search in workspace", found.await.unwrap().len());
    let found = cases.search.search(&bob, &workspace, "plan", limit).await;
    note("full-text search", found.unwrap().len());
    let found = cases.favorites.list(&bob).await;
    note("favorites", found.unwrap().len());
    let found = cases.sharing.list_shared_with_me(&bob).await;
    note("shared with me", found.unwrap().len());
    let found = cases.folders.list_for_workspace(&bob, &workspace).await;
    note("folders", found.unwrap().len());
    let found = cases.folder_sharing.list_shared_with_me(&bob).await;
    note("shared folders", found.unwrap().len());
    let target = DocumentId::from("team-1");
    let found = cases.links.backlinks(&bob, &target).await;
    note("backlinks", found.unwrap().len());
    measured
}

#[tokio::test]
async fn the_number_of_queries_does_not_depend_on_the_number_of_documents() {
    let subscriber = registry().with(Statements);
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let Some((service, _database)) = start(1).await else {
        return;
    };
    let one = measure(&service).await;
    let (service, _database) = start(200).await.unwrap();
    let many = measure(&service).await;
    for ((list, few, queries), (_, more, queries_for_more)) in one.iter().zip(&many) {
        assert_eq!(queries, queries_for_more, "{list}");
        assert_eq!(few * 200, *more, "{list}");
    }
    // Grants, workspaces, teamspaces, folders and links.
    assert_eq!(one[0], ("roles", 3, 5));
}

//! The queue that the triggers of migration 0027 fill.

use crate::PostgresAccessChanges;
use crate::database::{Columns, Record, Statement, all_in, commit, execute_in, limit};
use anyhow::{Context, anyhow};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::ports::access_changes::{AccessChanges, Claim, Known, Turn, Waiting};
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Relationship};
use sqlx::types::Json;
use sqlx::{Postgres, Transaction, query};
use std::collections::{BTreeSet, HashSet};

/// Lets one process at a time compare.
const COMPARISON: i64 = 0x6163_6365_7373;

/// How PostgreSQL ends a statement that waited longer than `lock_timeout`.
const LOCK_NOT_AVAILABLE: &str = "55P03";
const LOCK_ATTEMPTS: usize = 50;

/// Relation, and type and id of the subject.
type StoredRelationship = (String, String, String);

fn stored(relationships: &BTreeSet<Relationship>) -> Json<Vec<StoredRelationship>> {
    let all = relationships.iter().map(|relationship| {
        let (kind, id) = relationship.subject();
        let relation = relationship.relation().to_owned();
        (relation, kind.to_owned(), id.to_owned())
    });
    Json(all.collect())
}

struct Delivered {
    relationships: Vec<StoredRelationship>,
    is_confirmed: bool,
}

impl Record for Delivered {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            relationships: row.json("relationships")?,
            is_confirmed: row.get("is_confirmed")?,
        })
    }
}

impl Delivered {
    fn of(self, object: &ObjectRef) -> AppResult<Known> {
        let all = self.relationships.into_iter().map(|(relation, kind, id)| {
            let known = Relationship::parse(object.clone(), &relation, (&kind, &id));
            known.ok_or_else(|| anyhow!("unknown stored relationship {relation} of a {kind}"))
        });
        Ok(Known {
            relationships: all.collect::<anyhow::Result<_>>()?,
            is_confirmed: self.is_confirmed,
        })
    }
}

struct Queued(ObjectRef);

impl Record for Queued {
    fn read(row: &Columns) -> AppResult<Self> {
        let kind: String = row.get("object_type")?;
        let kind = ObjectType::parse(&kind).with_context(|| format!("unknown object {kind}"))?;
        let id: String = row.get("object_id")?;
        Ok(Self(ObjectRef::new(kind, id)))
    }
}

/// Types and ids, to be joined with `unnest`.
fn columns(objects: &[ObjectRef]) -> (Vec<&str>, Vec<&str>) {
    let pairs = objects.iter();
    pairs
        .map(|object| (object.kind.as_str(), object.id.as_str()))
        .unzip()
}

impl Record for Claim {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            object: Queued::read(row)?.0,
            version: row.get("version")?,
            attempts: count(row, "attempts")?,
            token: row.get("lease_token")?,
        })
    }
}

impl Record for Waiting {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            changes: count(row, "changes")?,
            again: count(row, "again")?,
            oldest_change: row.get("oldest_change")?,
            attempts: count(row, "attempts")?,
        })
    }
}

fn count<T: TryFrom<i64>>(row: &Columns, name: &str) -> AppResult<T> {
    let number: i64 = row.get(name)?;
    let number = T::try_from(number).ok();
    Ok(number.with_context(|| format!("{name} is out of range"))?)
}

struct Id(String);

impl Record for Id {
    fn read(row: &Columns) -> AppResult<Self> {
        row.get("id").map(Self)
    }
}

/// Binds the object and the token of its lease, `$1` to `$3`.
fn leased<'q>(statement: Statement<'q>, claim: &'q Claim) -> Statement<'q> {
    statement
        .bind(claim.object.kind.as_str())
        .bind(claim.object.id.as_str())
        .bind(claim.token.as_str())
}

async fn store_delivered(
    transaction: &mut Transaction<'static, Postgres>,
    object: &ObjectRef,
    relationships: &BTreeSet<Relationship>,
    is_confirmed: bool,
) -> AppResult<()> {
    let upsert = query(
        "INSERT INTO access_delivered (object_type, object_id, relationships, is_confirmed)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (object_type, object_id) DO UPDATE
             SET relationships = EXCLUDED.relationships,
                 is_confirmed = EXCLUDED.is_confirmed",
    )
    .bind(object.kind.as_str())
    .bind(object.id.as_str())
    .bind(stored(relationships))
    .bind(is_confirmed);
    execute_in(transaction, upsert).await?;
    Ok(())
}

fn is_lock_timeout(error: &AppError) -> bool {
    let AppError::Internal(error) = error else {
        return false;
    };
    let error = error.downcast_ref::<sqlx::Error>();
    let code = error.and_then(|error| error.as_database_error()?.code());
    code.is_some_and(|code| code == LOCK_NOT_AVAILABLE)
}

impl PostgresAccessChanges {
    async fn try_queue_again(&self, objects: &[ObjectRef]) -> AppResult<usize> {
        let (kinds, ids) = columns(objects);
        let mut transaction = self.0.begin().await?;
        // This holds many rows of the queue. It gives up long before PostgreSQL would end
        // a deadlock by failing the change of a user.
        let give_up = query("SET LOCAL lock_timeout = '100ms'");
        execute_in(&mut transaction, give_up).await?;
        let queue = query(
            "WITH queued AS (
                 INSERT INTO access_changes (object_type, object_id, priority)
                 SELECT kind, id, 1 FROM unnest($1::text[], $2::text[]) AS o (kind, id)
                 ORDER BY kind, id
                 ON CONFLICT (object_type, object_id) DO NOTHING
                 RETURNING object_type, object_id
             ), forgotten AS (
                 DELETE FROM access_delivered d USING queued q
                 WHERE d.object_type = q.object_type AND d.object_id = q.object_id
             )
             SELECT object_id AS id FROM queued",
        );
        let queue = queue.bind(kinds).bind(ids);
        let queued: Vec<Id> = all_in(&mut transaction, queue).await?;
        commit(transaction).await?;
        Ok(queued.len())
    }
}

#[async_trait]
impl AccessChanges for PostgresAccessChanges {
    async fn claim(
        &self,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>> {
        let claim = query(
            "UPDATE access_changes
             SET lease_token = $1, lease_until = $3, attempts = attempts + 1
             WHERE (object_type, object_id) = (
                 SELECT object_type, object_id FROM access_changes
                 WHERE (lease_until IS NULL OR lease_until <= $2)
                   AND (retry_at IS NULL OR retry_at <= $2)
                 ORDER BY priority, changed_at
                 FOR UPDATE SKIP LOCKED
                 LIMIT 1
             )
             RETURNING object_type, object_id, version, lease_token,
                 attempts::bigint AS attempts",
        );
        self.0.first(claim.bind(token).bind(now).bind(until)).await
    }

    async fn claim_object(
        &self,
        object: &ObjectRef,
        token: &str,
        now: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> AppResult<Option<Claim>> {
        let claim = query(
            "UPDATE access_changes
             SET lease_token = $3, lease_until = $5, attempts = attempts + 1
             WHERE object_type = $1 AND object_id = $2
               AND (lease_until IS NULL OR lease_until <= $4)
               AND (retry_at IS NULL OR retry_at <= $4)
             RETURNING object_type, object_id, version, lease_token,
                 attempts::bigint AS attempts",
        );
        let claim = claim.bind(object.kind.as_str()).bind(object.id.as_str());
        self.0.first(claim.bind(token).bind(now).bind(until)).await
    }

    async fn delivered(&self, object: &ObjectRef) -> AppResult<Option<Known>> {
        let select = query(
            "SELECT relationships, is_confirmed FROM access_delivered
             WHERE object_type = $1 AND object_id = $2",
        );
        let select = select.bind(object.kind.as_str()).bind(object.id.as_str());
        let delivered: Option<Delivered> = self.0.first(select).await?;
        delivered.map(|known| known.of(object)).transpose()
    }

    async fn remember(
        &self,
        claim: &Claim,
        possible: &BTreeSet<Relationship>,
        until: DateTime<Utc>,
    ) -> AppResult<bool> {
        let mut transaction = self.0.begin().await?;
        let extend = query(
            "UPDATE access_changes SET lease_until = $4
             WHERE object_type = $1 AND object_id = $2 AND lease_token = $3",
        );
        let extend = leased(extend, claim).bind(until);
        if execute_in(&mut transaction, extend).await? == 0 {
            return Ok(false);
        }
        store_delivered(&mut transaction, &claim.object, possible, false).await?;
        commit(transaction).await?;
        Ok(true)
    }

    async fn finish(
        &self,
        claim: &Claim,
        delivered: &BTreeSet<Relationship>,
        now: DateTime<Utc>,
    ) -> AppResult<bool> {
        let mut transaction = self.0.begin().await?;
        // Waits for a change that is being stored, and then does not match.
        let done = query(
            "DELETE FROM access_changes
             WHERE object_type = $1 AND object_id = $2 AND lease_token = $3 AND version = $4",
        );
        let done = leased(done, claim).bind(claim.version);
        let again = query(
            "UPDATE access_changes
             SET lease_token = NULL, lease_until = NULL, attempts = 0, retry_at = NULL,
                 last_error = NULL, changed_at = $4
             WHERE object_type = $1 AND object_id = $2 AND lease_token = $3",
        );
        let again = leased(again, claim).bind(now);
        if execute_in(&mut transaction, done).await? == 0
            && execute_in(&mut transaction, again).await? == 0
        {
            return Ok(false);
        }
        if delivered.is_empty() {
            let forget =
                query("DELETE FROM access_delivered WHERE object_type = $1 AND object_id = $2")
                    .bind(claim.object.kind.as_str())
                    .bind(claim.object.id.as_str());
            execute_in(&mut transaction, forget).await?;
        } else {
            store_delivered(&mut transaction, &claim.object, delivered, true).await?;
        }
        commit(transaction).await?;
        Ok(true)
    }

    async fn postpone(&self, claim: &Claim, retry_at: DateTime<Utc>, error: &str) -> AppResult<()> {
        let update = query(
            "UPDATE access_changes
             SET lease_token = NULL, lease_until = NULL, last_error = $5,
                 retry_at = CASE WHEN version = $6 THEN $4::timestamptz END
             WHERE object_type = $1 AND object_id = $2 AND lease_token = $3",
        );
        let update = leased(update, claim).bind(retry_at).bind(error);
        let update = update.bind(claim.version);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn queue_again(&self, objects: &[ObjectRef]) -> AppResult<usize> {
        for _ in 1..LOCK_ATTEMPTS {
            match self.try_queue_again(objects).await {
                Err(error) if is_lock_timeout(&error) => {}
                result => return result,
            }
        }
        self.try_queue_again(objects).await
    }

    async fn objects(
        &self,
        kind: ObjectType,
        after: Option<&str>,
        count: usize,
    ) -> AppResult<Vec<String>> {
        macro_rules! ids_of {
            ($table:literal) => {
                concat!(
                    "(SELECT id FROM ",
                    $table,
                    " WHERE $2::text IS NULL OR id > $2 ORDER BY id LIMIT $3)
                     UNION
                     (SELECT object_id FROM access_delivered
                      WHERE object_type = $1 AND ($2::text IS NULL OR object_id > $2)
                      ORDER BY object_id LIMIT $3)
                     ORDER BY id LIMIT $3"
                )
            };
        }
        let select = match kind {
            ObjectType::Workspace => ids_of!("workspaces"),
            ObjectType::Teamspace => ids_of!("teamspaces"),
            ObjectType::Folder => ids_of!("folders"),
            ObjectType::Document => ids_of!("documents"),
        };
        let select = query(select).bind(kind.as_str()).bind(after);
        let ids: Vec<Id> = self.0.all(select.bind(limit(count))).await?;
        Ok(ids.into_iter().map(|id| id.0).collect())
    }

    async fn queued(&self, objects: &[ObjectRef]) -> AppResult<Vec<ObjectRef>> {
        let (kinds, ids) = columns(objects);
        let select = query(
            "SELECT object_type, object_id FROM access_changes
             JOIN unnest($1::text[], $2::text[]) AS o (kind, id)
                 ON object_type = kind AND object_id = id",
        );
        let queued: Vec<Queued> = self.0.all(select.bind(kinds).bind(ids)).await?;
        Ok(queued.into_iter().map(|queued| queued.0).collect())
    }

    async fn changing(&self, objects: &[ObjectRef]) -> AppResult<HashSet<ObjectRef>> {
        // The usual case is a query of its own: PostgreSQL takes 17 ms only to prepare the
        // other one for 200 objects, because it compiles what it expects to be costly.
        let any = query("SELECT object_id AS id FROM access_changes WHERE priority = 0 LIMIT 1");
        let any: Vec<Id> = self.0.all(any).await?;
        if any.is_empty() {
            return Ok(HashSet::new());
        }
        let (kinds, ids) = columns(objects);
        let select = query(
            "WITH RECURSIVE above (kind, id, above_kind, above_id) AS (
                 SELECT kind, id, kind, id FROM unnest($1::text[], $2::text[]) AS o (kind, id)
                 UNION
                 SELECT above.kind, above.id, up.kind, up.id
                 FROM above CROSS JOIN LATERAL (
                     SELECT 'folder', f.parent_folder_id FROM folders f
                     WHERE above_kind = 'folder' AND f.id = above_id
                     UNION ALL
                     SELECT 'teamspace', f.teamspace_id FROM folders f
                     WHERE above_kind = 'folder' AND f.id = above_id
                     UNION ALL
                     SELECT 'workspace', t.workspace_id FROM teamspaces t
                     WHERE above_kind = 'teamspace' AND t.id = above_id
                 ) AS up (kind, id)
                 WHERE up.id IS NOT NULL
             )
             SELECT DISTINCT kind AS object_type, id AS object_id
             FROM above JOIN access_changes
                 ON object_type = above_kind AND object_id = above_id AND priority = 0",
        );
        let changing: Vec<Queued> = self.0.all(select.bind(kinds).bind(ids)).await?;
        Ok(changing.into_iter().map(|changing| changing.0).collect())
    }

    async fn workspaces_inside(&self, object: &ObjectRef) -> AppResult<Vec<WorkspaceId>> {
        if object.kind == ObjectType::Document {
            return Ok(Vec::new());
        }
        // UNION ends a cycle too.
        let select = query(
            "WITH RECURSIVE inside (id) AS (
                 SELECT $2 WHERE $1 = 'folder'
                 UNION
                 SELECT f.id FROM folders f JOIN inside ON f.parent_folder_id = inside.id
             ),
             spaces (id) AS (
                 SELECT $2 WHERE $1 = 'teamspace'
                 UNION ALL
                 SELECT id FROM teamspaces WHERE $1 = 'workspace' AND workspace_id = $2
             )
             SELECT workspace_id AS id FROM folders JOIN inside USING (id)
             UNION
             SELECT f.workspace_id FROM folders f JOIN spaces ON f.teamspace_id = spaces.id
             UNION
             SELECT d.workspace_id FROM documents d JOIN inside ON d.folder_id = inside.id
             WHERE NOT d.trashed
             UNION
             SELECT d.workspace_id FROM documents d JOIN spaces ON d.teamspace_id = spaces.id
             WHERE NOT d.trashed",
        );
        let select = select.bind(object.kind.as_str()).bind(&object.id);
        let found: Vec<Id> = self.0.all(select).await?;
        Ok(found.into_iter().map(|id| id.0.into()).collect())
    }

    async fn waiting(&self) -> AppResult<Waiting> {
        let select = query(
            "SELECT count(*) FILTER (WHERE priority = 0) AS changes,
                    count(*) FILTER (WHERE priority <> 0) AS again,
                    min(changed_at) FILTER (WHERE priority = 0) AS oldest_change,
                    COALESCE(max(attempts), 0)::bigint AS attempts
             FROM access_changes",
        );
        Ok(self.0.first(select).await?.unwrap_or_default())
    }

    /// The lock ends with the transaction, also when the process does.
    async fn comparison_turn(&self) -> AppResult<Option<Turn>> {
        let mut transaction = self.0.begin().await?;
        let lock = query("SELECT 'turn' AS id WHERE pg_try_advisory_xact_lock($1)");
        let locked: Vec<Id> = all_in(&mut transaction, lock.bind(COMPARISON)).await?;
        Ok((!locked.is_empty()).then(|| Box::new(transaction) as Turn))
    }
}

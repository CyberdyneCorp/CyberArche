use anyhow::{Context, anyhow};
use cyberarche_application::AppResult;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;
use serde::de::DeserializeOwned;
use sqlx::postgres::{PgArguments, PgPoolOptions, PgRow, Postgres};
use sqlx::query::Query;
use sqlx::types::Json;
use sqlx::{Decode, PgPool, Row, Transaction, Type};

const MAX_CONNECTIONS: u32 = 10;

pub type Statement<'q> = Query<'q, Postgres, PgArguments>;

/// A pool of connections, shared by all repositories.
#[derive(Debug, Clone)]
pub struct Database(PgPool);

impl Database {
    pub async fn connect(url: &str) -> AppResult<Self> {
        let options = PgPoolOptions::new().max_connections(MAX_CONNECTIONS);
        let pool = options.connect(url).await;
        Ok(Self(pool.context("cannot connect to PostgreSQL")?))
    }

    pub async fn close(&self) {
        self.0.close().await;
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.0
    }

    /// Returns the number of affected rows.
    pub(crate) async fn execute(&self, statement: Statement<'_>) -> AppResult<u64> {
        let done = statement.execute(&self.0).await;
        Ok(done.map_err(anyhow::Error::from)?.rows_affected())
    }

    pub(crate) async fn first<T: Record>(&self, statement: Statement<'_>) -> AppResult<Option<T>> {
        let row = statement.fetch_optional(&self.0).await;
        let row = row.map_err(anyhow::Error::from)?;
        row.map(|row| T::read(&Columns(row))).transpose()
    }

    pub(crate) async fn all<T: Record>(&self, statement: Statement<'_>) -> AppResult<Vec<T>> {
        let rows = statement.fetch_all(&self.0).await;
        let rows = rows.map_err(anyhow::Error::from)?.into_iter();
        rows.map(|row| T::read(&Columns(row))).collect()
    }

    pub(crate) async fn begin(&self) -> AppResult<Transaction<'static, Postgres>> {
        Ok(self.0.begin().await.map_err(anyhow::Error::from)?)
    }
}

/// An aggregate that is stored as one row.
pub trait Record: Sized {
    fn read(row: &Columns) -> AppResult<Self>;
}

pub struct Columns(pub PgRow);

impl Columns {
    pub fn get<'r, T: Decode<'r, Postgres> + Type<Postgres>>(&'r self, name: &str) -> AppResult<T> {
        Ok(self.0.try_get(name).map_err(anyhow::Error::from)?)
    }

    pub fn id<T: From<String>>(&self, name: &str) -> AppResult<T> {
        self.get::<String>(name).map(T::from)
    }

    /// Like NULL, an empty id is none.
    pub fn optional_id<T: From<String>>(&self, name: &str) -> AppResult<Option<T>> {
        let id: Option<String> = self.get(name)?;
        Ok(id.filter(|id| !id.is_empty()).map(T::from))
    }

    /// A JSON column; NULL and `null` are the default value.
    pub fn json<T: DeserializeOwned + Default>(&self, name: &str) -> AppResult<T> {
        let value: Option<Json<Option<T>>> = self.get(name)?;
        Ok(value.and_then(|value| value.0).unwrap_or_default())
    }

    pub fn role(&self) -> AppResult<Role> {
        parse_role(&self.get::<String>("role")?)
    }

    pub fn optional_role(&self, name: &str) -> AppResult<Option<Role>> {
        let role: Option<String> = self.get(name)?;
        role.as_deref().map(parse_role).transpose()
    }
}

fn parse_role(role: &str) -> AppResult<Role> {
    Ok(Role::parse(role).ok_or_else(|| anyhow!("unknown stored role {role}"))?)
}

/// Runs `statement` as part of `transaction`.
pub async fn execute_in(
    transaction: &mut Transaction<'static, Postgres>,
    statement: Statement<'_>,
) -> AppResult<u64> {
    let done = statement.execute(&mut **transaction).await;
    Ok(done.map_err(anyhow::Error::from)?.rows_affected())
}

pub async fn all_in<T: Record>(
    transaction: &mut Transaction<'static, Postgres>,
    statement: Statement<'_>,
) -> AppResult<Vec<T>> {
    let rows = statement.fetch_all(&mut **transaction).await;
    let rows = rows.map_err(anyhow::Error::from)?.into_iter();
    rows.map(|row| T::read(&Columns(row))).collect()
}

/// Lets one move at a time run in a workspace, until `transaction` ends. Two at the
/// same time could each be valid and together make a cycle.
pub async fn lock_moves(
    transaction: &mut Transaction<'static, Postgres>,
    workspace: &WorkspaceId,
) -> AppResult<()> {
    let lock = sqlx::query("SELECT 1 FROM workspaces WHERE id = $1 FOR NO KEY UPDATE");
    execute_in(transaction, lock.bind(workspace.as_str())).await?;
    Ok(())
}

pub async fn commit(transaction: Transaction<'static, Postgres>) -> AppResult<()> {
    Ok(transaction.commit().await.map_err(anyhow::Error::from)?)
}

/// Ids to bind as one array, so a query serves any number of them.
pub fn texts<T: AsRef<str>>(ids: &[T]) -> Vec<&str> {
    ids.iter().map(AsRef::as_ref).collect()
}

/// A row limit for SQL.
pub fn limit(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

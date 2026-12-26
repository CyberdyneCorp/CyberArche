//! Access as the relationship graph gives it (relationship-permissions spec).
//!
//! Only for people of the organization that an item is in, which the caller has checked.
//! Without an answer the level stays open, see `Level`.

use super::failures::Failures;
use super::level::Level;
use crate::error::AppResult;
use crate::ports::folders::FolderRepository;
use crate::ports::relationships::{
    Check, Decision, RelationshipError, RelationshipResult, Relationships,
};
use crate::ports::repositories::MembershipRepository;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, UserId};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};

/// The service evaluates the checks of a call one after the other, so a call with more
/// of them takes longer.
const CHECKS_PER_CALL: usize = 25;
const CALLS_AT_ONCE: usize = 4;
/// For all calls that one decision or list needs. The adapter limits each call.
const TIME_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(super) struct GraphRules {
    pub relationships: Arc<dyn Relationships>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub failures: Arc<Failures>,
}

/// Something in the graph, with what can give access to it.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub object: ObjectRef,
    teamspace: Option<TeamspaceId>,
    /// The folder it is in.
    folder: Option<FolderId>,
    private_owner: Option<UserId>,
}

impl Item {
    /// A workspace or teamspace. What contains it is not looked at.
    pub fn space(space: impl Into<ObjectRef>) -> Self {
        Self {
            object: space.into(),
            teamspace: None,
            folder: None,
            private_owner: None,
        }
    }
}

impl From<&Document> for Item {
    fn from(document: &Document) -> Self {
        Self {
            object: (&document.id).into(),
            teamspace: document.teamspace_id.clone(),
            folder: document.folder_id.clone(),
            private_owner: document.private_owner().cloned(),
        }
    }
}

impl From<&Folder> for Item {
    fn from(folder: &Folder) -> Self {
        Self {
            object: (&folder.id).into(),
            teamspace: folder.teamspace_id.clone(),
            folder: folder.parent_folder_id.clone(),
            private_owner: folder.private_owner().cloned(),
        }
    }
}

impl Item {
    /// Each of these proves the permission. A folder does not pass on the roles of its
    /// teamspace, so it is asked for what it gives inside.
    fn containers(&self, permission: Permission) -> impl Iterator<Item = Check> {
        let teamspace = self.teamspace.as_ref().map(|id| Check::on(id, permission));
        let folder = self.folder.as_ref().map(|id| Check::inside(id, permission));
        teamspace.into_iter().chain(folder)
    }

    /// It and what it is in.
    pub fn with_containers(&self) -> impl Iterator<Item = ObjectRef> {
        let folder = self.folder.as_ref().map(Into::into);
        let teamspace = self.teamspace.as_ref().map(Into::into);
        [Some(self.object.clone()), folder, teamspace]
            .into_iter()
            .flatten()
    }

    fn check(&self, permission: Permission) -> Check {
        Check::on(self.object.clone(), permission)
    }
}

impl GraphRules {
    /// The level on each item, in their order, as far as the wanted permissions tell it.
    /// The items of a list are all of one kind.
    pub async fn levels(
        &self,
        user: &UserId,
        items: &[Item],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        if items.len() <= 1 {
            return Ok(self.levels_of_each(user, items, wanted).await);
        }
        let mut inquiry = Inquiry::new(self, user, wanted);
        let rest = inquiry.ask_containers(items).await;
        if !rest.is_empty() {
            let granted = self.granted(user, &rest).await?;
            inquiry.ask_themselves(&rest, &granted).await;
        }
        Ok(inquiry.levels(items))
    }

    /// As `levels`, by asking about every item itself. It takes more calls, and does not
    /// rely on the stored rows for what needs no question.
    pub async fn levels_of_each(
        &self,
        user: &UserId,
        items: &[Item],
        wanted: &[Permission],
    ) -> Vec<Level> {
        let mut inquiry = Inquiry::new(self, user, wanted);
        let checks = items
            .iter()
            .flat_map(|item| wanted.iter().map(|it| item.check(*it)));
        inquiry.ask(checks.collect()).await;
        let answer = |item: &Item| inquiry.level(|it| inquiry.answer(&item.check(it)));
        items.iter().map(answer).collect()
    }

    /// The ids of what the user has a grant on by the stored rows, at least those among
    /// the items.
    async fn granted(&self, user: &UserId, items: &[&Item]) -> AppResult<HashSet<String>> {
        let kind = items.first().map(|item| item.object.kind);
        if kind == Some(ObjectType::Folder) {
            let grants = self.folders.grants_for_user(user).await?;
            return Ok(grants.into_iter().map(|grant| grant.folder_id.0).collect());
        }
        let ids: Vec<_> = items
            .iter()
            .map(|item| item.object.id.as_str().into())
            .collect();
        let grants = self.memberships.document_grants(&ids, user).await?;
        Ok(grants
            .into_iter()
            .map(|grant| grant.document_id.0)
            .collect())
    }
}

/// The questions for one decision or list, and what is known of the answers.
struct Inquiry<'a> {
    rules: &'a GraphRules,
    user: &'a UserId,
    wanted: &'a [Permission],
    until: Instant,
    answers: HashMap<Check, Decision>,
    /// Another call would do no better now.
    has_failed: bool,
}

impl<'a> Inquiry<'a> {
    fn new(rules: &'a GraphRules, user: &'a UserId, wanted: &'a [Permission]) -> Self {
        Self {
            rules,
            user,
            wanted,
            until: Instant::now() + TIME_LIMIT,
            answers: HashMap::new(),
            has_failed: false,
        }
    }

    /// Asks what the containers of the items give. Returns the items that they do not
    /// give everything wanted.
    async fn ask_containers<'i>(&mut self, items: &'i [Item]) -> Vec<&'i Item> {
        let wanted = self.wanted;
        let checks = items
            .iter()
            .flat_map(|item| wanted.iter().flat_map(|it| item.containers(*it)));
        self.ask(checks.collect()).await;
        let is_settled = |item: &Item| wanted.iter().all(|it| self.is_contained(item, *it));
        items.iter().filter(|item| !is_settled(item)).collect()
    }

    /// Asks about the items that the user owns or has a grant on, by the stored rows. The
    /// others have no relationship of their own to the user.
    async fn ask_themselves(&mut self, items: &[&Item], granted: &HashSet<String>) {
        let is_related = |item: &&&Item| {
            item.private_owner.as_ref() == Some(self.user) || granted.contains(&item.object.id)
        };
        let missing = |item: &&Item| {
            let missing = self.wanted.iter().copied();
            let missing = missing.filter(|it| !self.is_contained(item, *it));
            missing.map(|it| item.check(it)).collect::<Vec<_>>()
        };
        let checks: Vec<_> = items.iter().filter(is_related).flat_map(missing).collect();
        self.ask(checks).await;
    }

    /// Asks everything not asked before, in several calls if needed. What gets no answer
    /// is remembered as such. Answers that a process keeps from one decision to the next
    /// (design D-6) belong between here and the service.
    async fn ask(&mut self, checks: Vec<Check>) {
        let mut new = Vec::new();
        for check in checks {
            if !self.answers.contains_key(&check) {
                self.answers.insert(check.clone(), Decision::NoAnswer);
                new.push(check);
            }
        }
        let mut calls = new.chunks(CHECKS_PER_CALL);
        let mut running = JoinSet::new();
        loop {
            while !self.has_failed && running.len() < CALLS_AT_ONCE {
                let Some(call) = calls.next() else { break };
                running.spawn(self.call(call.to_vec()));
            }
            let Some(answered) = running.join_next().await else {
                return;
            };
            let answered = answered
                .unwrap_or_else(|error| Err(RelationshipError::Unavailable(error.to_string())));
            self.record(answered);
        }
    }

    fn call(
        &self,
        checks: Vec<Check>,
    ) -> impl Future<Output = RelationshipResult<Vec<(Check, Decision)>>> + use<> {
        let (relationships, user) = (self.rules.relationships.clone(), self.user.clone());
        let until = self.until;
        async move {
            let answer = timeout_at(until, relationships.check_bulk(&user, &checks)).await;
            let out_of_time = || RelationshipError::Unavailable("the time is up".to_owned());
            let decisions = answer.unwrap_or_else(|_| Err(out_of_time()))?;
            Ok(checks.into_iter().zip(decisions).collect())
        }
    }

    fn record(&mut self, answered: RelationshipResult<Vec<(Check, Decision)>>) {
        match answered {
            Ok(answers) => self.answers.extend(answers),
            Err(error) => {
                self.has_failed = true;
                self.rules.failures.report(&error);
            }
        }
    }

    fn answer(&self, check: &Check) -> Decision {
        self.answers.get(check).copied().unwrap_or(Decision::Denied)
    }

    fn is_contained(&self, item: &Item, permission: Permission) -> bool {
        let mut containers = item.containers(permission);
        containers.any(|check| self.answer(&check) == Decision::Allowed)
    }

    /// The answer about an item counts for what contains it too, because the graph leads
    /// from one to the other.
    fn decision(&self, item: &Item, permission: Permission) -> Decision {
        if self.is_contained(item, permission) {
            return Decision::Allowed;
        }
        match self.answers.get(&item.check(permission)) {
            Some(answer) => *answer,
            None => {
                let mut containers = item.containers(permission);
                let is_open = containers.any(|check| self.answer(&check) == Decision::NoAnswer);
                match is_open {
                    true => Decision::NoAnswer,
                    false => Decision::Denied,
                }
            }
        }
    }

    fn levels(&self, items: &[Item]) -> Vec<Level> {
        let items = items.iter();
        let levels = items.map(|item| self.level(|permission| self.decision(item, permission)));
        levels.collect()
    }

    fn level(&self, decide: impl Fn(Permission) -> Decision) -> Level {
        let decisions = self.wanted.iter().map(|it| (it.role(), decide(*it)));
        let decisions: Vec<_> = decisions.collect();
        let strongest = |matches: fn(Decision) -> bool| {
            let chosen = decisions.iter().filter(|(_, decision)| matches(*decision));
            chosen.map(|(role, _)| *role).max()
        };
        Level::between(
            strongest(|decision| decision == Decision::Allowed),
            strongest(|decision| decision != Decision::Denied),
        )
    }
}

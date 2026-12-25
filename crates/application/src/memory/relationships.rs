use crate::ports::relationships::{
    Check, Decision, MAX_ITEMS, Operation, RelationshipBatch, RelationshipError,
    RelationshipResult, Relationships,
};
use async_trait::async_trait;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationship_model::{Proof, RelationshipModel};
use cyberarche_domain::relationships::{ObjectRef, Relationship, Subject};
use parking_lot::Mutex;
use std::collections::{BTreeSet, HashSet, VecDeque};

/// The limits of Pyloros: how far a check goes from object to object, and how many
/// proofs and relationships one check and one call look at.
const MAX_STEPS: usize = 16;
const CHECK_WORK: usize = 1_024;
const CALL_WORK: usize = 16_384;
const UNKNOWN_USER: &str = "Unknown relationship account";

/// Answers as Pyloros does, limits included.
#[derive(Debug, Default)]
pub struct MemoryRelationships {
    graph: Mutex<Graph>,
    /// The users with an account; `None` when every user has one.
    accounts: Option<HashSet<UserId>>,
}

#[derive(Debug, Default)]
struct Graph {
    model: Option<RelationshipModel>,
    relationships: BTreeSet<Relationship>,
}

impl MemoryRelationships {
    pub fn with_accounts(accounts: impl IntoIterator<Item = UserId>) -> Self {
        Self {
            accounts: Some(accounts.into_iter().collect()),
            ..Self::default()
        }
    }

    fn has_account(&self, user: &UserId) -> bool {
        let accounts = self.accounts.as_ref();
        accounts.is_none_or(|accounts| accounts.contains(user))
    }

    fn refusal(&self, model: &RelationshipModel, new: &Relationship) -> Option<&'static str> {
        if !accepts(model, new) {
            return Some("Relationship is not declared in the model");
        }
        match &new.subject {
            Subject::User(_, user) if !self.has_account(user) => Some(UNKNOWN_USER),
            _ => None,
        }
    }
}

fn accepts(model: &RelationshipModel, relationship: &Relationship) -> bool {
    let (subject, _) = relationship.subject();
    let kind = relationship.object.kind.as_str();
    model.accepts(kind, relationship.relation(), subject)
}

/// The relationships are ordered by object, and then the users before what it is in.
fn of_object<'a>(
    relationships: &'a BTreeSet<Relationship>,
    object: &ObjectRef,
) -> impl Iterator<Item = &'a Relationship> {
    let first = Relationship::role(object.clone(), Role::Viewer, &UserId::from(""));
    let from_there = relationships.range(first..);
    from_there.take_while(move |known| known.object == *object)
}

fn ensure_size(items: usize) -> RelationshipResult<()> {
    if (1..=MAX_ITEMS).contains(&items) {
        return Ok(());
    }
    let reason = format!("a call has between 1 and {MAX_ITEMS} items");
    Err(RelationshipError::Rejected(reason))
}

fn refused(index: usize, reason: &str) -> RelationshipError {
    RelationshipError::RefusedOperation {
        operation: Operation::Write,
        index,
        is_unknown_user: reason == UNKNOWN_USER,
        reason: reason.to_owned(),
    }
}

#[async_trait]
impl Relationships for MemoryRelationships {
    async fn write(&self, batch: &RelationshipBatch) -> RelationshipResult<()> {
        let RelationshipBatch { writes, deletes } = batch;
        ensure_size(writes.len() + deletes.len())?;
        if let Some(index) = writes.iter().position(|write| deletes.contains(write)) {
            let reason = "A batch cannot write and delete the same relationship";
            return Err(refused(index, reason));
        }
        let mut graph = self.graph.lock();
        for (index, write) in writes.iter().enumerate() {
            let model = graph.model.as_ref().ok_or(RelationshipError::NoModel)?;
            if let Some(reason) = self.refusal(model, write) {
                return Err(refused(index, reason));
            }
        }
        graph.relationships.extend(writes.iter().cloned());
        graph.relationships.retain(|known| !deletes.contains(known));
        Ok(())
    }

    async fn check_bulk(
        &self,
        user: &UserId,
        checks: &[Check],
    ) -> RelationshipResult<Vec<Decision>> {
        ensure_size(checks.len())?;
        let graph = self.graph.lock();
        let model = graph.model.as_ref().ok_or(RelationshipError::NoModel)?;
        let is_known = |check: &Check| {
            let kind = check.object.kind.as_str();
            model.proofs(kind, check.permission_name()).is_some()
        };
        if !checks.iter().all(is_known) {
            let reason = "Unknown object type or permission".to_owned();
            return Err(RelationshipError::Rejected(reason));
        }
        if !self.has_account(user) {
            return Ok(vec![Decision::Denied; checks.len()]);
        }
        let mut left = CALL_WORK;
        let decisions = checks.iter().map(|check| {
            let work = left.min(CHECK_WORK);
            let mut search = Search::new(model, &graph.relationships, user, work);
            let decision = search.decide(check);
            left -= work - search.work;
            decision
        });
        Ok(decisions.collect())
    }

    async fn of_object(&self, object: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        let graph = self.graph.lock();
        Ok(of_object(&graph.relationships, object).cloned().collect())
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        Ok(self.graph.lock().model.clone())
    }

    async fn write_model(&self, model: &RelationshipModel) -> RelationshipResult<()> {
        if let Some(defect) = model.defect() {
            return Err(RelationshipError::Rejected(defect));
        }
        let mut graph = self.graph.lock();
        if !graph
            .relationships
            .iter()
            .all(|known| accepts(model, known))
        {
            let reason = "Stored relationships conflict with the proposed model".to_owned();
            return Err(RelationshipError::Rejected(reason));
        }
        graph.model = Some(model.clone());
        Ok(())
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        Ok(Vec::new())
    }
}

/// Follows the relationships from an object, breadth first, until a proof is found.
struct Search<'a> {
    model: &'a RelationshipModel,
    relationships: &'a BTreeSet<Relationship>,
    user: &'a UserId,
    /// How much more it may look at.
    work: usize,
    /// Whether something was left out, so that not finding a proof means nothing.
    is_cut: bool,
    seen: HashSet<(&'a ObjectRef, &'a str)>,
    next: VecDeque<(&'a ObjectRef, &'a str, usize)>,
}

impl<'a> Search<'a> {
    fn new(
        model: &'a RelationshipModel,
        relationships: &'a BTreeSet<Relationship>,
        user: &'a UserId,
        work: usize,
    ) -> Self {
        Self {
            model,
            relationships,
            user,
            work,
            is_cut: false,
            seen: HashSet::new(),
            next: VecDeque::new(),
        }
    }

    fn decide(&mut self, check: &'a Check) -> Decision {
        self.visit_later(&check.object, check.permission_name(), 0);
        while let Some((object, permission, steps)) = self.next.pop_front() {
            if self.is_proved(object, permission, steps) {
                return Decision::Allowed;
            }
        }
        match self.is_cut {
            true => Decision::NoAnswer,
            false => Decision::Denied,
        }
    }

    fn visit_later(&mut self, object: &'a ObjectRef, permission: &'a str, steps: usize) {
        if !self.seen.insert((object, permission)) {
            return;
        }
        if steps > MAX_STEPS {
            self.is_cut = true;
        } else {
            self.next.push_back((object, permission, steps));
        }
    }

    /// As much of `wanted` as there is work left for.
    fn spend(&mut self, wanted: usize) -> usize {
        let spent = wanted.min(self.work);
        self.is_cut |= spent < wanted;
        self.work -= spent;
        spent
    }

    fn is_proved(&mut self, object: &'a ObjectRef, permission: &'a str, steps: usize) -> bool {
        let model = self.model;
        let proofs = model.proofs(object.kind.as_str(), permission);
        let proofs = proofs.unwrap_or_default();
        let proofs = &proofs[..self.spend(proofs.len())];
        if proofs.iter().any(|proof| self.is_direct(object, proof)) {
            return true;
        }
        for proof in proofs {
            if let Proof::Inherited { via, permission } = proof {
                let above = self.related(object, via);
                let count = self.spend(above.len());
                for object in &above[..count] {
                    self.visit_later(object, permission, steps + 1);
                }
            }
        }
        false
    }

    fn is_direct(&self, object: &ObjectRef, proof: &Proof) -> bool {
        let Proof::Direct { relation } = proof else {
            return false;
        };
        of_object(self.relationships, object).any(|known| {
            let is_user = matches!(&known.subject, Subject::User(_, user) if user == self.user);
            is_user && known.relation() == relation
        })
    }

    fn related(&self, object: &ObjectRef, relation: &str) -> Vec<&'a ObjectRef> {
        let related = of_object(self.relationships, object).filter_map(|known| {
            let Subject::Parent(parent) = &known.subject else {
                return None;
            };
            (known.relation() == relation).then_some(parent)
        });
        related.collect()
    }
}

//! The model of a relationship graph: which relations its objects have, and which of
//! them prove a permission. It follows the rules of Pyloros.

use crate::relationships::USER;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Known to Pyloros without being in a model.
const ORGANIZATION: &str = "organization";
const ORGANIZATION_PERMISSION: &str = "member";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationshipModel {
    pub types: BTreeMap<String, TypeDefinition>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeDefinition {
    /// The types of subject that each relation accepts. Their order means nothing.
    pub relations: BTreeMap<String, BTreeSet<String>>,
    /// Any one of its proofs gives a permission.
    pub permissions: BTreeMap<String, Vec<Proof>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Proof {
    /// The user is the subject of the relation.
    Direct { relation: String },
    /// The user has the permission on an object that is the subject of `via`.
    Inherited { via: String, permission: String },
}

impl RelationshipModel {
    pub fn proofs(&self, kind: &str, permission: &str) -> Option<&[Proof]> {
        let definition = self.types.get(kind)?;
        definition.permissions.get(permission).map(Vec::as_slice)
    }

    pub fn accepts(&self, kind: &str, relation: &str, subject: &str) -> bool {
        let definition = self.types.get(kind);
        let subjects = definition.and_then(|definition| definition.relations.get(relation));
        subjects.is_some_and(|subjects| subjects.contains(subject))
    }

    /// Why Pyloros would refuse the model, if it would.
    pub fn defect(&self) -> Option<String> {
        self.types.iter().find_map(|(kind, definition)| {
            if [USER, ORGANIZATION].contains(&kind.as_str()) {
                return Some(format!("{kind} is a type of Pyloros itself"));
            }
            self.relation_defect(kind, definition)
                .or_else(|| self.permission_defect(kind, definition))
        })
    }

    fn relation_defect(&self, kind: &str, definition: &TypeDefinition) -> Option<String> {
        let is_known = |subject: &String| {
            [USER, ORGANIZATION].contains(&subject.as_str()) || self.types.contains_key(subject)
        };
        let mut relations = definition.relations.iter();
        let (name, _) = relations
            .find(|(_, subjects)| subjects.is_empty() || !subjects.iter().all(is_known))?;
        Some(format!("{kind}: the relation {name} needs known subjects"))
    }

    fn permission_defect(&self, kind: &str, definition: &TypeDefinition) -> Option<String> {
        let mut permissions = definition.permissions.iter();
        let (name, _) = permissions.find(|(_, proofs)| {
            let is_provable = |proof: &Proof| self.is_provable(definition, proof);
            proofs.is_empty() || !proofs.iter().all(is_provable)
        })?;
        Some(format!("{kind}: the permission {name} cannot be proved"))
    }

    fn is_provable(&self, definition: &TypeDefinition, proof: &Proof) -> bool {
        let subjects = |relation: &String| definition.relations.get(relation);
        match proof {
            Proof::Direct { relation } => {
                subjects(relation).is_some_and(|subjects| subjects.contains(USER))
            }
            Proof::Inherited { via, permission } => {
                let objects = subjects(via).into_iter().flatten();
                let mut objects = objects.filter(|subject| *subject != USER).peekable();
                objects.peek().is_some() && objects.all(|kind| self.has(kind, permission))
            }
        }
    }

    fn has(&self, kind: &str, permission: &str) -> bool {
        match kind {
            ORGANIZATION => permission == ORGANIZATION_PERMISSION,
            _ => self.proofs(kind, permission).is_some(),
        }
    }

    /// What is different in `installed`, one line each.
    pub fn differences(&self, installed: &Self) -> Vec<String> {
        let mut found = differing_names("type", &self.types, &installed.types, |_, _| true);
        for (kind, expected) in &self.types {
            let Some(installed) = installed.types.get(kind) else {
                continue;
            };
            found.extend(differing_names(
                &format!("{kind}: relation"),
                &expected.relations,
                &installed.relations,
                PartialEq::eq,
            ));
            found.extend(differing_names(
                &format!("{kind}: permission"),
                &expected.permissions,
                &installed.permissions,
                PartialEq::eq,
            ));
        }
        found
    }
}

fn differing_names<T>(
    what: &str,
    expected: &BTreeMap<String, T>,
    installed: &BTreeMap<String, T>,
    is_same: impl Fn(&T, &T) -> bool,
) -> Vec<String> {
    let names: BTreeSet<&String> = expected.keys().chain(installed.keys()).collect();
    let differences = names.into_iter().filter_map(|name| {
        let difference = match (expected.get(name), installed.get(name)) {
            (Some(expected), Some(installed)) if is_same(expected, installed) => return None,
            (Some(_), Some(_)) => "is different",
            (Some(_), None) => "is not installed",
            (None, _) => "is installed but not expected",
        };
        Some(format!("{what} {name} {difference}"))
    });
    differences.collect()
}

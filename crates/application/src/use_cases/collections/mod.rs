//! Collections: workspace databases whose rows are documents
//! (collections-foundation, -formula and -relations-rollups specs).
//!
//! Reading needs the viewer role on the workspace, writing the editor role.

mod query;
mod rows;
mod values;

pub use query::{RowTitle, ViewRows};

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::collections::CollectionRepository;
use crate::ports::repositories::DocumentRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::documents::DocumentUseCases;
use cyberarche_domain::collections::{
    Collection, Filter, PropertyDef, PropertyType, Sort, TITLE_PROPERTY, View, ViewKind,
};
use cyberarche_domain::formula::validate_formula;
use cyberarche_domain::ids::{CollectionId, TenantId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::pyvalue::str_repr;
use cyberarche_domain::rollup::ROLLUP_FUNCTIONS;
use std::sync::Arc;

/// Changes to a property; `None` keeps the current value.
#[derive(Debug, Clone, Default)]
pub struct PropertyChanges {
    pub name: Option<String>,
    pub options: Option<Vec<String>>,
    pub formula: Option<String>,
    pub relation_collection_id: Option<String>,
    pub rollup_relation_property_id: Option<String>,
    pub rollup_target_property_id: Option<String>,
    pub rollup_function: Option<String>,
    pub reminder_minutes: Option<i32>,
}

/// Changes to a view; `None` keeps the current value and `Some(None)` clears it.
#[derive(Debug, Clone, Default)]
pub struct ViewChanges {
    pub name: Option<String>,
    pub filters: Option<Vec<Filter>>,
    pub sorts: Option<Vec<Sort>>,
    pub group_by: Option<Option<String>>,
    pub date_by: Option<Option<String>>,
}

pub struct CollectionUseCases {
    pub collections: Arc<dyn CollectionRepository>,
    pub document_rows: Arc<dyn DocumentRepository>,
    pub documents: Arc<DocumentUseCases>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl CollectionUseCases {
    pub async fn create(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        name: &str,
    ) -> AppResult<Collection> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let collection = Collection::with_default_view(
            self.ids.new_id().into(),
            caller.tenant_id.clone(),
            workspace.clone(),
            name,
            &self.ids.new_id(),
            self.clock.now(),
        )?;
        self.collections.add(&collection).await?;
        Ok(collection)
    }

    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Collection>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.collections
            .list_in_workspace(&caller.tenant_id, workspace)
            .await
    }

    pub async fn get(&self, caller: &CallerContext, id: &CollectionId) -> AppResult<Collection> {
        self.require(caller, id, Role::Viewer).await
    }

    pub async fn rename(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        name: &str,
    ) -> AppResult<Collection> {
        let collection = self.require(caller, id, Role::Editor).await?;
        self.save(collection.with_name(name)?).await
    }

    pub async fn delete(&self, caller: &CallerContext, id: &CollectionId) -> AppResult<()> {
        self.require(caller, id, Role::Editor).await?;
        self.collections.delete(&caller.tenant_id, id).await
    }

    /// Adds a property; `definition.id` is replaced with a new id.
    pub async fn add_property(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        definition: PropertyDef,
    ) -> AppResult<Collection> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        let mut property = PropertyDef {
            id: self.ids.new_id(),
            name: valid_property_name(&definition.name)?,
            ..definition
        };
        if property.kind == PropertyType::Formula {
            property.options.clear();
        }
        if property.kind == PropertyType::Formula || !property.formula.is_empty() {
            validate_formula(&property.formula)?;
        }
        if property.kind != PropertyType::Date {
            property.reminder_minutes = -1;
        }
        self.validate_links(&caller.tenant_id, &collection, &property)
            .await?;
        collection.properties.push(property);
        self.save(collection).await
    }

    pub async fn update_property(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        property_id: &str,
        changes: PropertyChanges,
    ) -> AppResult<Collection> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        let at = position(&collection, property_id)?;
        let new_formula = changes.formula.as_ref().is_some_and(|f| !f.is_empty());
        let edited = changed(collection.properties[at].clone(), changes)?;
        if edited.kind == PropertyType::Formula || new_formula {
            validate_formula(&edited.formula)?;
        }
        self.validate_links(&caller.tenant_id, &collection, &edited)
            .await?;
        collection.properties[at] = edited;
        self.save(collection).await
    }

    /// Removes a property from the schema. Values stored on rows stay, unread.
    pub async fn remove_property(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        property_id: &str,
    ) -> AppResult<Collection> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        let at = position(&collection, property_id)?;
        collection.properties.remove(at);
        self.save(collection).await
    }

    pub async fn create_view(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        name: &str,
        kind: ViewKind,
    ) -> AppResult<View> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        let name = match name.trim() {
            "" => "View",
            name => name,
        };
        let view = View::new(self.ids.new_id(), name, kind);
        collection.views.push(view.clone());
        self.save(collection).await?;
        Ok(view)
    }

    pub async fn update_view(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        view_id: &str,
        changes: ViewChanges,
    ) -> AppResult<View> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        let view = collection
            .views
            .iter_mut()
            .find(|view| view.id == view_id)
            .ok_or_else(|| AppError::not_found("view not found"))?;
        set(&mut view.name, changes.name);
        set(&mut view.filters, changes.filters);
        set(&mut view.sorts, changes.sorts);
        set(&mut view.group_by, changes.group_by);
        set(&mut view.date_by, changes.date_by);
        let view = view.clone();
        self.save(collection).await?;
        Ok(view)
    }

    pub async fn delete_view(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        view_id: &str,
    ) -> AppResult<()> {
        let mut collection = self.require(caller, id, Role::Editor).await?;
        if collection.view(view_id).is_none() {
            return Err(AppError::not_found("view not found"));
        }
        if collection.views.len() == 1 {
            return Err(AppError::validation(
                "a collection must keep at least one view",
            ));
        }
        collection.views.retain(|view| view.id != view_id);
        self.save(collection).await?;
        Ok(())
    }

    async fn save(&self, collection: Collection) -> AppResult<Collection> {
        self.collections.update(&collection).await?;
        Ok(collection)
    }

    async fn require(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        role: Role,
    ) -> AppResult<Collection> {
        let collection = self
            .collections
            .get(&caller.tenant_id, id)
            .await?
            .ok_or_else(|| AppError::not_found("collection not found"))?;
        self.access
            .require_workspace(caller, &collection.workspace_id, role)
            .await?;
        Ok(collection)
    }

    /// Checks what a relation or rollup property points at.
    async fn validate_links(
        &self,
        tenant: &TenantId,
        collection: &Collection,
        property: &PropertyDef,
    ) -> AppResult<()> {
        match property.kind {
            PropertyType::Relation => {
                self.relation_target(tenant, property).await?;
                Ok(())
            }
            PropertyType::Rollup => self.validate_rollup(tenant, collection, property).await,
            _ => Ok(()),
        }
    }

    async fn relation_target(
        &self,
        tenant: &TenantId,
        relation: &PropertyDef,
    ) -> AppResult<Collection> {
        let target = relation.relation_collection_id.as_str();
        if target.is_empty() {
            return Err(AppError::validation(
                "a relation requires a target collection",
            ));
        }
        self.collections
            .get(tenant, &target.into())
            .await?
            .ok_or_else(|| AppError::validation("relation target collection not found"))
    }

    async fn validate_rollup(
        &self,
        tenant: &TenantId,
        collection: &Collection,
        property: &PropertyDef,
    ) -> AppResult<()> {
        let function = property.rollup_function.as_str();
        if !ROLLUP_FUNCTIONS.contains(&function) {
            let message = format!("unknown rollup function {}", str_repr(function));
            return Err(AppError::validation(&message));
        }
        let relation = collection
            .property(&property.rollup_relation_property_id)
            .filter(|relation| relation.kind == PropertyType::Relation)
            .ok_or_else(|| AppError::validation("a rollup must follow a relation property"))?;
        let target = self.relation_target(tenant, relation).await?;
        let target_id = property.rollup_target_property_id.as_str();
        if target_id != TITLE_PROPERTY && target.property(target_id).is_none() {
            return Err(AppError::validation("rollup target property not found"));
        }
        Ok(())
    }
}

fn set<T>(field: &mut T, change: Option<T>) {
    if let Some(value) = change {
        *field = value;
    }
}

fn changed(mut property: PropertyDef, changes: PropertyChanges) -> AppResult<PropertyDef> {
    if let Some(name) = changes.name {
        property.name = valid_property_name(&name)?;
    }
    set(&mut property.options, changes.options);
    set(&mut property.formula, changes.formula);
    set(
        &mut property.relation_collection_id,
        changes.relation_collection_id,
    );
    set(
        &mut property.rollup_relation_property_id,
        changes.rollup_relation_property_id,
    );
    set(
        &mut property.rollup_target_property_id,
        changes.rollup_target_property_id,
    );
    set(&mut property.rollup_function, changes.rollup_function);
    set(&mut property.reminder_minutes, changes.reminder_minutes);
    Ok(property)
}

fn position(collection: &Collection, property_id: &str) -> AppResult<usize> {
    let mut properties = collection.properties.iter();
    properties
        .position(|property| property.id == property_id)
        .ok_or_else(|| AppError::not_found("property not found"))
}

fn valid_property_name(name: &str) -> AppResult<String> {
    match name.trim() {
        "" => Err(AppError::validation("property name must not be empty")),
        name => Ok(name.to_owned()),
    }
}

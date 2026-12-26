//! The model that is installed in the identity service.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::relationship_model::RelationshipModel;
use cyberarche_domain::relationships::{ObjectType, Permission};
use serde_json::{Value, json};

fn stored() -> Value {
    let file = include_str!("../../../deploy/pyloros/rebac-model.json");
    serde_json::from_str(file).unwrap()
}

fn model(value: Value) -> RelationshipModel {
    serde_json::from_value(value).unwrap()
}

#[test]
fn the_deployed_model_is_one_that_pyloros_accepts() {
    assert_eq!(model(stored()).defect(), None);
}

#[test]
fn the_model_has_every_permission_that_is_asked_about() {
    let model = model(stored());
    for permission in Permission::ALL {
        for kind in ObjectType::ALL {
            let proofs = model.proofs(kind.as_str(), permission.as_str());
            assert!(proofs.is_some(), "{kind:?}, {permission:?}");
        }
        let proofs = model.proofs("folder", permission.inside());
        assert!(proofs.is_some(), "{permission:?} inside a folder");
    }
}

#[test]
fn models_that_pyloros_refuses_have_a_defect() {
    let direct = json!([{"relation": "viewer"}]);
    let inherited = json!([{"via": "parent", "permission": "read"}]);
    let with = |relations: Value, read: Value| json!({"types": {"doc": {"relations": relations, "permissions": {"read": read}}}});
    let organization = json!([{"via": "owner", "permission": "member"}]);
    let accepted = [
        with(json!({"viewer": ["user"]}), direct.clone()),
        with(json!({"parent": ["doc"]}), inherited.clone()),
        with(json!({"owner": ["organization"]}), organization),
    ];
    for accepted in accepted {
        assert_eq!(model(accepted.clone()).defect(), None, "{accepted}");
    }
    let refused = [
        with(json!({}), direct.clone()),
        with(json!({"viewer": []}), direct.clone()),
        with(json!({"viewer": ["doc"]}), direct),
        with(json!({"parent": ["nothing"]}), inherited.clone()),
        with(json!({"parent": ["user"]}), inherited.clone()),
        with(json!({"parent": ["organization"]}), inherited),
        with(json!({"viewer": ["user"]}), json!([])),
        json!({"types": {"user": {"relations": {}, "permissions": {}}}}),
    ];
    for refused in refused {
        assert!(model(refused.clone()).defect().is_some(), "{refused}");
    }
}

#[test]
fn the_order_of_subjects_is_no_difference() {
    let with = |subjects| {
        let mut changed = stored();
        changed["types"]["folder"]["relations"]["parent"] = subjects;
        model(changed)
    };
    let expected = with(json!(["folder", "teamspace"]));
    let other = with(json!(["teamspace", "folder"]));
    assert_eq!(expected.differences(&other), Vec::<String>::new());
}

#[test]
fn every_difference_is_named() {
    let mut other = stored();
    let types = other["types"].as_object_mut().unwrap();
    types.remove("workspace");
    types.insert("group".into(), json!({"relations": {}, "permissions": {}}));
    let folder = &mut types["folder"];
    folder["relations"]["parent"] = json!(["teamspace"]);
    folder["permissions"]
        .as_object_mut()
        .unwrap()
        .remove("annotate");
    folder["permissions"]["read"] = json!([{"relation": "viewer"}]);
    let expected = [
        "type group is installed but not expected",
        "type workspace is not installed",
        "folder: relation parent is different",
        "folder: permission annotate is not installed",
        "folder: permission read is different",
    ];
    let installed: RelationshipModel = model(other);
    assert_eq!(model(stored()).differences(&installed), expected);
}

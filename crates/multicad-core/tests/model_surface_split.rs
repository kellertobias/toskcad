//! The surface cut source record: identities, kept sides, links and the
//! schema it is read back under.
use multicad_core::{
    document::{Definition, EntityId, Link},
    model::*,
};

fn definition(side: SurfaceSide, keep: SurfaceSplitKeep) -> SurfaceSplitDefinition {
    SurfaceSplitDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        target: BodyInput {
            body: EntityId::new(),
            producer: EntityId::new(),
        },
        cutter: EntityId::new(),
        side,
        keep,
    }
}

#[test]
fn a_side_must_be_kept_and_identities_must_be_distinct() {
    for keep in [
        SurfaceSplitKeep::Both,
        SurfaceSplitKeep::Front,
        SurfaceSplitKeep::Back,
    ] {
        for &side in keep.sides() {
            assert!(definition(side, keep).validate().is_ok());
        }
    }
    assert!(
        definition(SurfaceSide::Back, SurfaceSplitKeep::Front)
            .validate()
            .is_err()
    );
    assert!(
        definition(SurfaceSide::Front, SurfaceSplitKeep::Back)
            .validate()
            .is_err()
    );
    let mut same = definition(SurfaceSide::Front, SurfaceSplitKeep::Both);
    same.cutter = same.target.body;
    assert!(same.validate().is_err());
    let mut nil = definition(SurfaceSide::Front, SurfaceSplitKeep::Both);
    nil.cutter = EntityId::nil();
    assert!(nil.validate().is_err());
}

#[test]
fn the_record_links_its_target_producer_and_cutter_and_reads_back() {
    let source = definition(SurfaceSide::Back, SurfaceSplitKeep::Both);
    assert_eq!(
        source.inputs().unwrap(),
        vec![
            Link::new(
                source.target.producer,
                format!("target/{}/producer", source.target.body)
            ),
            Link::new(source.cutter, "cutter"),
        ]
    );
    assert_eq!(source.consumed_inputs(), vec![source.target.clone()]);
    let saved = source.definition().unwrap();
    assert_eq!(saved.type_id, SURFACE_SPLIT_TYPE);
    assert_eq!(
        SurfaceSplitDefinition::from_definition(&saved).unwrap(),
        source
    );
    let newer = Definition {
        schema_version: SURFACE_SPLIT_SCHEMA + 1,
        ..saved.clone()
    };
    assert!(SurfaceSplitDefinition::from_definition(&newer).is_err());
    let mut unknown = saved;
    unknown.data["thickness_mm"] = serde_json::json!(0.1);
    assert!(SurfaceSplitDefinition::from_definition(&unknown).is_err());
}

#[test]
fn a_request_allocates_one_named_output_per_kept_side() {
    let target = BodyInput {
        body: EntityId::new(),
        producer: EntityId::new(),
    };
    let both = SurfaceSplitRequest::new(target.clone(), EntityId::new(), SurfaceSplitKeep::Both);
    assert_eq!(
        both.outputs.iter().map(|o| o.side).collect::<Vec<_>>(),
        vec![SurfaceSide::Front, SurfaceSide::Back]
    );
    let back = SurfaceSplitRequest::new(target, EntityId::new(), SurfaceSplitKeep::Back);
    assert_eq!(back.outputs.len(), 1);
    assert_eq!(back.outputs[0].name, "Surface cut back");
}

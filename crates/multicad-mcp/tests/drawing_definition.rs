//! Exercise the wire format against a real, deliberately off-origin panel.
use multicad_core::{
    commands::{Actor, Channel},
    document::Document,
    drawings,
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

fn call() -> Call {
    Call {
        actor: Actor {
            id: "mcp:drawing".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn panel() -> (Headless, Value) {
    let host = Headless::new(
        Workspace::new(Document::new("Drawings").unwrap()).unwrap(),
        None,
        false,
    );
    let stock = dispatch(
        &host,
        &call(),
        "create_panel_stock",
        json!({
            "expected_revision":0,"name":"Birch 18","material_name":"Birch","thickness_mm":18,
            "sheet_length_mm":2500,"sheet_width_mm":1250
        }),
    )
    .unwrap();
    let panel=dispatch(&host,&call(),"create_panel",json!({
        "expected_revision":1,"name":"Shelf","stock":stock["stock"],"plane":"xy",
        "origin_mm":[3000,4000,0],"length":{"value":600,"unit":"mm"},"width":{"value":300,"unit":"mm"}
    })).unwrap();
    (host, panel["part"].clone())
}

#[test]
fn standard_and_individual_views_are_persistent_and_editable_by_id() {
    let (host, part) = panel();
    let run = |tool: &str, args: Value| dispatch(&host, &call(), tool, args).unwrap();
    let created = run(
        "set_drawing",
        json!({
            "expected_revision":2,"name":"Plans","pages":[
                {"paper":"a3","projection":"third_angle","title":"Shelf","standard_views":[part]},
                {"views":[{"sources":[part],"direction":"top","hidden_lines":true}]}
            ]
        }),
    );
    assert_eq!(created["revision"], 3);
    let book = &created["book"];
    let sheet = &created["pages"][0];
    let views = sheet["views"].as_array().unwrap();
    assert_eq!(views.len(), 4);
    assert_eq!(sheet["projections"].as_array().unwrap().len(), 2);
    assert_eq!(views[0]["position_mm"][0], views[1]["position_mm"][0]);
    assert!(
        views[1]["position_mm"][1].as_f64().unwrap() < views[0]["position_mm"][1].as_f64().unwrap()
    );
    assert_eq!(views[0]["position_mm"][1], views[2]["position_mm"][1]);
    assert!(views.iter().all(|v| v["scale"] == views[0]["scale"]));
    let page = &created["pages"][1];
    let view = &page["views"][0];
    assert_eq!(view["frame"]["origin_mm"], json!([3300., 4150., 0.]));
    assert!(view["scale"]["denominator"].as_u64().unwrap() > 1);
    let original = host.document();
    let changed = run(
        "set_drawing",
        json!({
            "expected_revision":3,"book":book,"name":"Workshop plans","pages":[
                {"id":page["id"],"author":"JD","views":[
                    {"id":view["id"],"scale":[1,5],"position_mm":[110.,80.]}
                ]},
                {"title":"Section","views":[{"sources":[part],"direction":"top","section_offset_mm":9.}]}
            ]
        }),
    );
    assert_eq!(changed["revision"], 4);
    let list = run("list_drawings", json!({"book":book}));
    assert_eq!(list["revision"], 4);
    let entry = &list["drawings"][0];
    assert_eq!(entry["name"], "Workshop plans");
    assert_eq!(entry["pages"], changed["pages"]);
    assert_eq!(&entry["pages"][0], sheet);
    let edited = &entry["pages"][1]["views"][0];
    assert_eq!(edited["id"], view["id"]);
    assert_eq!(edited["position_mm"], json!([110., 80.]));
    assert_eq!(edited["scale"]["denominator"], 5);
    assert_eq!(edited["hidden_lines"], true);
    assert_eq!(entry["pages"][2]["views"][0]["kind"]["kind"], "section");
    let doc = host.document();
    let key = drawings::books(&doc).next().unwrap();
    assert_eq!(drawings::read(&doc, key).unwrap().pages.len(), 3);
    run("undo", json!({"expected_revision":4}));
    assert_eq!(host.document(), original);
}

#[test]
fn stale_invalid_and_unresolved_edits_leave_the_whole_drawing_unchanged() {
    let (host, part) = panel();
    let set = |args| dispatch(&host, &call(), "set_drawing", args);
    let created =
        set(json!({"expected_revision":2,"name":"A","pages":[{"title":"Original"}]})).unwrap();
    let book = &created["book"];
    let page = &created["pages"][0]["id"];
    let original = host.document();
    assert_eq!(
        set(json!({"expected_revision":2,"book":book,"pages":[{}]}))
            .unwrap_err()
            .code,
        "stale_revision"
    );
    for patch in [
        json!({"id":part}),
        json!({"views":[{"id":part}]}),
        json!({"views":[{"sources":[part],"scale":[1,0]}]}),
        json!({"views":[{"sources":[part],"position_mm":[0.,0.]}]}),
        json!({"views":[{"sources":[part],"section_offset_mm":-200.,"direction":"top"}]}),
        json!({"standard_views":[]}),
    ] {
        let args = json!({"expected_revision":3,"book":book,"pages":[{"id":page,"title":"Changed"},patch]});
        assert!(set(args.clone()).is_err(), "unexpectedly applied {args}");
        assert_eq!(host.document(), original);
    }
    assert_eq!(
        dispatch(&host, &call(), "list_drawings", json!({})).unwrap()["revision"],
        3
    );
}

//! Exercise the MCP drawing contract against real native solid views.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::Document,
    model::{self, PrimitiveParameters, PrimitiveRequest},
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::fs;

fn call() -> Call {
    Call {
        actor: Actor::local(Channel::Mcp),
        cancel: Default::default(),
    }
}

fn drawing(folder: Option<std::path::PathBuf>) -> (Headless, Value) {
    let mut session = Session::new(Document::new("Shop").unwrap()).unwrap();
    let part = PrimitiveRequest::new(
        "Stock",
        PrimitiveParameters::Box {
            size: [80., 50., 20.].map(model::length),
            frame: Default::default(),
        },
    );
    let prepared = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &part).unwrap();
    session.commit(prepared.prepared).unwrap();
    let host = Headless::new(
        Workspace::new(session.document().clone()).unwrap(),
        folder,
        false,
    );
    let page = |number, direction| {
        json!({
            "number":number, "paper":"a3","title":"Stock views",
            "views":[{"direction":direction, "sources":[part.body], "position_mm":[140,110], "scale":[1,2]}]
        })
    };
    let result = dispatch(
        &host,
        &call(),
        "set_drawing",
        json!({
            "expected_revision":0, "name":"Shop drawing",
            "pages":[page("01","front"),page("02","top")]
        }),
    )
    .unwrap();
    (host, result)
}

#[test]
fn export_drawing_writes_book_and_single_pages_from_model_geometry() {
    let folder = tempfile::tempdir().unwrap();
    let (host, drawing) = drawing(Some(folder.path().to_owned()));
    let book = &drawing["book"];
    let sheet = &drawing["pages"][1]["id"];
    let run = |args| dispatch(&host, &call(), "export_drawing", args).unwrap();
    let result = run(json!({"book":book, "file_name":"book.pdf", "expected_revision":1}));
    assert_eq!(result["pages"].as_array().unwrap().len(), 2);
    assert_eq!(result["pages"][1]["id"], *sheet);
    let bytes = fs::read(folder.path().join("book.pdf")).unwrap();
    assert_eq!(result["bytes"], bytes.len());
    assert!(bytes.starts_with(b"%PDF-") && bytes.ends_with(b"%%EOF\n"));
    let pdf = String::from_utf8_lossy(&bytes);
    assert!(pdf.contains("/Count 2 "));
    assert_eq!(pdf.matches("/MediaBox").count(), 2);

    for name in ["top.pdf", "top.svg", "top.dxf"] {
        let result = run(json!({"book":book, "page":sheet, "file_name":name}));
        assert_eq!(result["revision"], 1);
        assert_eq!(result["pages"].as_array().unwrap().len(), 1);
        assert_eq!(result["pages"][0]["number"], "02");
        let bytes = fs::read(folder.path().join(name)).unwrap();
        let data = String::from_utf8_lossy(&bytes);
        match name {
            "top.pdf" => assert_eq!(data.matches("/MediaBox").count(), 1),
            "top.svg" => assert!(data.starts_with("<svg ") && data.contains("class=\"visible\"")),
            "top.dxf" => {
                assert!(data.contains("$INSUNITS\n70\n4\n"));
                assert!(data.contains("LINE\n8\nVIEW_VISIBLE\n"));
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn saved_drawing_selectors_resolve_names_and_numbers_and_refuse_ambiguous_titles() {
    let dir = tempfile::tempdir().unwrap();
    let (host, source) = drawing(Some(dir.path().to_owned()));
    let list = dispatch(
        &host,
        &call(),
        "list_drawings",
        json!({"book":"Shop drawing"}),
    )
    .unwrap();
    assert_eq!(list["drawings"][0]["book"], source["book"]);
    let run = |book, page| {
        dispatch(
            &host,
            &call(),
            "export_drawing",
            json!({"book":book,"page":page,"file_name":"selected.dxf"}),
        )
    };
    assert_eq!(run("Missing", "01").unwrap_err().code, "not_found");
    assert_eq!(run("Shop drawing", "1").unwrap_err().code, "not_found");
    assert_eq!(
        run("Shop drawing", "Stock views").unwrap_err().code,
        "invalid_request"
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    let result = run("Shop drawing", "02").unwrap();
    assert_eq!(result["pages"][0]["id"], source["pages"][1]["id"]);
}

#[test]
fn export_drawing_refuses_ambiguous_stale_missing_or_unsafe_outputs() {
    let folder = tempfile::tempdir().unwrap();
    let (host, source) = drawing(Some(folder.path().to_owned()));
    let book = &source["book"];
    let run = |args| dispatch(&host, &call(), "export_drawing", args).unwrap_err();
    assert_eq!(
        run(json!({"book":book, "file_name":"all.svg"})).code,
        "invalid_request"
    );
    assert_eq!(
        run(json!({"book":book, "page":book, "file_name":"bad.pdf"})).code,
        "not_found"
    );
    assert_eq!(
        run(json!({"book":book, "expected_revision":0, "file_name":"stale.pdf"})).code,
        "stale_revision"
    );
    assert_eq!(
        run(json!({"book":book, "file_name":"not-a-drawing.png"})).code,
        "invalid_request"
    );
    assert_eq!(
        run(json!({"book":book, "file_name":"sub/path.pdf"})).code,
        "out_of_scope"
    );
    assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    let existing = folder.path().join("existing.pdf");
    fs::write(&existing, b"preserve").unwrap();
    run(json!({"book":book, "file_name":"existing.pdf"}));
    assert_eq!(fs::read(existing).unwrap(), b"preserve");
    let (unscoped, source) = drawing(None);
    let error = dispatch(
        &unscoped,
        &call(),
        "export_drawing",
        json!({"book":source["book"],"file_name":"book.pdf"}),
    )
    .unwrap_err();
    assert_eq!(error.code, "out_of_scope");
}

#[test]
fn export_submodel_glb_checks_revision_and_refuses_to_overwrite() {
    let folder = tempfile::tempdir().unwrap();
    let (host, source) = drawing(Some(folder.path().to_owned()));
    let export = |args| dispatch(&host, &call(), "export_submodel_glb", args);
    assert_eq!(
        export(json!({"file_name":"stock.glb","expected_revision":0}))
            .unwrap_err()
            .code,
        "stale_revision"
    );
    assert_eq!(
        export(json!({"file_name":"../stock.glb"}))
            .unwrap_err()
            .code,
        "out_of_scope"
    );
    assert!(export(json!({"file_name":"stock.glb","submodel":source["book"]})).is_err());
    let args = json!({"file_name":"stock.glb","expected_revision":1});
    let result = export(args.clone()).unwrap();
    let bytes = fs::read(folder.path().join("stock.glb")).unwrap();
    assert!(bytes.starts_with(b"glTF"));
    assert_eq!(result["bytes"], bytes.len());
    assert_eq!(result["mesh"]["triangles"], 12);
    assert_eq!(result["mesh"]["build_items"], 1);
    assert!(export(args).is_err());
    assert_eq!(fs::read(folder.path().join("stock.glb")).unwrap(), bytes);
}

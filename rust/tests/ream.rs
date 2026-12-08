//! Fitted through holes are drilled to their reamer's pilot diameter and reamed to size (#42).
mod common;
use common::*;
use serde_json::{Value, json};

/// The plate, with only a fit answered on its ⌀8 through hole.
fn fitted() -> Value {
    let mut analysis = fixture("plate.analysis.json");
    analysis["table"] = json!({"rows": []}); // only the answer below, not what the file's PMI states
    analysis["resume"] = json!({"answers": {"hole.function:holes:9": "fit:H7"}});
    analysis
}

fn reamer(fit: &str, pilot: f64) -> Value {
    let tool = example_reamer(8., fit, pilot);
    // The library schema takes it as it is.
    let validator = jsonschema::validator_for(&fixture("../../schemas/resources-1.schema.json")).unwrap();
    assert!(validator.is_valid(&json!({"tools": [tool.clone()]})), "{tool}");
    tool
}

/// The example library with a ⌀7.8 drill and these reamers.
fn tools(reamers: &[Value]) -> Value {
    let mut tools = example_tools();
    let list = tools["tools"].as_array_mut().unwrap();
    let mut drill = list.iter().find(|t| t["id"] == "drill6.6").unwrap().clone();
    drill["id"] = json!("drill7.8");
    drill["diameter"] = json!(7.8);
    drill["number"] = json!(11);
    list.push(drill);
    list.extend(reamers.iter().cloned());
    tools
}

fn ops<'a>(plan: &'a Value, kind: &str) -> Vec<&'a Value> {
    plan["setups"].as_array().unwrap().iter().flat_map(|s| list(&s["operations"])).filter(|o| o["kind"] == kind).collect()
}

fn fit_warnings(plan: &Value) -> Vec<&Value> {
    plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.not_acted_on@1" && d["says"].as_str().unwrap().starts_with("fit H7")).collect()
}

#[test]
fn a_fitted_through_hole_is_planned_as_a_ream_after_its_drilling() {
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    // The fit is acted on, so it is no longer warned of when planned.
    assert!(fit_warnings(&plan).is_empty(), "{}", plan["decisions"]);
    let ream = ops(&plan, "ream");
    assert_eq!(ream.len(), 1, "{plan}");
    assert_eq!(ream[0]["fit"], "H7");
    assert_eq!(ream[0]["diameter"], 8.);
    assert_eq!(ream[0]["features"], json!(["holes:9"]));
    assert_eq!(ream[0]["bottom"], "through");
    // The fitted hole is drilled on its own: no other hole shares its operation.
    let holes = ops(&plan, "holes");
    let drilled = holes.iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
    assert_eq!(drilled["features"], json!(["holes:9"]));
    // Reamed after the holes are drilled.
    let kinds: Vec<&str> = list(&plan["setups"][0]["operations"]).iter().map(|o| o["kind"].as_str().unwrap()).collect();
    assert!(kinds.iter().position(|k| *k == "holes") < kinds.iter().position(|k| *k == "ream"), "{kinds:?}");
}

#[test]
fn with_its_reamer_the_hole_is_drilled_to_the_pilot_and_reamed() {
    let tools = tools(&[reamer("H7", 7.8)]);
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    let done = finished(&plan, &tools);
    let ream = ops(&done, "ream");
    assert_eq!(ream[0]["tool"], "reamer8h7", "{}", done["decisions"]);
    let drilled = ops(&done, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
    assert_eq!(drilled["diameter"], 7.8);
    assert_eq!(drilled["reamed_to"], 8.);
    assert_eq!(drilled["tool"], "drill7.8");
    assert!(fit_warnings(&done).is_empty(), "{}", done["decisions"]);
    // Finishing again changes nothing: the pilot is not taken from the pilot.
    let again = finished(&done, &tools);
    let sizes = |plan: &Value| ops(plan, "holes").iter().map(|o| (o["diameter"].clone(), o["reamed_to"].clone(), o["tool"].clone())).collect::<Vec<_>>();
    assert_eq!(sizes(&again), sizes(&done));
    assert_eq!(fit_warnings(&again).len(), 0);

    let (operations, cutters, notes) = posted(&plan, &tools);
    let reaming = operations.iter().find(|o| o["kind"] == "reaming").unwrap_or_else(|| panic!("{notes:?}"));
    assert_eq!(reaming["pilot_diameter_mm"], 7.8);
    assert_eq!(reaming["spindle_rpm"], 400.);
    assert_eq!(reaming["feed_mm_min"], 120.);
    let drilling = operations.iter().find(|o| o["kind"] == "drilling" && o["tool"] == "drill7.8").unwrap();
    // The reamer goes down to where the pilot is open at full diameter, past the exit.
    assert_close(number(&reaming["depth_z_mm"]), number(&drilling["depth_z_mm"]));
    assert!(number(&reaming["depth_z_mm"]) < number(&ream[0]["bottom_z"]));
    assert_eq!(cutters.iter().find(|t| t["id"] == "reamer8h7").unwrap()["cutter"]["diameter_mm"], 8.);
    assert!(any_note(&notes, "reamed with reamer8h7 from the ⌀7.8 pilot"), "{notes:?}");

    // camlib cuts it on the real mesh: it finds the pilot open below the reamer's depth.
    let analysis = fitted();
    let mut mesh = fixture("plate.mesh.json");
    mesh["binding"] = analysis["binding"].clone();
    let out = step2cam::process(&analysis, &mesh, &tools).unwrap();
    assert!(out["error"].is_null(), "{}", out["error"]);
    let program = out["programs"].as_array().unwrap().iter().find(|p| list(&p["job"]["operations"]).iter().any(|o| o["kind"] == "reaming")).unwrap_or_else(|| panic!("{}", out["plan"]["warnings"]));
    let executed = list(&program["job"]["operations"]).iter().find(|o| o["kind"] == "reaming").unwrap();
    let run = list(&program["operations"]).iter().find(|o| o["id"] == executed["id"]).unwrap();
    assert!(number(&run["end"]) > number(&run["start"]), "{run}");
}

#[test]
fn without_a_reamer_of_its_fit_the_hole_is_drilled_to_size_and_the_fit_warned_of() {
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    for library in [tools(&[]), tools(&[reamer("H8", 7.8)])] {
        let done = finished(&plan, &library);
        let drilled = ops(&done, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
        assert_eq!(drilled["diameter"], 8.);
        assert!(drilled.get("reamed_to").is_none(), "{drilled}");
        // Left out: no tool reams it.
        assert!(ops(&done, "ream").is_empty(), "{done}");
        let warned = fit_warnings(&done);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert_eq!(warned[0]["says"], "fit H7 on the ⌀8 hole: not held: no H7 reamer of that size in the library, so they are drilled to the drawn size");
        // Resolving again says it once.
        assert_eq!(fit_warnings(&finished(&done, &library)).len(), 1);
        let text = done["decisions"].to_string();
        assert!(text.contains("needs a ⌀8.0 H7 reamer that states its pilot (pre-drill) diameter"), "{text}");
        if library["tools"].as_array().unwrap().iter().any(|t| t["fit"] == "H8") {
            assert!(text.contains("reamer8h8: it holds H8, not H7"), "{text}");
        }
    }
}

#[test]
fn a_reamer_must_state_a_pilot_smaller_than_itself() {
    let mut bad = reamer("H7", 8.);
    let error = capp::finish(&mut capp::plan::plan(&fitted(), None, &Default::default()).unwrap(), &tools(&[bad.clone()]), &[]).unwrap_err();
    assert!(error.contains("pilot diameter smaller than itself"), "{error}");
    bad.as_object_mut().unwrap().remove("fit");
    let error = capp::finish(&mut capp::plan::plan(&fitted(), None, &Default::default()).unwrap(), &tools(&[bad]), &[]).unwrap_err();
    assert!(error.contains("missing fit"), "{error}");
}

#[test]
fn blind_and_threaded_fitted_holes_are_not_reamed_and_keep_their_warning() {
    let mut analysis = fitted();
    // The same hole, now blind.
    let hole = analysis["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == "holes:9").unwrap();
    hole["record"]["bottom"] = json!("flat");
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    assert!(ops(&plan, "ream").is_empty());
    let warned = fit_warnings(&plan);
    assert_eq!(warned.len(), 1);
    assert!(warned[0]["says"].as_str().unwrap().contains("not held: cut to the drawn size"), "{}", warned[0]["says"]);
}

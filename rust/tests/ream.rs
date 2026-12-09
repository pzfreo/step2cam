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

/// A ⌀8 H7 through hole counterbored ⌀14 from the bottom face, so cut from the bottom, where the
/// stock is the part and the hole exits at the stock's bottom; and a plain ⌀8 H7 through hole
/// cut from the top.
fn two_sides() -> Value {
    let bottom = with(hole([0., 0., 1.], [5., 5., -10.], 8., 8., "through"), "cbore", json!({"diameter": 14, "depth": 2}));
    let top = down(-5., -5., 8., 10., "through");
    tapped(json!({"hole.function:holes:0": "fit:H7", "hole.function:holes:1": "fit:H7"}), holes_only(&[bottom, top]))
}

#[test]
fn a_hole_exiting_at_the_stock_bottom_is_reamed_to_it_and_camlib_takes_it() {
    let tools = tools(&[reamer("H7", 7.8)]);
    let plan = capp::plan::plan(&two_sides(), None, &Default::default()).unwrap();
    let done = finished(&plan, &tools);
    let (jobs, _) = step2cam::job::jobs(&done, &tools).unwrap();
    let mut reamed = 0;
    for job in &jobs {
        let stock_bottom = number(&job.manifest["stock"]["min_mm"][2]);
        for op in list(&job.manifest["operations"]).iter().filter(|o| o["kind"] == "reaming") {
            assert!(number(&op["depth_z_mm"]) >= stock_bottom - 1e-9, "{op}");
            reamed += 1;
        }
        step2cam::simulate::simulate(&job.manifest.to_string()).unwrap_or_else(|e| panic!("{}: {e:?}", job.setup));
    }
    assert_eq!(reamed, 2, "{}", done["decisions"]);
}

#[test]
fn an_excluded_ream_leaves_its_holes_drilled_to_size_with_the_fit_warned_of() {
    let tools = tools(&[reamer("H7", 7.8)]);
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    let done = finished(&plan, &tools);
    let n = list(&done["setups"][0]["operations"]).iter().position(|o| o["kind"] == "ream").unwrap() + 1;
    let mut excluded = plan.clone();
    capp::finish(&mut excluded, &tools, &[json!({"operation": format!("top-{n}-ream"), "message": "invalid reaming parameters"})]).unwrap();
    let drilled = ops(&excluded, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
    assert_eq!(drilled["diameter"], 8.);
    assert!(drilled.get("reamed_to").is_none(), "{drilled}");
    assert!(ops(&excluded, "ream").is_empty());
    assert!(list(&excluded["skipped"]).iter().all(|s| s["feature"] != "holes:9"), "{}", excluded["skipped"]);
    let warned = fit_warnings(&excluded);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0]["says"].as_str().unwrap().contains("the ream was refused by the execution engine (invalid reaming parameters)"), "{}", warned[0]["says"]);
}

#[test]
fn the_pilot_is_spotted_like_any_drilled_hole() {
    // The library has a ⌀7.8 drill, not a ⌀8 one: the spot is made for the pilot's drill.
    let tools = tools(&[reamer("H7", 7.8)]);
    let done = finished(&capp::plan::plan(&fitted(), None, &Default::default()).unwrap(), &tools);
    let spotted: Vec<&Value> = ops(&done, "spot_drill").iter().flat_map(|o| list(&o["features"])).collect();
    assert!(spotted.contains(&&json!("holes:9")), "{}", done["decisions"]);
}

#[test]
fn a_pilot_that_cannot_be_cut_open_leaves_the_hole_at_size() {
    // Part material 0.5 mm past the exit: no room for the ⌀7.8 drill's point.
    let tools = tools(&[reamer("H7", 7.8)]);
    let mut plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    for op in plan["setups"][0]["operations"].as_array_mut().unwrap() {
        if (op["kind"] == "holes" || op["kind"] == "ream") && list(&op["features"]).contains(&json!("holes:9")) {
            op["exit_clear_mm"] = json!(0.5);
        }
    }
    let done = finished(&plan, &tools);
    assert!(ops(&done, "ream").is_empty());
    let drilled = ops(&done, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
    assert_eq!(drilled["diameter"], 8.);
    let warned = fit_warnings(&done);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0]["says"].as_str().unwrap().contains("reamer8h7's ⌀7.8 pilot cannot be drilled to full diameter at the exit: part material 0.5 mm beyond it"), "{}", warned[0]["says"]);
}

#[test]
fn a_supplied_reamer_sets_the_pilot() {
    let mut other = reamer("H7", 7.9);
    other["id"] = json!("reamer8b");
    let tools = tools(&[reamer("H7", 7.8), other]);
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    // Its own choice: the larger pilot.
    let own = finished(&plan, &tools);
    assert_eq!(ops(&own, "ream")[0]["tool"], "reamer8b");
    let mut asked = plan.clone();
    asked["supplied_decisions"] = json!([{"rule": "tool.ream@1", "subject": "top:ream", "choice": "reamer8h7", "source": "agent:shop", "reason": "the reamer on the machine"}]);
    let done = finished(&asked, &tools);
    assert_eq!(ops(&done, "ream")[0]["tool"], "reamer8h7", "{}", done["supplied_decisions"]);
    assert_eq!(done["supplied_decisions"][0]["accepted"], true, "{}", done["supplied_decisions"]);
    let drilled = ops(&done, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap();
    assert_eq!(drilled["diameter"], 7.8);
}

#[test]
fn each_unreamed_fitted_hole_is_named_even_where_the_words_repeat() {
    let plan = capp::plan::plan(&two_sides(), None, &Default::default()).unwrap();
    let done = finished(&plan, &tools(&[]));
    let mut named: Vec<String> = fit_warnings(&done).iter().flat_map(|d| list(&d["features"]).iter().map(|f| f.as_str().unwrap().to_string())).collect();
    named.sort();
    assert_eq!(named, ["holes:0", "holes:1"], "{}", done["decisions"]);
}

#[test]
fn resolving_again_without_the_reamer_restores_the_drawn_size() {
    let plan = capp::plan::plan(&fitted(), None, &Default::default()).unwrap();
    let mut resolved = plan.clone();
    capp::resolve(&mut resolved, &tools(&[reamer("H7", 7.8)])).unwrap();
    let pilot = |p: &Value| ops(p, "holes").into_iter().find(|o| list(&o["features"]).contains(&json!("holes:9"))).unwrap()["diameter"].clone();
    assert_eq!(pilot(&resolved), 7.8);
    capp::resolve(&mut resolved, &tools(&[])).unwrap();
    assert_eq!(pilot(&resolved), 8.);
}

#[test]
fn a_pattern_fit_names_only_the_holes_not_reamed() {
    let mut analysis = fixture("plate.analysis.json");
    analysis["table"] = json!({"rows": []});
    // One member of the pattern is threaded, so it is not reamed.
    analysis["resume"] = json!({"answers": {"hole.function:hole_patterns.grid:6.7.8.10.11.13": "fit:H7", "hole.function:holes:6": "tapped:M8"}});
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    let warned = fit_warnings(&plan);
    assert_eq!(warned.len(), 1, "{warned:?}");
    assert_eq!(warned[0]["features"], json!(["holes:6"]));
    assert!(warned[0]["says"].as_str().unwrap().contains("(1 hole blind or threaded, so not reamed: holes:6)"), "{}", warned[0]["says"]);
}

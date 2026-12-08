//! #190: the main machining direction follows the part's holes, not the file's axes.
use crate::common;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn fixture(path: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}
fn part(name: &str) -> (Value, Value) {
    (
        fixture(&format!("tests/fixtures/synthetic/orientation/{name}.analysis.json")),
        fixture(&format!("tests/fixtures/synthetic/orientation/{name}.mesh.json")),
    )
}
fn tools(with_machines: bool) -> Value {
    let mut tools = fixture("tests/fixtures/placeholder-tools.json");
    if !with_machines {
        tools.as_object_mut().unwrap().remove("machines");
    }
    tools
}
fn run(name: &str, with_machines: bool) -> Value {
    let (analysis, mesh) = part(name);
    let out = common::process_cached(&analysis, &mesh, &tools(with_machines)).unwrap();
    assert!(out["error"].is_null(), "{name}: {}", out["error"]);
    out
}
/// Each setup's operation kinds, sorted, then the setups by their number of operations: what the
/// plan cuts, whatever the setups are called.
fn shape(out: &Value) -> Vec<Vec<String>> {
    let mut setups: Vec<Vec<String>> = out["plan"]["setups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let mut kinds: Vec<String> = s["operations"].as_array().unwrap().iter().map(|o| o["kind"].as_str().unwrap().to_string()).collect();
            kinds.sort();
            kinds
        })
        .collect();
    setups.sort();
    setups
}
fn direction_decisions(out: &Value) -> Vec<Value> {
    out["plan"]["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().unwrap().starts_with("setup.direction@")).cloned().collect()
}

/// The plate lying flat and the same plate on its edge are one job.
#[test]
fn a_plate_on_its_edge_plans_like_the_plate_lying_flat() {
    let flat = run("plate-flat", false);
    let edge = run("plate-on-edge", false);
    assert_eq!(shape(&edge), shape(&flat));
    assert_eq!(edge["plan"]["setups"].as_array().unwrap().len(), 1, "{}", edge["plan"]["setups"]);
}

/// The top is what plans have always used, so choosing it is no decision to state; choosing another
/// direction is, with the count that decided it.
#[test]
fn only_a_direction_other_than_the_top_is_stated() {
    assert!(direction_decisions(&run("plate-flat", false)).is_empty());
    let edge = direction_decisions(&run("plate-on-edge", false));
    assert_eq!(edge.len(), 1, "{edge:?}");
    assert_eq!(edge[0]["outcome"], "chosen");
    assert_ne!(edge[0]["chosen"]["direction"], "top");
    assert!(edge[0]["says"].as_str().unwrap().contains("the most holes can be cut from it"), "{}", edge[0]["says"]);
}

/// Flip-and-face works from whichever direction is the main one (#192): the same plate in any of
/// five orientations gets the same two setups, the same operations and the same stock size and
/// grip, whatever the setups are called. (A plate turned about its own thickness has its length
/// and width swapped in setup coordinates, so the sizes are compared sorted.)
#[test]
fn flip_and_face_plans_the_same_from_any_main_direction() {
    // The setups each plate is cut from, and the model axis its main direction runs along.
    let expected = [("plate-flat", "top", "bottom", 2), ("plate-on-edge", "front", "back", 1), ("plate-on-end", "left", "right", 0), ("plate-upside-down", "top", "bottom", 2), ("plate-turned", "top", "bottom", 2)];
    let names = expected.map(|e| e.0);
    let reference = run(names[0], true);
    let boxes = |out: &Value| -> Vec<Vec<f64>> {
        out["plan"]["setups"].as_array().unwrap().iter().map(|s| {
            let mut size: Vec<f64> = (0..3).map(|i| (s["stock"]["max"][i].as_f64().unwrap() - s["stock"]["min"][i].as_f64().unwrap() + 0.5).floor()).collect();
            size.sort_by(f64::total_cmp);
            size
        }).collect()
    };
    for name in names {
        let out = run(name, true);
        let ids: Vec<_> = out["plan"]["setups"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(ids.len(), 2, "{name}: {ids:?}");
        let (_, main, opposite, normal) = expected.iter().find(|e| e.0 == name).unwrap();
        assert_eq!(ids, [*main, *opposite], "{name}");
        let seat = &out["plan"]["setups"][1]["flip_seating"];
        assert_eq!(seat["direction"], *main, "{name}");
        for contact in seat["contacts"].as_array().unwrap() {
            // The faces gripped are named in the model's axes, never the main direction's own.
            let face = contact["face_model"].as_str().unwrap();
            assert!(!face.starts_with(&format!("part.{}.", ["x", "y", "z"][*normal])), "{name}: {face}");
        }
        assert_eq!(out["plan"]["workholding"]["chosen"], "vise_flip_face", "{name}: {}", out["plan"]["workholding"]);
        assert_eq!(shape(&out), shape(&reference), "{name}");
        assert_eq!(boxes(&out), boxes(&reference), "{name}");
        let bottom = &out["plan"]["setups"][1];
        assert!(bottom["flip_seating"].is_object(), "{name}");
        assert_eq!(bottom["flip_seating"]["residual_margin_mm"], reference["plan"]["setups"][1]["flip_seating"]["residual_margin_mm"], "{name}");
        assert_eq!(bottom["flip_seating"]["grip_height_mm"], reference["plan"]["setups"][1]["flip_seating"]["grip_height_mm"], "{name}");
        assert!(out["programs"].as_array().unwrap().len() >= 2, "{name}");
    }
}

/// A deeper seat can be retried from a main direction other than the top: the retry keeps the
/// direction and chooses another seat.
#[test]
fn reseating_keeps_the_main_direction() {
    for name in ["plate-on-edge", "plate-on-end"] {
        let (analysis, mesh) = part(name);
        let mut library = tools(true);
        library["overrides"]["workholding_option"] = serde_json::json!("vise_flip_face");
        let mut plan = capp::flip::build(&analysis, &mesh, &library).unwrap();
        let first = plan.setups.iter().find(|s| s.flip_seating.is_some()).unwrap().flip_seating.clone().unwrap();
        assert_ne!(first["direction"], "top", "{name}");
        if capp::flip::retry_seating(&mut plan, &mesh, &library, &[first.clone()]).unwrap() {
            let next = plan.setups.iter().find(|s| s.flip_seating.is_some()).unwrap().flip_seating.clone().unwrap();
            assert_eq!(next["direction"], first["direction"], "{name}");
            assert!(next["grip_height_mm"] != first["grip_height_mm"] || next["seat_z_model"] != first["seat_z_model"], "{name}: the retry chose the rejected seat again");
        }
    }
}

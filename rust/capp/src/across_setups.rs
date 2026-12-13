//! A position tolerance whose feature and datums are cut in different setups relies on the re-zero
//! between them (`setup.tolerance_across_setups`, #184). Each tolerance the plan recorded
//! (`plan/requirements.rs positions_across_setups`) is checked each time the plan is finished:
//! which setups cut its faces and its datums' faces, and, where that is more than one, whether the
//! re-zero the shop states for the machine (`setup_repeatability_mm`, the radial offset a re-zero
//! can add) is within what the tolerance allows. A split is warned of; the plan is not changed,
//! but among workholding candidates the one with fewer splits at risk is preferred (`candidates.rs`).
use crate::model::{Cut, Plan};
use crate::plan::display_position as dp;
use crate::trace::Trace;
use serde_json::{Value, json};

const RULE: &str = "setup.tolerance_across_setups";

pub(crate) fn check(plan: &Plan, library: &Value, trace: &mut Trace) {
    let repeat = crate::machines::mill(library).and_then(|m| m["setup_repeatability_mm"].as_f64()).filter(|r| *r > 0.);
    let cited = crate::trace::cite(RULE);
    for n in 0..trace.decisions.len() {
        let d = &trace.decisions[n];
        if d["rule"] != cited.as_str() || d["outcome"] != "planned" { continue }
        let Some(tolerance) = d.get("tolerance").cloned() else { continue };
        // Finishing again checks afresh: the earlier result is replaced, and its warning with it.
        let earlier = d["superseded_by"].as_str().and_then(|id| trace.decisions.iter().position(|x| x["id"] == id));
        let (features, requirements) = (d["features"].clone(), d["requirements"].clone());
        let (outcome, says, setups) = verdict(plan, &tolerance, repeat);
        let detail = json!({"features": features, "requirements": requirements, "setups": setups});
        let id = if outcome == "warning" { trace.warn(RULE, "part", says, detail) } else { trace.decide(RULE, "part", outcome, &says, detail) };
        if let Some(e) = earlier {
            if trace.decisions[e]["outcome"] == "warning" {
                let old = trace.decisions[e]["says"].as_str().unwrap_or_default().to_string();
                if let Some(w) = trace.warnings.iter().position(|w| *w == old) { trace.warnings.remove(w); }
            }
            trace.decisions[e]["superseded_by"] = json!(id);
        }
        trace.decisions[n]["superseded_by"] = json!(id);
    }
}

/// The outcome, its words and the setups involved, in the order they are cut.
fn verdict(plan: &Plan, tolerance: &Value, repeat: Option<f64>) -> (&'static str, String, Vec<String>) {
    let base = tolerance["base"].as_str().unwrap_or_default();
    let value = tolerance["value"].as_f64().unwrap_or_default();
    let on: Vec<&Value> = tolerance["on"].as_array().into_iter().flatten().collect();
    // The tolerance's own faces with the setups that cut them, then its datums' faces by name.
    let mut own: Vec<(&Value, Vec<String>)> = vec![];
    let mut datums: Vec<(String, Vec<String>)> = vec![];
    let mut unfound: Vec<String> = vec![];
    for face in &on {
        match setups_cutting(plan, face) {
            Ok(s) => own.push((face, s)),
            Err(why) => unfound.push(format!("{}: {why}, so it is not checked", what(&[face]))),
        }
    }
    for datum in tolerance["datums"].as_array().into_iter().flatten() {
        let letter = datum["letter"].as_str().unwrap_or("?");
        let faces: Vec<&Value> = datum["faces"].as_array().into_iter().flatten().collect();
        if faces.is_empty() { unfound.push(format!("datum {letter} names no face, so it is not checked")); }
        for face in faces {
            let name = format!("datum {letter} (face {})", face["face"]);
            match setups_cutting(plan, face) {
                Ok(s) => datums.push((name, s)),
                Err(why) => unfound.push(format!("{name}: {why}, so it is not checked")),
            }
        }
    }
    let mut setups: Vec<String> = own.iter().flat_map(|(_, s)| s.clone()).chain(datums.iter().flat_map(|(_, s)| s.clone())).collect();
    setups.sort_by_key(|s| plan.setups.iter().position(|x| &x.id == s));
    setups.dedup();
    let note = if unfound.is_empty() { String::new() } else { format!("; {}", unfound.join("; ")) };
    let on_what = what(&on);
    // What each setup cuts: the tolerance's own faces as `it` when they are all there.
    let in_setup = |s: &String| -> Vec<String> {
        let mine: Vec<&Value> = own.iter().filter(|(_, ss)| ss.contains(s)).map(|(f, _)| *f).collect();
        let own_name = match mine.len() { 0 => None, k if k == on.len() => Some(short(&on)), _ => Some(what(&mine)) };
        own_name.into_iter().chain(datums.iter().filter(|(_, ss)| ss.contains(s)).map(|(n, _)| n.clone())).collect()
    };
    let (outcome, says) = match setups.as_slice() {
        [] => ("warning", format!("{base} on {on_what}: no pass that cuts it or its datums was found{note}")),
        [one] => {
            let names = in_setup(one);
            let verb = if names.len() == 1 && !names[0].ends_with('s') { "is" } else { "are" };
            ("checked", format!("{base} on {on_what}: {} {verb} cut in the {one} setup{note}", crate::plan::listed(&names)))
        }
        many => {
            let allowed = value / 2.;
            let where_cut: Vec<String> = setups.iter().map(|s| format!("{} in the {s} setup", crate::plan::listed(&in_setup(s)))).collect();
            let count = match many.len() { 2 => "two".to_string(), 3 => "three".into(), 4 => "four".into(), n => n.to_string() };
            let split = format!("{base} on {on_what}: {}, so it relies on the re-zero between the {count} setups", where_cut.join(", "));
            match repeat {
                None => ("warning", format!("{split}; the machine states no setup_repeatability_mm, so whether a re-zero keeps it within the {} mm off true position it allows is not checked{note}", dp(allowed))),
                Some(r) if r > allowed + 1e-9 => ("warning", format!("{split}; a re-zero can move it {} mm, more than the {} mm off true position it allows: cut them in one setup, or check the position after{note}", dp(r), dp(allowed))),
                Some(r) => ("checked", format!("{split}; a re-zero can move it {} mm, within the {} mm off true position it allows{note}", dp(r), dp(allowed))),
            }
        }
    };
    (outcome, says, setups)
}

/// The setups whose tooled passes cut a face, in order: its features' operations (spot drilling
/// and edge chamfers aside), the roughing that covers a feature with no operation of its own, and
/// for a plane the pass that faces it, finishes it as a flat or finishes it with an outside wall.
/// Why none, when none is found.
fn setups_cutting(plan: &Plan, face: &Value) -> Result<Vec<String>, &'static str> {
    let ids: Vec<&str> = face["features"].as_array().into_iter().flatten().filter_map(|f| f["id"].as_str()).collect();
    let tooled = |o: &&crate::model::Operation| o.tool.clone().flatten().is_some();
    let roughed = ids.iter().any(|id| plan.covered_by_roughing.iter().any(|c| c == id));
    let mut found: Vec<String> = plan.setups.iter().filter(|s| s.operations.iter().filter(tooled).any(|o| {
        (roughed && matches!(o.cut, Cut::Roughing(_)))
            || (!matches!(o.cut, Cut::SpotDrill(_) | Cut::EdgeChamfer(_)) && o.cut.features().is_some_and(|fs| fs.iter().any(|f| ids.contains(&f.as_str()))))
    })).map(|s| s.id.clone()).collect();
    let v = |key: &str| -> Option<[f64; 3]> { let a = face[key].as_array()?; Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?]) };
    let plane = v("normal").zip(v("point"));
    if let Some((normal, point)) = plane {
        found.extend(crate::settle::plane_cuts(plan, face["face"].as_u64().unwrap_or_default(), normal, point).into_iter().map(|(s, _, _)| s));
    }
    found.sort_by_key(|s| plan.setups.iter().position(|x| &x.id == s));
    found.dedup();
    match (found.is_empty(), ids.is_empty() && plane.is_none()) {
        (false, _) => Ok(found),
        (true, false) => Err("no pass that cuts it was found"),
        (true, true) => Err("it is neither a feature's nor a plane, so what cuts it is not worked out"),
    }
}

/// Faces by what contains them: `the ⌀4.2 hole (face 9)`, `the 4 ⌀4.4 holes (faces 16, 29, 35
/// and 45)`, `the pocket (faces 6 and 8)`, `face 3`; each feature counted once.
fn what(faces: &[&Value]) -> String {
    // Each face's feature (the one operations name first), in order, with its faces.
    let mut groups: Vec<(Option<&Value>, Vec<String>)> = vec![];
    for face in faces {
        let feature = face["features"].get(0);
        let n = face["face"].to_string();
        match groups.iter_mut().find(|(f, _)| f.is_some() && *f == feature) {
            Some((_, ns)) => ns.push(n),
            None => groups.push((feature, vec![n])),
        }
    }
    let faces_word = |ns: &[String]| format!("face{} {}", if ns.len() == 1 { "" } else { "s" }, crate::plan::listed(ns));
    if groups.len() > 1 && groups.iter().all(|(f, _)| f.is_some_and(|f| f["family"] == "holes")) {
        let d = groups[0].0.unwrap()["diameter"].as_f64();
        let same = groups.iter().all(|(f, _)| f.unwrap()["diameter"].as_f64() == d);
        let size = d.filter(|_| same).map_or(String::new(), |d| format!("⌀{} ", dp(d)));
        let all: Vec<String> = groups.iter().flat_map(|(_, ns)| ns.clone()).collect();
        return format!("the {} {size}holes ({})", groups.len(), faces_word(&all));
    }
    let named: Vec<String> = groups.iter().map(|(f, ns)| match f {
        Some(f) if f["family"] == "holes" => match f["diameter"].as_f64() {
            Some(d) => format!("the ⌀{} hole ({})", dp(d), faces_word(ns)),
            None => format!("the hole ({})", faces_word(ns)),
        },
        Some(f) => format!("the {} ({})", f["family"].as_str().unwrap_or("feature").trim_end_matches('s').replace('_', " "), faces_word(ns)),
        None => faces_word(ns),
    }).collect();
    crate::plan::listed(&named)
}

/// All of a tolerance's faces, named shortly once the sentence has said what they are: `the
/// hole`, `the holes`, `the pocket`, or `it`.
fn short(faces: &[&Value]) -> String {
    let mut ids: Vec<&str> = faces.iter().filter_map(|f| f["features"][0]["id"].as_str()).collect();
    ids.dedup();
    let families: Vec<&str> = faces.iter().filter_map(|f| f["features"][0]["family"].as_str()).collect();
    match (ids.len(), families.first()) {
        (_, Some(&family)) if families.len() == faces.len() && families.iter().all(|f| *f == family) => {
            let noun = family.trim_end_matches('s').replace('_', " ");
            if ids.len() == 1 { format!("the {noun}") } else { format!("the {noun}s") }
        }
        _ => "it".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)).unwrap()).unwrap()
    }

    #[test]
    fn a_plane_cut_in_two_setups_counts_in_both() {
        // The plate, finished, with its top setup cut again as a second setup: its top face
        // (datum A, face 2) is faced in both.
        let mut plan = crate::plan::plan(&fixture("tests/fixtures/plate.analysis.json"), Some(&fixture("tests/fixtures/plate.mesh.json")), &Default::default()).unwrap();
        crate::settle::finish(&mut plan, &fixture("examples/tools.example.json"), &[]).unwrap();
        let mut typed: Plan = serde::Deserialize::deserialize(&plan).unwrap();
        let mut again = typed.setups[0].clone();
        again.id = "again".into();
        typed.setups.push(again);
        let face = json!({"face": 2, "features": [], "normal": [0, 0, 1], "point": [0, 0, 5]});
        assert_eq!(setups_cutting(&typed, &face), Ok(vec!["top".to_string(), "again".to_string()]));
        let tolerance = json!({"base": "position ⌀0.05 to A", "value": 0.05, "datums": [{"letter": "A", "faces": [face]}],
            "on": [{"face": 9, "features": [{"id": "holes:9", "family": "holes", "diameter": 8.0}]}]});
        let (outcome, says, setups) = verdict(&typed, &tolerance, None);
        assert_eq!((outcome, setups), ("warning", vec!["top".to_string(), "again".to_string()]));
        assert!(says.starts_with("position ⌀0.05 to A on the ⌀8 hole (face 9): the hole and datum A (face 2) in the top setup, the hole and datum A (face 2) in the again setup, so it relies on the re-zero between the two setups"), "{says}");
    }
}

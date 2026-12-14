//! One boundary for externally supplied choices, their provenance and their disposition.
use crate::model::Plan;
use crate::trace::Trace;
use serde_json::{Value, json};

pub fn load(plan: &mut Value, resources: &Value) -> Result<(), String> {
    plan["supplied_decisions"] = json!(merge(plan.get("supplied_decisions"), resources)?);
    Ok(())
}

/// [`load`] on the typed plan.
pub(crate) fn load_with(plan: &mut Plan, resources: &Value) -> Result<(), String> {
    let stored = plan.supplied_decisions.clone().map(Value::Array);
    plan.supplied_decisions = Some(merge(stored.as_ref(), resources)?);
    Ok(())
}

/// The plan's stored supplied decisions (`stored`), then the resources' legacy clamping overrides,
/// then the resources' own, checked and merged: the last for a rule, subject and operation wins.
fn merge(stored: Option<&Value>, resources: &Value) -> Result<Vec<Value>, String> {
    let mut entries = vec![];
    let legacy = &resources["overrides"]["clamping"];
    if !legacy.is_null() {
        for (subject, choice) in legacy.as_object().ok_or("overrides.clamping must be an object keyed by setup ID")? {
            entries.push(json!({"rule":"machine.clamping", "subject":subject, "choice":choice, "source":"user", "reason":"from deprecated resources.overrides.clamping"}));
        }
    }
    let mut merged: Vec<Value> = vec![];
    // Stored entries first, legacy next, explicit resources last: last writer wins.
    for list in [stored, Some(&Value::Array(entries)), resources.get("decisions")].into_iter().flatten() {
        for entry in list.as_array().ok_or("supplied decisions must be an array")? {
            let mut entry = entry.clone();
            let obj = entry.as_object_mut().ok_or("a supplied decision must be an object")?;
            for field in ["rule", "subject", "source", "reason"] {
                if !obj.get(field).is_some_and(Value::is_string) { return Err(format!("supplied decision needs string {field}")); }
            }
            if !obj.contains_key("choice") { return Err("supplied decision needs choice".into()); }
            if obj.get("operation").is_some_and(|v| !v.is_string()) { return Err("supplied operation must be a string".into()); }
            let rule = obj["rule"].as_str().unwrap().split('@').next().unwrap().to_owned();
            if !crate::trace::rules().contains_key(&rule) { return Err(format!("unknown supplied rule {rule}")); }
            let source = obj["source"].as_str().unwrap();
            if !matches!(source, "user" | "agent") && !source.strip_prefix("agent:").is_some_and(|name| !name.trim().is_empty()) { return Err(format!("bad supplied source {source}")); }
            obj.insert("rule".into(), json!(rule));
            for field in ["accepted", "refusal_reason", "decision"] { obj.remove(field); }
            merged.retain(|old| !(old["rule"] == entry["rule"] && old["subject"] == entry["subject"] && old["operation"] == entry["operation"]));
            merged.push(entry);
        }
    }
    Ok(merged)
}

impl Trace {
    pub(crate) fn supplied_for(&self, rule: &str, subject: &str, operation: Option<&str>) -> Option<usize> {
        self.supplied.iter().position(|s| s.get("accepted").is_none() && s["rule"] == rule && s["subject"] == subject && (s.get("operation").is_none() || s["operation"].as_str() == operation))
    }
    pub(crate) fn accept(&mut self, n: usize, decision: &str) {
        let s = &mut self.supplied[n];
        s["accepted"] = json!(true);
        s["decision"] = json!(decision);
        if let Some(d) = self.decisions.iter_mut().find(|d| d["id"] == decision) {
            d["source"] = s["source"].clone();
            d["reason"] = s["reason"].clone();
        }
    }
    pub(crate) fn refuse(&mut self, n: usize, reason: &str) {
        let s = &self.supplied[n];
        let subject = s["subject"].as_str().unwrap().to_owned();
        let text = format!("supplied {} for {subject} refused: {reason}; the rule's own choice is used", s["rule"].as_str().unwrap());
        let id = self.warn("requirement.supplied_refused", &subject, text, json!({}));
        self.supplied[n]["accepted"] = json!(false);
        self.supplied[n]["refusal_reason"] = json!(reason);
        self.supplied[n]["decision"] = json!(id);
    }
    /// Refused, where a decision already warns why: it is recorded against that one.
    pub(crate) fn refuse_as(&mut self, n: usize, reason: &str, decision: &str) {
        self.supplied[n]["accepted"] = json!(false);
        self.supplied[n]["refusal_reason"] = json!(reason);
        self.supplied[n]["decision"] = json!(decision);
    }
    pub(crate) fn refuse_unused(&mut self) {
        for n in 0..self.supplied.len() {
            if self.supplied[n].get("accepted").is_none() {
                let rule = self.supplied[n]["rule"].as_str().unwrap();
                let unavailable = self.decisions.iter().rev().find(|d| d["subject"] == self.supplied[n]["subject"] && d["stage"] == "feasibility");
                let reason = if supported(rule) && let Some(d) = unavailable {
                    format!("operation unavailable: {}", d["says"].as_str().unwrap_or("failed feasibility checks"))
                } else if rule == "machine.clamping" || supported(rule) {
                    "subject or operation matches no decision".into()
                } else {
                    "rule is not suppliable this round (clearing uses roughing_tool/facing_tool; spot drills are not suppliable)".into()
                };
                self.refuse(n, &reason);
            }
        }
    }
}
/// The stock the user states: the last supplied `setup.standard_sizes` decision on `part` whose
/// choice is `{"size_mm": [a, b, c]}`, three sizes in mm, in any order.
pub fn stated_stock(resources: &Value) -> Option<[f64; 3]> {
    resources["decisions"].as_array()?.iter().rev()
        .find(|d| d["rule"].as_str().is_some_and(|r| r.split('@').next() == Some("setup.standard_sizes")) && d["subject"] == "part" && d.get("operation").is_none_or(Value::is_null))
        .and_then(|d| stock_sizes(&d["choice"]))
}

/// The layout of copies the user states: a supplied `setup.layout` decision on `part`.
pub fn layout(resources: &Value) -> Option<crate::plan::Layout> {
    resources["decisions"].as_array()?.iter().rev()
        .find(|d| d["rule"].as_str().is_some_and(|r| r.split('@').next() == Some("setup.layout")) && d["subject"] == "part" && d.get("operation").is_none_or(Value::is_null))
        .and_then(|d| layout_of(&d["choice"]))
}

/// `{"copies": [rows, columns], "gap_mm": g}`: at least two copies, at most 100, and a gap of
/// zero or more.
pub(crate) fn layout_of(choice: &Value) -> Option<crate::plan::Layout> {
    let copies = choice["copies"].as_array().filter(|a| a.len() == 2)?;
    let count = |v: &Value| v.as_u64().filter(|n| (1..=100).contains(n)).map(|n| n as u32);
    let (rows, columns) = (count(&copies[0])?, count(&copies[1])?);
    let gap_mm = choice["gap_mm"].as_f64().filter(|g| g.is_finite() && *g >= 0.)?;
    (rows * columns >= 2 && rows * columns <= 100).then_some(crate::plan::Layout { rows, columns, gap_mm, apart: false })
}

/// The directions the user states the part is machined from (a supplied `setup.direction` on
/// `part`): the main one, which the part is roughed from, and those it is not entered from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Direction {
    pub main: Option<String>,
    pub not_machined: Vec<String>,
}

const DIRECTIONS: [&str; 6] = ["top", "bottom", "front", "back", "left", "right"];

/// The last supplied `setup.direction` on `part`, if its choice is one.
pub fn direction(resources: &Value) -> Option<Direction> {
    resources["decisions"].as_array()?.iter().rev()
        .find(|d| d["rule"].as_str().is_some_and(|r| r.split('@').next() == Some("setup.direction")) && d["subject"] == "part" && d.get("operation").is_none_or(Value::is_null))
        .and_then(|d| direction_of(&d["choice"]))
}

/// `{"main": "front", "not_machined": ["left", "right"]}`, either key or both: directions among
/// top, bottom, front, back, left and right, the main one not among those not machined, and not
/// all six left out.
pub(crate) fn direction_of(choice: &Value) -> Option<Direction> {
    let object = choice.as_object()?;
    if object.keys().any(|k| k != "main" && k != "not_machined") { return None }
    let main = match object.get("main") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().filter(|d| DIRECTIONS.contains(d))?.to_string()),
    };
    let mut not_machined: Vec<String> = vec![];
    for v in object.get("not_machined").and_then(Value::as_array).map_or(&[][..], Vec::as_slice) {
        let d = v.as_str().filter(|d| DIRECTIONS.contains(d))?;
        if !not_machined.iter().any(|n| n == d) { not_machined.push(d.to_string()); }
    }
    if object.get("not_machined").is_some_and(|v| !v.is_array() && !v.is_null()) { return None }
    if main.is_none() && not_machined.is_empty() { return None }
    if main.as_ref().is_some_and(|m| not_machined.contains(m)) || not_machined.len() == DIRECTIONS.len() { return None }
    Some(Direction { main, not_machined })
}

/// `{"size_mm": [a, b, c]}` as three positive sizes.
pub(crate) fn stock_sizes(choice: &Value) -> Option<[f64; 3]> {
    let a = choice["size_mm"].as_array().filter(|a| a.len() == 3)?;
    let mut out = [0.; 3];
    for (i, v) in a.iter().enumerate() {
        out[i] = v.as_f64().filter(|x| x.is_finite() && *x > 0.)?;
    }
    Some(out)
}

pub fn supported(rule: &str) -> bool {
    matches!(rule, "tool.hole.drill_or_bore" | "tool.counterbore.bore_mill" | "tool.slot.bore_mill" | "tool.notch.pocket_mill" | "tool.thread_mill" | "tool.thread.tap_or_mill" | "tool.v_channel.v_bit" | "tool.edge_chamfer.chamfer_mill" | "tool.ream" | "requirement.material.group" | "setup.standard_sizes" | "setup.layout" | "setup.direction")
}

//! The requirements the file states, as a map from question id to answer.
//!
//! Until specify-pmi 0.3 an analysis carried the answers given in Specify (`resume.answers`). The
//! written STEP file is now the only copy of them (specify-pmi's ADR P11), and an analysis lists
//! what the file states as `existing` PMI and as `table` rows, one per question. This rebuilds the
//! map the planner's rules read from those rows, so a rule does not care which a file came from.
//!
//! An answer in `resume.answers` is kept as it is, and a table row only adds the questions it
//! answers that `resume.answers` does not.

use serde_json::{Map, Value, json};

/// The `existing` item with this characteristic number.
fn item<'a>(analysis: &'a Value, number: &str) -> Option<&'a Value> {
    let number: u64 = number.trim_start_matches('#').parse().ok()?;
    analysis["existing"].as_array()?.iter().find(|e| e["number"].as_u64() == Some(number))
}

/// A tolerance's size as text, as a person would have typed it ("0.05", not "0.05000000000000001").
fn size(value: &Value) -> Option<String> {
    let v = value.as_f64()?;
    Some(format!("{}", (v * 1e6).round() / 1e6))
}

/// What a `hole.function:*` row says: a thread, a fit or a plain size.
fn function(analysis: &Value, row: &Value, out: &mut Map<String, Value>) -> Option<String> {
    let id = row["id"].as_str()?;
    let target = id.strip_prefix("hole.function:")?;
    let parts: Vec<&Value> = row["requirements"].as_array()?.iter().filter_map(|r| item(analysis, r["number"].as_str()?)).collect();
    if let Some(thread) = parts.iter().find(|p| p["type"] == "internal thread") {
        if let Some(depth) = size(&thread["full_thread"]) {
            out.entry(format!("hole.full_thread:{target}")).or_insert(json!(depth));
        }
        return Some(format!("tapped:{}", thread["designation"].as_str().or(thread["spec"].as_str())?));
    }
    let diameter = parts.iter().find(|p| p["type"] == "Size_Diameter")?;
    Some(match diameter["fit"].as_str() {
        // Specify offers H11 as the clearance fit: a bolt passes through.
        Some("H11") => "clearance:H11".into(),
        Some(fit) => format!("fit:{fit}"),
        None => "general".into(),
    })
}

/// The answers, as the planner's rules read them.
pub(super) fn answers(analysis: &Value) -> Value {
    let mut out: Map<String, Value> = analysis["resume"]["answers"].as_object().cloned().unwrap_or_default();
    for row in analysis["table"]["rows"].as_array().into_iter().flatten() {
        let (Some(id), Some(kind)) = (row["id"].as_str(), row["kind"].as_str()) else { continue };
        if out.contains_key(id) || row["state"] == "decided_none" && row["value"].is_null() {
            continue;
        }
        let existing = |ty: &str| -> Option<&Value> {
            row["requirements"].as_array()?.iter().find_map(|r| item(analysis, r["number"].as_str()?).filter(|e| e["type"] == ty))
        };
        let value = match kind {
            k if k.starts_with("part.") => row["value"].clone(),
            k if k.starts_with("datum.") && k.matches('.').count() == 1 => json!(row["faces"]),
            k if k.starts_with("datum.") && k.ends_with(".flatness") => existing("Flatness").and_then(|e| size(&e["value"])).map_or(Value::Null, Value::from),
            k if k.starts_with("datum.") && k.ends_with(".control") => row["requirements"].as_array().into_iter().flatten()
                .filter_map(|r| item(analysis, r["number"].as_str()?))
                .find(|e| e["kind"] == "geometric_tolerance").and_then(|e| size(&e["value"])).map_or(Value::Null, Value::from),
            "hole.position" => existing("Position").and_then(|e| size(&e["value"])).map_or(Value::Null, Value::from),
            "hole.function" => function(analysis, row, &mut out).map_or(Value::Null, Value::from),
            "diameter.fit" => existing("Size_Diameter").and_then(|e| e["fit"].as_str().map(|f| format!("fit:{f}"))).map_or(Value::Null, Value::from),
            "diameter.runout" => existing("CircularRunout").and_then(|e| size(&e["value"])).map_or(Value::Null, Value::from),
            _ => Value::Null,
        };
        if !value.is_null() {
            out.insert(id.to_string(), value);
        }
    }
    Value::Object(out)
}

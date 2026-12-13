//! Computer-aided process planning (CAPP): specify-pmi's analysis and mesh, with a shop's
//! resources, in; a process plan out. JSON in, JSON out, no I/O. See `docs/capp-plan.md`.
//!
//! [`plan::plan`] decides what to cut in which setup; [`settle::finish`] takes out what these
//! resources cannot cut, and what an execution engine refused, and names each operation's tool.
pub mod machines;
pub mod candidates;
pub mod flip;
pub mod kind;
pub mod model;
mod workholding;
mod clamping_history;
mod across_setups;
mod layout;
mod finish;
pub mod grip_force;
mod needed;
mod spots;
pub mod plan;
pub mod reference;
pub mod resources;
pub mod rules;
pub mod settle;
pub mod trace;

pub use settle::{exclude, excludable, finish, finish_plan, resolve, settle};

mod supplied;

pub mod zero;

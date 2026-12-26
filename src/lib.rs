//! A Warcraft III map script taken apart and run.
//!
//! [`tree`]: its functions (what each calls, references, reads and sets,
//! who calls it) and each one's tree with its own names taken out, hashed,
//! so two scripts' functions are matched by what they do. [`host`]: its
//! `config` and `main` run on jass-vm with a host that has no game, then
//! some of the game's time: a virtual map, each object the game would make
//! named by the global holding it or the call that made it, with every
//! call made on it, the calls on nothing, the globals' values. [`compare`]:
//! two scripts' virtual maps compared, whatever their order and names.
//! [`record`]: the same state of a script another host runs (the game,
//! in wc3-run), told each native's call.

pub mod compare;
pub mod host;
pub mod record;
pub mod tree;

pub use compare::{Comparison, Families, Instances, compare, families, machinery, machinery_object, renames};
pub use host::{Game, Said, Seat, Spell, State, state_with};
pub use record::Recorder;
pub use tree::{Function, Options, functions, functions_as, line_diff, program_functions};

#[cfg(test)]
mod tests;

/// How a program of jass-vm (`war3map.jvm`) begins.
pub const PROGRAM: &[u8] = jass_vm::format::MAGIC;

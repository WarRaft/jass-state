//! The state of a script run by another host (the game: wc3-run), told
//! each native's call: the same [`State`] as [`crate::state_with`]'s, its
//! objects the game's handles.
//!
//! A host with the game does what a native does; the recorder keeps what
//! was asked of it, as the virtual host keeps it ([`crate::host`]): an
//! object per handle a native gave, named by the global holding it, else
//! by the call that made it; a call on its first object, else on nothing.
//! What it can't know is the game's own doing: who a group's enumerations
//! put in it (only `GroupAddUnit`, `GroupRemoveUnit`, `GroupClear` and
//! the force's are kept).
//!
//! The game's `Convert*(n)` gives `n` itself as the handle (an attack type
//! 5 and an alliance type 5 are one number): a value of a type a
//! `Convert*` native gives (`race`, `attacktype`, `playercolor` ...) is
//! that native's object of its number, by the types the scripts' texts
//! declare (the natives' parameters and results, the globals).

use std::collections::HashMap;

use jass_rs::ast::TopLevel;

use jass_vm::vm::{Ty, Value, Vm};

use crate::host::{Arg, Call, Object, State, Virtual, arg_or_id, bookkeeping, reads, state_of};

/// What natives were asked by a script the game runs.
#[derive(Default)]
pub struct Recorder {
    objects: Vec<Object>,
    /// A game's handle: its object (1 the first).
    of: HashMap<u32, u32>,
    /// A `Convert*` type's number: its object.
    numbered: HashMap<(String, i32), u32>,
    /// Numbers `GetHandleId` gave: their objects.
    ids: HashMap<i32, u32>,
    world: Vec<Call>,
    /// Natives' parameters' and results' types, globals' types, and the
    /// `Convert*` native of a type, from the texts.
    natives: HashMap<String, (Vec<String>, Option<String>)>,
    globals: HashMap<String, String>,
    convert: HashMap<String, String>,
    /// A type's parent (`fgamestate` → `gamestate`).
    parent: HashMap<String, String>,
    pub problems: Vec<String>,
}

impl Recorder {
    /// A recorder for the program of `texts` (`common.j`, `Blizzard.j`,
    /// the map's `war3map.j`): their types.
    pub fn new(texts: &[&[u8]]) -> Recorder {
        let mut r = Recorder::default();
        for t in texts {
            let text = String::from_utf8_lossy(t);
            let Ok(p) = jass_rs::parse_with(&text, jass_rs::lexer::Dialect::Strict) else { continue };
            for item in &p.items {
                match item {
                    TopLevel::Native(f) => {
                        if let (true, Some(ty)) = (f.name.starts_with("Convert"), &f.returns) {
                            r.convert.insert(ty.clone(), f.name.clone());
                        }
                        r.natives.insert(f.name.clone(), (f.params.iter().map(|p| p.type_name.clone()).collect(), f.returns.clone()));
                    }
                    TopLevel::TypeDef { name, extends, .. } => {
                        r.parent.insert(name.clone(), extends.clone());
                    }
                    TopLevel::Globals(l) => {
                        for g in l {
                            r.globals.insert(g.name.clone(), g.type_name.clone());
                        }
                    }
                    TopLevel::Global(g) => {
                        r.globals.insert(g.name.clone(), g.type_name.clone());
                    }
                    _ => {}
                }
            }
        }
        r
    }

    /// Whether `ty` is `of` or a child of it.
    fn is_a(&self, ty: &str, of: &str) -> bool {
        let mut t = ty;
        for _ in 0..32 {
            if t == of {
                return true;
            }
            match self.parent.get(t) {
                Some(p) => t = p,
                None => return false,
            }
        }
        false
    }

    /// A number of type `ty` that has no `Convert*` of its own (a
    /// parameter `gamestate`): the one object of its children's numbered
    /// `n` (`ConvertFGameState(2)`, no `ConvertIGameState(2)` made).
    fn number_of_child(&self, ty: &str, n: u32) -> Option<u32> {
        let mut found = self.numbered.iter().filter(|((t, k), _)| *k == n as i32 && self.is_a(t, ty)).map(|(_, o)| *o);
        let o = found.next()?;
        found.next().is_none().then_some(o)
    }

    /// The object of `ty`'s number `n`, if `ty` is a `Convert*` type (or
    /// the parent of one: [`Recorder::number_of_child`]).
    fn numbered(&mut self, ty: Option<&String>, n: u32) -> Option<u32> {
        let ty = ty?;
        let Some(native) = self.convert.get(ty).cloned() else {
            return if ty == "handle" || ty == "agent" { None } else { self.number_of_child(ty, n) };
        };
        let key = (ty.clone(), n as i32);
        if let Some(&o) = self.numbered.get(&key) {
            return Some(o);
        }
        self.objects.push(Object { made: Call { native, args: vec![Arg::Text((n as i32).to_string())] }, calls: Vec::new(), number: Some(n as i32), members: Vec::new() });
        let o = self.objects.len() as u32;
        self.numbered.insert(key, o);
        Some(o)
    }

    /// The object handle `h` is, made by `made` if none is yet.
    fn object(&mut self, h: u32, made: impl FnOnce() -> Call) -> u32 {
        if let Some(&o) = self.of.get(&h) {
            return o;
        }
        self.objects.push(Object { made: made(), calls: Vec::new(), number: None, members: Vec::new() });
        let o = self.objects.len() as u32;
        self.of.insert(h, o);
        o
    }

    /// A value as the virtual host writes it: a handle by its object (one
    /// no native gave, as `handle <n>`: made before the script, by the
    /// game).
    fn arg(&mut self, vm: &Vm, v: &Value, ty: Option<&String>) -> Arg {
        if let Value::Handle(h) = v
            && let Some(o) = self.numbered(ty, *h)
        {
            return Arg::Object(o);
        }
        match v {
            Value::Handle(h) if *h != 0 => {
                let h = *h;
                Arg::Object(self.object(h, || Call { native: format!("handle {h}"), args: Vec::new() }))
            }
            v => arg_or_id(vm, v, &self.ids),
        }
    }

    /// Native `name` was called with `args` and gave `value`.
    pub fn native(&mut self, vm: &Vm, name: &str, returns: Ty, args: &[Value], value: &Value) {
        // Numbers and strings worked out: nothing asked of the game.
        if Virtual::worked_out(name, args).is_some() || name == "TriggerSleepAction" {
            return;
        }
        let (params, result) = self.natives.get(name).cloned().unwrap_or_default();
        let call = Call { native: name.to_string(), args: args.iter().enumerate().map(|(k, a)| self.arg(vm, a, params.get(k))).collect() };
        // A `Convert*` type's value: its number's object, whatever made it.
        if let Value::Handle(h) = value
            && self.numbered(result.as_ref(), *h).is_some()
        {
            return;
        }
        let first = call.args.iter().find_map(|a| if let Arg::Object(o) = a { Some(*o) } else { None });
        if let ("GetHandleId", Some(o), Value::Int(i)) = (name, first, value) {
            self.ids.insert(*i, o);
            return;
        }
        if let (Ty::Handle, Value::Handle(h)) = (returns, value) {
            if *h == 0 {
                return;
            }
            // What reads gives the same object for the same handle; what
            // makes one, a new object (a handle given again after its
            // object was let go is another object).
            if !reads(name) {
                self.of.remove(h);
            }
            let made = call.clone();
            let o = self.object(*h, || made);
            if name == "Player" || name.starts_with("Convert") {
                self.objects[o as usize - 1].number = args.first().and_then(|a| if let Value::Int(i) = a { Some(*i) } else { None });
            }
            // An event registered, an action or condition added: on its
            // trigger too, as the virtual host keeps them.
            if let Some(t) = first.filter(|_| name.starts_with("TriggerRegister") || name.starts_with("TriggerAdd")) {
                self.objects[t as usize - 1].calls.push(call);
            }
            return;
        }
        // Members kept: those the script put in.
        let second = call.args.get(1).and_then(|a| if let Arg::Object(o) = a { Some(*o) } else { None });
        match (name, first, second) {
            ("GroupAddUnit" | "ForceAddPlayer", Some(g), Some(u)) => {
                let m = &mut self.objects[g as usize - 1].members;
                if !m.contains(&u) {
                    m.push(u);
                }
            }
            ("GroupRemoveUnit" | "ForceRemovePlayer", Some(g), Some(u)) => self.objects[g as usize - 1].members.retain(|&x| x != u),
            ("GroupClear" | "ForceClear", Some(g), _) => self.objects[g as usize - 1].members.clear(),
            _ => {}
        }
        if reads(name) || bookkeeping(name) {
            return;
        }
        match first {
            Some(o) => self.objects[o as usize - 1].calls.push(call),
            None => self.world.push(call),
        }
    }

    /// `ExecuteFunc("f")` run (the VM's own, not a native's call).
    pub fn execute(&mut self, vm: &Vm, f: u32) {
        let name = vm.program.functions[f as usize].name.as_bytes();
        self.native(vm, "ExecuteFunc", Ty::Nothing, &[Value::Str(Some(name.into()))], &Value::Unset);
    }

    /// The state: what was asked, with `vm`'s globals.
    pub fn state(&self, vm: &Vm) -> State {
        let numbered = |g: &str, h: u32| {
            let t = self.globals.get(g)?;
            if self.convert.contains_key(t) { self.numbered.get(&(t.clone(), h as i32)).copied() } else if t == "handle" || t == "agent" { None } else { self.number_of_child(t, h) }
        };
        state_of(vm, &self.objects, &self.world, self.problems.clone(), 0, &self.ids, |g, h| numbered(g, h).or_else(|| (h != 0).then(|| self.of.get(&h).copied()).flatten()))
    }
}

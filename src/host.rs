//! A map script run as the game starts it, on jass-vm with a host that has
//! no game: what it leaves is a virtual map ([`State`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use jass_vm::vm::{Host, IEEE, Outcome, Program, Stop, Thread, Ty, Value, Vm};


/// A native's argument as kept: a value written out, an object.
#[derive(Clone)]
pub(crate) enum Arg {
    Text(String),
    Object(u32),
    /// An object's number the script was given (`GetHandleId`).
    Id(u32),
}

/// A native's call.
#[derive(Clone)]
pub(crate) struct Call {
    pub(crate) native: String,
    pub(crate) args: Vec<Arg>,
}

/// An object a native made.
pub(crate) struct Object {
    /// The call that made it.
    pub(crate) made: Call,
    pub(crate) calls: Vec<Call>,
    /// The number it was made of: `Player(n)`'s, `ConvertUnitType(n)`'s.
    pub(crate) number: Option<i32>,
    /// A group's units, a force's players.
    pub(crate) members: Vec<u32>,
}

/// What's on the map: a unit, a destructable, an item.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Unit,
    Destructable,
    Item,
}

#[derive(Clone, Copy)]
struct Widget {
    kind: Kind,
    /// Its type's rawcode.
    ty: i32,
    x: f32,
    y: f32,
    facing: f32,
    /// A unit's owner (the player's object).
    owner: u32,
    alive: bool,
}

/// A timer: running from `start` for `timeout` (a paused one keeps
/// `left`); `turn` counts its starts, so an expiry queued for an older
/// start is let go.
#[derive(Clone, Copy, Default)]
struct Timer {
    timeout: f64,
    periodic: bool,
    code: Option<u32>,
    start: f64,
    running: bool,
    left: f64,
    turn: u64,
}

/// An event a trigger was registered for, of those the host makes.
#[derive(Clone)]
enum Registered {
    /// `TriggerRegisterUnitEvent(t, u, EVENT_UNIT_DEATH)`.
    UnitDeath(u32),
    /// `TriggerRegisterPlayerUnitEvent(t, p, EVENT_PLAYER_UNIT_DEATH, f)`.
    PlayerUnitDeath { player: u32, filter: Option<u32> },
    /// `TriggerRegisterDeathEvent(t, w)`: a unit's or destructable's.
    WidgetDeath(u32),
    /// `TriggerRegisterEnterRegion`, `TriggerRegisterLeaveRegion`.
    Region { region: u32, filter: Option<u32>, enter: bool },
    /// A unit's or a player's units' spell event ([`SPELL`]'s place).
    UnitSpell { unit: u32, stage: usize },
    PlayerUnitSpell { player: u32, stage: usize, filter: Option<u32> },
    /// `TriggerRegisterPlayerChatEvent(t, p, text, exact)`.
    Chat { player: u32, text: String, exact: bool },
}

/// An event's responses (GetTriggerUnit ...): none outside one.
#[derive(Clone, Copy, Default)]
struct Responses {
    unit: u32,
    widget: u32,
    player: u32,
    region: u32,
    event: u32,
    /// A chat event's: what was typed and what it matched (by
    /// [`Virtual::said`], 1 the first).
    said: u32,
    /// A spell event's (by [`Virtual::casts`], 1 the first).
    cast: u32,
}

/// A spell's events in the order the game sends them: the numbers of
/// `EVENT_UNIT_SPELL_*` and of `EVENT_PLAYER_UNIT_SPELL_*` (CHANNEL, CAST,
/// EFFECT, FINISH, ENDCAST).
const SPELL: [(i32, i32); 5] = [(289, 272), (290, 273), (291, 274), (292, 275), (293, 276)];

/// What a spell event's natives give.
#[derive(Clone, Copy)]
struct Cast {
    ability: i32,
    target: u32,
    x: f32,
    y: f32,
}

/// What happens at a time.
enum Event {
    /// A timer's expiry (its turn).
    Timer(u32, u64),
    /// A thread waking.
    Wake(Thread),
    /// A trigger's timer event (`TriggerRegisterTimerEvent`).
    Periodic { trigger: u32, timeout: f64, periodic: bool },
    /// A player typed a chat message.
    Chat(Said),
    /// A unit casts a spell.
    Spell(Spell),
}

/// A map without the game: what natives were asked.
#[derive(Default)]
pub struct Virtual {
    objects: Vec<Object>,
    /// Natives that only read: their call's object (by the objects' ids).
    same: HashMap<String, u32>,
    /// The calls on no object.
    world: Vec<Call>,
    /// A boolexpr's function.
    codes: HashMap<u32, u32>,
    actions: HashMap<u32, Vec<u32>>,
    conditions: HashMap<u32, Vec<u32>>,
    /// Triggers disabled or destroyed.
    off: HashSet<u32>,
    /// Timers' triggers (`TriggerRegisterTimerExpireEvent`).
    on_expire: HashMap<u32, Vec<u32>>,
    widgets: HashMap<u32, Widget>,
    locations: HashMap<u32, (f32, f32)>,
    rects: HashMap<u32, [f32; 4]>,
    timers: HashMap<u32, Timer>,
    /// ForGroup's unit, a filter's, ForForce's player: the innermost last.
    enumerated: Vec<u32>,
    /// The trigger running, the timer expired: the innermost last.
    triggering: Vec<u32>,
    /// Triggers' events the host makes, in the order registered.
    registered: Vec<(u32, Registered)>,
    /// Regions: their rects (a cell one of 32).
    regions: HashMap<u32, Vec<[f32; 4]>>,
    /// The event's responses: the innermost last (TriggerExecute keeps
    /// its caller's, as the game).
    responses: Vec<Responses>,
    expired: Vec<u32>,
    /// The game's time (seconds) and what's to come, by time then order.
    now: f64,
    queue: BTreeMap<(u64, u64), Event>,
    order: u64,
    /// TriggerSleepAction's waking time for the thread that just waited.
    sleep: Option<f64>,
    pub problems: Vec<String>,
    /// Threads run inside natives deep.
    depth: usize,
    /// Hashtables' values: by table, parent key, child key and kind (the
    /// game keeps an integer, a real, a boolean, a string and a handle
    /// under one key apart: `LoadInteger` after `SaveReal` gives 0).
    tables: HashMap<(u32, i32, i32, Slot), Value>,
    /// The players in the game ([`Seat`]); every other slot is empty.
    seats: Vec<Seat>,
    /// Chat events' strings: what was typed, what it matched.
    said: Vec<(String, String)>,
    /// The spells cast.
    casts: Vec<Cast>,
    /// Units' abilities the script gave or a spell said: their levels.
    abilities: HashMap<(u32, i32), i32>,
    /// Who holds whom no enemy: `SetPlayerAlliance`'s ALLIANCE_PASSIVE
    /// (the player, the other).
    passive: HashSet<(i32, i32)>,
    /// Numbers `GetHandleId` gave: their objects.
    ids: HashMap<i32, u32>,
}

/// `GetHandleId` of the first object: the game's numbers start here.
const FIRST_ID: i32 = 0x100000;

/// The game a map script is run in: `seconds` of its time after main,
/// its players ([`Seat`]), what they type ([`Said`]).
#[derive(Clone, Debug, Default)]
pub struct Game {
    pub seconds: f64,
    pub seats: Vec<Seat>,
    pub chat: Vec<Said>,
    pub spells: Vec<Spell>,
}

/// A spell cast to its end at `at` seconds after main: its events sent one
/// after another. `unit` and `target` (a unit, a destructable, an item): a
/// global's name (`gg_unit_Hpal_0001`, `udg_Hero[1]`), else a type's
/// rawcode, the first alive of it by place.
#[derive(Clone, Debug, PartialEq)]
pub struct Spell {
    pub at: f64,
    pub unit: String,
    /// The ability's rawcode.
    pub ability: i32,
    /// Its level for the caster (1 when neither this nor the script says).
    pub level: Option<i32>,
    pub target: Option<String>,
    pub point: Option<(f32, f32)>,
}

/// A chat message: `text` typed by player `player` at `at` seconds after
/// main.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub at: f64,
    pub player: i32,
    pub text: String,
}

/// Whether a chat event registered for `wanted` fires on `typed`: the
/// whole message (exact) or a part of it, the case ignored, as the game;
/// "" any message.
fn chat_matches(typed: &str, wanted: &str, exact: bool) -> bool {
    let (t, w) = (typed.to_lowercase(), wanted.to_lowercase());
    if exact { t == w } else { t.contains(&w) }
}

/// A player in the game the map is run in: its number (0 is Player 1),
/// its name, whether a computer plays it (else a user).
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub id: i32,
    pub name: String,
    pub computer: bool,
}

impl Seat {
    /// A user playing `id`, named as the game names a player without one.
    pub fn user(id: i32) -> Seat {
        Seat { id, name: format!("Player {}", id + 1), computer: false }
    }
}

/// A hashtable's kinds of value.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Slot {
    Integer,
    Real,
    Boolean,
    Str,
    Handle,
}

/// The slot a hashtable native's name says (`SaveInteger`, `LoadUnitHandle`,
/// `HaveSavedString`, `RemoveSavedHandle` ...), after its verb.
fn slot(rest: &str) -> Option<Slot> {
    Some(match rest {
        "Integer" => Slot::Integer,
        "Real" => Slot::Real,
        "Boolean" => Slot::Boolean,
        "Str" | "String" => Slot::Str,
        _ if rest.ends_with("Handle") => Slot::Handle,
        _ => return None,
    })
}

const LIMIT: u32 = 50_000_000;
/// Events at most (a periodic timer of 0 seconds would never end).
const EVENTS: usize = 2_000_000;

fn real(v: &Value) -> f32 {
    if let Value::Real(r) = v { f32::from_bits(*r) } else { 0.0 }
}

fn int(v: &Value) -> i32 {
    if let Value::Int(i) = v { *i } else { 0 }
}

fn string(v: &Value) -> Option<String> {
    if let Value::Str(Some(s)) = v { Some(String::from_utf8_lossy(s).into_owned()) } else { None }
}

fn str_value(s: &str) -> Value {
    Value::Str(Some(s.as_bytes().into()))
}

fn real_value(x: f32) -> Value {
    Value::Real(x.to_bits())
}

/// Natives whose calls aren't the state: a group's or force's members
/// (its members at the end are), an enumeration (what its function does
/// is), and letting a temporary object go (a build may let go what World
/// Editor's script leaks).
pub(crate) fn bookkeeping(name: &str) -> bool {
    matches!(
        name,
        "GroupAddUnit" | "GroupRemoveUnit" | "GroupClear" | "ForGroup" | "ForceAddPlayer" | "ForceRemovePlayer" | "ForceClear" | "ForForce" | "DestroyGroup" | "DestroyForce" | "RemoveLocation" | "RemoveRect" | "DestroyBoolExpr" | "DestroyCondition" | "DestroyFilter" | "EnumDestructablesInRect" | "EnumItemsInRect"
    ) || name.starts_with("GroupEnum")
}

/// Natives that give what's asked of the game, not a new object.
pub(crate) fn reads(name: &str) -> bool {
    ["Get", "Convert", "Is", "Load", "Player", "Have", "Count", "Timer"].iter().any(|p| name.starts_with(p)) || name == "OrderId"
}

pub(crate) fn arg(vm: &Vm, v: &Value) -> Arg {
    Arg::Text(match v {
        Value::Int(i) => i.to_string(),
        Value::Real(r) => format!("{:?}", f32::from_bits(*r)),
        Value::Bool(b) => b.to_string(),
        Value::Str(None) | Value::Handle(0) | Value::Code(None) => "null".into(),
        Value::Str(Some(s)) => format!("{:?}", String::from_utf8_lossy(s)),
        Value::Handle(h) => return Arg::Object(*h),
        Value::Code(Some(f)) => format!("function {}", vm.program.functions[*f as usize].name),
        Value::Object(_) => "object".into(),
        Value::Unset => "unset".into(),
    })
}

/// [`arg`], an integer that's a number `GetHandleId` gave (`ids`) as the
/// object it is: numbers never matter.
pub(crate) fn arg_or_id(vm: &Vm, v: &Value, ids: &HashMap<i32, u32>) -> Arg {
    match v {
        Value::Int(i) if ids.contains_key(i) => Arg::Id(ids[i]),
        v => arg(vm, v),
    }
}

pub(crate) fn render(c: &Call, names: &[String]) -> String {
    let name = |h: &u32| names.get(*h as usize - 1).map_or("?", String::as_str);
    let a: Vec<String> = c
        .args
        .iter()
        .map(|a| match a {
            Arg::Text(t) => t.clone(),
            Arg::Object(h) => name(h).to_string(),
            Arg::Id(h) => format!("GetHandleId({})", name(h)),
        })
        .collect();
    format!("{}({})", c.native, a.join(", "))
}

/// A time as the queue's key (microseconds).
fn at(t: f64) -> u64 {
    (t.max(0.0) * 1e6).round() as u64
}

impl Virtual {
    fn object(&mut self, made: Call) -> u32 {
        self.objects.push(Object { made, calls: Vec::new(), number: None, members: Vec::new() });
        self.objects.len() as u32
    }

    fn members(&self, h: Option<&u32>) -> Vec<u32> {
        h.map(|h| self.objects[*h as usize - 1].members.clone()).unwrap_or_default()
    }

    fn seat(&self, h: Option<&u32>) -> Option<&Seat> {
        let id = self.number(h)?;
        self.seats.iter().find(|s| s.id == id)
    }

    fn number(&self, h: Option<&u32>) -> Option<i32> {
        h.and_then(|h| self.objects[*h as usize - 1].number)
    }

    fn at_time(&mut self, t: f64, e: Event) {
        self.order += 1;
        self.queue.insert((at(t), self.order), e);
    }

    /// Runs `f` with `args` till it ends, waits (kept) or fails (said).
    fn run(&mut self, vm: &Vm, f: u32, args: Vec<Value>, what: &str) -> Option<Value> {
        if self.depth > 64 {
            self.problems.push(format!("{what}: threads run inside natives 64 deep: {} not run", vm.program.functions[f as usize].name));
            return None;
        }
        self.depth += 1;
        let mut t = vm.thread(f, args, self);
        let o = vm.run(&mut t, self, LIMIT);
        self.depth -= 1;
        self.outcome(o, t, what)
    }

    fn outcome(&mut self, o: Outcome, t: Thread, what: &str) -> Option<Value> {
        match o {
            Outcome::Done(v) => Some(v),
            Outcome::Slept => {
                let when = self.sleep.take().unwrap_or(self.now);
                self.at_time(when, Event::Wake(t));
                None
            }
            Outcome::Limit => {
                self.problems.push(format!("{what}: {LIMIT} operations: stopped"));
                None
            }
            Outcome::Aborted => None,
            Outcome::Fault(f) => {
                self.problems.push(format!("{what}: {f:?}"));
                None
            }
        }
    }

    /// Runs `f` once for each of `members`, each its enumerated one.
    fn each(&mut self, vm: &Vm, f: Option<u32>, members: Vec<u32>, what: &str) {
        let Some(f) = f else { return };
        for m in members {
            self.enumerated.push(m);
            self.run(vm, f, Vec::new(), what);
            self.enumerated.pop();
        }
    }

    /// The widgets of `kind` that `place` takes, those `filter` (a
    /// boolexpr) passes: in the map's order, by place (x, then y, then
    /// type): never by when they were made, which a build may change.
    fn found(&mut self, vm: &Vm, kind: Kind, place: impl Fn(&Widget) -> bool, filter: Option<u32>, what: &str) -> Vec<u32> {
        let mut all: Vec<(u32, Widget)> = self.widgets.iter().filter(|(_, w)| w.kind == kind && place(w)).map(|(h, w)| (*h, *w)).collect();
        all.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.1.y.total_cmp(&b.1.y)).then(a.1.ty.cmp(&b.1.ty)).then(a.0.cmp(&b.0)));
        let test = filter.and_then(|b| self.codes.get(&b).copied());
        let mut out = Vec::new();
        for (h, _) in all {
            let pass = match test {
                None => true,
                Some(f) => {
                    self.enumerated.push(h);
                    let v = self.run(vm, f, Vec::new(), what);
                    self.enumerated.pop();
                    v == Some(Value::Bool(true))
                }
            };
            if pass {
                out.push(h);
            }
        }
        out
    }

    fn widget(&mut self, h: u32, kind: Kind, ty: i32, x: f32, y: f32, facing: f32, owner: u32, alive: bool) {
        self.widgets.insert(h, Widget { kind, ty, x, y, facing, owner, alive });
    }

    fn location(&self, h: Option<&u32>) -> (f32, f32) {
        h.and_then(|h| self.locations.get(h)).copied().unwrap_or((0.0, 0.0))
    }

    fn rect(&self, h: Option<&u32>) -> [f32; 4] {
        h.and_then(|h| self.rects.get(h)).copied().unwrap_or([0.0; 4])
    }

    /// The object of `Convert*(n)` (common.j's constants are made of it).
    fn converted(&mut self, native: &str, n: i32) -> u32 {
        let key = format!("{native}({n})");
        if let Some(&o) = self.same.get(&key) {
            return o;
        }
        let o = self.object(Call { native: native.into(), args: vec![Arg::Text(n.to_string())] });
        self.objects[o as usize - 1].number = Some(n);
        self.same.insert(key, o);
        o
    }

    /// Whether object `h` is `native(n)`.
    fn is(&self, h: Option<u32>, native: &str, n: i32) -> bool {
        h.is_some_and(|h| {
            let o = &self.objects[h as usize - 1];
            o.made.native == native && o.number == Some(n)
        })
    }

    /// Whether a filter (a boolexpr, none: all) passes `h`.
    fn passes(&mut self, vm: &Vm, filter: Option<u32>, h: u32, what: &str) -> bool {
        let Some(f) = filter.and_then(|b| self.codes.get(&b).copied()) else { return true };
        self.enumerated.push(h);
        let v = self.run(vm, f, Vec::new(), what);
        self.enumerated.pop();
        v == Some(Value::Bool(true))
    }

    fn in_region(&self, region: u32, x: f32, y: f32) -> bool {
        self.regions.get(&region).is_some_and(|l| l.iter().any(|b| x >= b[0] && y >= b[1] && x <= b[2] && y <= b[3]))
    }

    /// Fires `t` with these responses.
    fn fire_with(&mut self, vm: &Vm, t: u32, r: Responses, what: &str) {
        self.responses.push(r);
        self.fire(vm, t, what);
        self.responses.pop();
    }

    /// A widget died: the triggers of its death fire (the unit's, its
    /// owner's units', the widget's), in the order registered.
    fn died(&mut self, vm: &Vm, h: u32) {
        let Some(w) = self.widgets.get_mut(&h) else { return };
        if !w.alive {
            return;
        }
        w.alive = false;
        let w = *w;
        for (t, reg) in self.registered.clone() {
            let (fires, event) = match reg {
                Registered::UnitDeath(u) => (u == h, self.converted("ConvertUnitEvent", 53)),
                Registered::PlayerUnitDeath { player, filter } => {
                    (w.kind == Kind::Unit && w.owner == player && self.passes(vm, filter, h, "a death event's filter"), self.converted("ConvertPlayerUnitEvent", 20))
                }
                Registered::WidgetDeath(x) => (x == h, self.converted("ConvertWidgetEvent", 89)),
                Registered::Region { .. } | Registered::Chat { .. } | Registered::UnitSpell { .. } | Registered::PlayerUnitSpell { .. } => (false, 0),
            };
            if fires {
                let unit = if w.kind == Kind::Unit { h } else { 0 };
                self.fire_with(vm, t, Responses { unit, widget: h, player: if unit != 0 { w.owner } else { 0 }, event, ..Default::default() }, "a death event");
            }
        }
    }

    /// A unit came to its place from `from` (none: made there): the
    /// regions it entered and left fire their triggers.
    fn moved(&mut self, vm: &Vm, h: u32, from: Option<(f32, f32)>) {
        let Some(w) = self.widgets.get(&h).copied() else { return };
        if w.kind != Kind::Unit {
            return;
        }
        for (t, reg) in self.registered.clone() {
            let Registered::Region { region, filter, enter } = reg else { continue };
            let was = from.is_some_and(|(x, y)| self.in_region(region, x, y));
            let is = self.in_region(region, w.x, w.y);
            if was != is && is == enter && self.passes(vm, filter, h, "a region event's filter") {
                let event = self.converted("ConvertGameEvent", if enter { 5 } else { 6 });
                self.fire_with(vm, t, Responses { unit: h, widget: h, player: w.owner, region, event, ..Default::default() }, "a region event");
            }
        }
    }

    /// A player typed a message: the chat events it matches fire, in the
    /// order registered (a player who left or isn't in the game: none).
    fn chatted(&mut self, vm: &Vm, s: &Said) {
        let p = self.converted("Player", s.player);
        let event = self.converted("ConvertPlayerEvent", 96);
        for (t, reg) in self.registered.clone() {
            let Registered::Chat { player, text, exact } = reg else { continue };
            if player == p && chat_matches(&s.text, &text, exact) {
                self.said.push((s.text.clone(), text));
                let said = self.said.len() as u32;
                self.fire_with(vm, t, Responses { player: p, event, said, ..Default::default() }, "a chat event");
            }
        }
    }

    /// The widget `name` says ([`Spell`]).
    fn named(&self, vm: &Vm, name: &str) -> Option<u32> {
        let (global, index) = match name.strip_suffix(']').and_then(|n| n.split_once('[')) {
            Some((g, i)) => (g, i.trim().parse::<i32>().ok()),
            None => (name, None),
        };
        if let Some(g) = vm.program.globals.iter().position(|g| g.name == global) {
            let value = match index {
                Some(i) => vm.global_element(g as u32, i),
                None if vm.program.globals[g].array => return None,
                None => vm.global(g as u32),
            };
            return if let Value::Handle(h) = value { self.widgets.contains_key(&h).then_some(h) } else { None };
        }
        let code: [u8; 4] = name.as_bytes().try_into().ok()?;
        let ty = i32::from_be_bytes(code);
        let mut all: Vec<(&u32, &Widget)> = self.widgets.iter().filter(|(_, w)| w.ty == ty && w.alive).collect();
        all.sort_by(|a, b| a.1.x.total_cmp(&b.1.x).then(a.1.y.total_cmp(&b.1.y)).then(a.0.cmp(b.0)));
        all.first().map(|(h, _)| **h)
    }

    /// A unit casts: each of a spell's events fires its triggers, in the
    /// order registered (while the caster's there).
    fn cast(&mut self, vm: &Vm, s: &Spell) {
        let caster = self.named(vm, &s.unit).filter(|h| self.widgets[h].kind == Kind::Unit);
        let Some(caster) = caster else {
            self.problems.push(format!("a spell at {} s: no unit {}", s.at, s.unit));
            return;
        };
        let target = match &s.target {
            None => 0,
            Some(t) => match self.named(vm, t) {
                Some(h) => h,
                None => {
                    self.problems.push(format!("a spell at {} s: no target {t}", s.at));
                    return;
                }
            },
        };
        match s.level {
            Some(l) => {
                self.abilities.insert((caster, s.ability), l);
            }
            None => {
                self.abilities.entry((caster, s.ability)).or_insert(1);
            }
        }
        let (x, y) = s.point.unwrap_or((0.0, 0.0));
        self.casts.push(Cast { ability: s.ability, target, x, y });
        let cast = self.casts.len() as u32;
        for (stage, (of_unit, of_player)) in SPELL.into_iter().enumerate() {
            for (t, reg) in self.registered.clone() {
                let Some(w) = self.widgets.get(&caster).copied().filter(|w| w.alive) else { return };
                let event = match reg {
                    Registered::UnitSpell { unit, stage: k } if unit == caster && k == stage => self.converted("ConvertUnitEvent", of_unit),
                    Registered::PlayerUnitSpell { player, stage: k, filter } if player == w.owner && k == stage && self.passes(vm, filter, caster, "a spell event's filter") => self.converted("ConvertPlayerUnitEvent", of_player),
                    _ => continue,
                };
                self.fire_with(vm, t, Responses { unit: caster, widget: caster, player: w.owner, event, cast, ..Default::default() }, "a spell event");
            }
        }
    }

    /// Whether player `a` takes `b` for an enemy: another player it isn't
    /// allied to (ALLIANCE_PASSIVE); Neutral Hostile everyone's, the other
    /// neutrals no one's.
    fn enemies(&self, a: i32, b: i32) -> bool {
        const HOSTILE: i32 = 12;
        if a == b || a > HOSTILE || b > HOSTILE {
            return false;
        }
        a == HOSTILE || b == HOSTILE || !self.passive.contains(&(a, b))
    }

    /// A trigger fired by an event: its conditions, then (all true) its
    /// actions; nothing while it's off.
    fn fire(&mut self, vm: &Vm, t: u32, what: &str) {
        if self.off.contains(&t) {
            return;
        }
        self.triggering.push(t);
        let mut pass = true;
        for f in self.conditions.get(&t).cloned().unwrap_or_default() {
            if self.run(vm, f, Vec::new(), what) != Some(Value::Bool(true)) {
                pass = false;
            }
        }
        if pass {
            for f in self.actions.get(&t).cloned().unwrap_or_default() {
                self.run(vm, f, Vec::new(), what);
            }
        }
        self.triggering.pop();
    }

    /// The time till the queue's next event, played up to `end`.
    fn play(&mut self, vm: &Vm, end: f64) {
        let mut count = 0;
        while let Some((&(t, k), _)) = self.queue.iter().next() {
            if t > at(end) {
                break;
            }
            count += 1;
            if count > EVENTS {
                self.problems.push(format!("{EVENTS} events by {:.3} s: stopped", self.now));
                break;
            }
            let e = self.queue.remove(&(t, k)).unwrap();
            self.now = t as f64 / 1e6;
            match e {
                Event::Wake(mut th) => {
                    let o = vm.run(&mut th, self, LIMIT);
                    self.outcome(o, th, "a thread that waited");
                }
                Event::Timer(h, turn) => {
                    let Some(mut tm) = self.timers.get(&h).copied() else { continue };
                    if tm.turn != turn || !tm.running {
                        continue;
                    }
                    if tm.periodic {
                        tm.start = self.now;
                        self.timers.insert(h, tm);
                        self.at_time(self.now + tm.timeout.max(0.0001), Event::Timer(h, turn));
                    } else {
                        tm.running = false;
                        tm.left = 0.0;
                        self.timers.insert(h, tm);
                    }
                    self.expired.push(h);
                    self.responses.push(Responses::default());
                    if let Some(f) = tm.code {
                        self.run(vm, f, Vec::new(), "a timer's function");
                    }
                    for trig in self.on_expire.get(&h).cloned().unwrap_or_default() {
                        self.fire(vm, trig, "a timer's trigger");
                    }
                    self.responses.pop();
                    self.expired.pop();
                }
                Event::Chat(s) => self.chatted(vm, &s),
                Event::Spell(s) => self.cast(vm, &s),
                Event::Periodic { trigger, timeout, periodic } => {
                    self.fire_with(vm, trigger, Responses::default(), "a trigger's timer event");
                    if periodic {
                        self.at_time(self.now + timeout.max(0.0001), Event::Periodic { trigger, timeout, periodic });
                    }
                }
            }
        }
        self.now = self.now.max(end);
    }

    /// The pure natives, worked out.
    pub(crate) fn worked_out(name: &str, a: &[Value]) -> Option<Value> {
        let r = |i: usize| a.get(i).map(real).unwrap_or(0.0);
        let i = |k: usize| a.get(k).map(int).unwrap_or(0);
        let f = real_value;
        Some(match name {
            "I2S" => str_value(&i(0).to_string()),
            "R2S" => str_value(&format!("{:.3}", r(0))),
            "R2SW" => str_value(&format!("{:.*}", i(2).max(0) as usize, r(0))),
            "I2R" => f(i(0) as f32),
            "R2I" => Value::Int(r(0) as i32),
            "S2I" => Value::Int(a.first().and_then(string).and_then(|s| s.trim().parse().ok()).unwrap_or(0)),
            "S2R" => f(a.first().and_then(string).and_then(|s| s.trim().parse().ok()).unwrap_or(0.0)),
            "StringLength" => Value::Int(a.first().and_then(string).map_or(0, |s| s.len() as i32)),
            "StringCase" => {
                let s = a.first().and_then(string).unwrap_or_default();
                str_value(&if matches!(a.get(1), Some(Value::Bool(true))) { s.to_uppercase() } else { s.to_lowercase() })
            }
            "SubString" => {
                let s = a.first().and_then(string).unwrap_or_default();
                let (from, to) = (i(1).max(0) as usize, (i(2).max(0) as usize).min(s.len()));
                str_value(s.get(from.min(to)..to).unwrap_or(""))
            }
            "Sin" => f(r(0).sin()),
            "Cos" => f(r(0).cos()),
            "Tan" => f(r(0).tan()),
            "Asin" => f(r(0).asin()),
            "Acos" => f(r(0).acos()),
            "Atan" => f(r(0).atan()),
            "Atan2" => f(r(0).atan2(r(1))),
            "SquareRoot" => f(r(0).max(0.0).sqrt()),
            "Pow" => f(r(0).powf(r(1))),
            "Deg2Rad" => f(r(0).to_radians()),
            "Rad2Deg" => f(r(0).to_degrees()),
            // The game's: Storm's SStrHash2 of the text made upper case.
            "StringHash" => Value::Int(match a.first() {
                Some(Value::Str(Some(s))) => jass_rs::string_hash::string_hash(s),
                _ => 0,
            }),
            "GetRandomInt" => Value::Int(i(0).min(i(1))),
            "GetRandomReal" => f(r(0).min(r(1))),
            _ => return None,
        })
    }
}

impl Host for Virtual {
    fn native(&mut self, vm: &Vm, n: u32, args: Vec<Value>) -> Result<Value, Stop> {
        let native = &vm.program.natives[n as usize];
        let (mut name, returns) = (native.name.clone(), native.returns);
        let mut args = args;
        if let Some(v) = Self::worked_out(&name, &args) {
            return Ok(v);
        }
        // The local player: the first user in the game, else player 0.
        if name == "GetLocalPlayer" {
            let id = self.seats.iter().find(|s| !s.computer).map_or(0, |s| s.id);
            (name, args) = ("Player".into(), vec![Value::Int(id)]);
        }
        let call = Call { native: name.clone(), args: args.iter().map(|a| arg_or_id(vm, a, &self.ids)).collect() };
        let what = || render(&call, &[]);
        let handles: Vec<u32> = args.iter().filter_map(|a| if let Value::Handle(h) = a { (*h != 0).then_some(*h) } else { None }).collect();
        let h = |k: usize| match args.get(k) {
            Some(Value::Handle(h)) if *h != 0 => Some(*h),
            _ => None,
        };
        let code = |k: usize| match args.get(k) {
            Some(Value::Code(Some(f))) => Some(*f),
            _ => None,
        };
        let r = |k: usize| args.get(k).map(real).unwrap_or(0.0);
        let i = |k: usize| args.get(k).map(int).unwrap_or(0);
        let w = |s: &Self, k: usize| h(k).and_then(|h| s.widgets.get(&h).copied());
        // What's done after the call is kept: a death, a move.
        let mut dies: Option<u32> = None;
        let mut came: Option<(f32, f32)> = None;
        let value = match name.as_str() {
            "TriggerSleepAction" => {
                self.sleep = Some(self.now + r(0).max(0.0) as f64);
                return Err(Stop::Sleep(Value::Unset));
            }
            "ExecuteFunc" => {
                match args.first().and_then(string).and_then(|s| vm.program.function(&s)) {
                    Some(f) => {
                        self.run(vm, f, Vec::new(), &what());
                    }
                    None => self.problems.push(format!("{}: no such function", what())),
                }
                Value::Unset
            }
            "Condition" | "Filter" => {
                let o = self.object(call);
                if let Some(f) = code(0) {
                    self.codes.insert(o, f);
                }
                return Ok(Value::Handle(o));
            }
            // Triggers.
            "TriggerAddAction" => {
                if let (Some(t), Some(f)) = (h(0), code(1)) {
                    self.actions.entry(t).or_default().push(f);
                    self.objects[t as usize - 1].calls.push(call.clone());
                }
                return Ok(Value::Handle(self.object(call)));
            }
            "TriggerAddCondition" => {
                if let (Some(t), Some(b)) = (h(0), h(1)) {
                    if let Some(&f) = self.codes.get(&b) {
                        self.conditions.entry(t).or_default().push(f);
                    }
                }
                Value::Unset
            }
            "TriggerEvaluate" => {
                let mut all = true;
                for f in h(0).and_then(|t| self.conditions.get(&t)).cloned().unwrap_or_default() {
                    if self.run(vm, f, Vec::new(), &what()) != Some(Value::Bool(true)) {
                        all = false;
                    }
                }
                return Ok(Value::Bool(all));
            }
            "TriggerExecute" | "TriggerExecuteWait" => {
                if let Some(t) = h(0) {
                    self.triggering.push(t);
                    for f in self.actions.get(&t).cloned().unwrap_or_default() {
                        self.run(vm, f, Vec::new(), &what());
                    }
                    self.triggering.pop();
                }
                return Ok(Value::Unset);
            }
            "EnableTrigger" => {
                if let Some(t) = h(0) {
                    self.off.remove(&t);
                }
                Value::Unset
            }
            "DisableTrigger" | "DestroyTrigger" => {
                if let Some(t) = h(0) {
                    self.off.insert(t);
                }
                Value::Unset
            }
            "IsTriggerEnabled" => return Ok(Value::Bool(h(0).is_some_and(|t| !self.off.contains(&t)))),
            // One number per object, as the game gives (its own aren't known).
            "GetHandleId" => {
                return Ok(Value::Int(h(0).map_or(0, |h| {
                    let id = FIRST_ID + h as i32 - 1;
                    self.ids.insert(id, h);
                    id
                })));
            }
            "GetTriggeringTrigger" => return Ok(Value::Handle(self.triggering.last().copied().unwrap_or(0))),
            "TriggerRegisterTimerEvent" => {
                if let Some(t) = h(0) {
                    let (timeout, periodic) = (r(1) as f64, matches!(args.get(2), Some(Value::Bool(true))));
                    self.at_time(self.now + timeout, Event::Periodic { trigger: t, timeout, periodic });
                }
                Value::Unset
            }
            "TriggerRegisterTimerExpireEvent" => {
                if let (Some(t), Some(tm)) = (h(0), h(1)) {
                    self.on_expire.entry(tm).or_default().push(t);
                }
                Value::Unset
            }
            // Timers.
            "CreateTimer" => {
                let o = self.object(call);
                self.timers.insert(o, Timer::default());
                return Ok(Value::Handle(o));
            }
            "TimerStart" => {
                if let Some(t) = h(0) {
                    let mut tm = self.timers.get(&t).copied().unwrap_or_default();
                    tm.turn += 1;
                    (tm.timeout, tm.periodic, tm.code, tm.start, tm.running, tm.left) = (r(1).max(0.0) as f64, matches!(args.get(2), Some(Value::Bool(true))), code(3), self.now, true, 0.0);
                    self.timers.insert(t, tm);
                    self.at_time(self.now + tm.timeout, Event::Timer(t, tm.turn));
                }
                Value::Unset
            }
            "PauseTimer" | "DestroyTimer" => {
                if let Some(t) = h(0) {
                    if let Some(tm) = self.timers.get_mut(&t) {
                        if tm.running {
                            tm.left = (tm.start + tm.timeout - self.now).max(0.0);
                        }
                        tm.running = false;
                        tm.turn += 1;
                    }
                }
                Value::Unset
            }
            "ResumeTimer" => {
                if let Some(t) = h(0) {
                    if let Some(mut tm) = self.timers.get(&t).copied().filter(|tm| !tm.running) {
                        tm.turn += 1;
                        tm.running = true;
                        tm.start = self.now - (tm.timeout - tm.left);
                        self.timers.insert(t, tm);
                        self.at_time(self.now + tm.left, Event::Timer(t, tm.turn));
                    }
                }
                Value::Unset
            }
            "TimerGetElapsed" | "TimerGetRemaining" | "TimerGetTimeout" => {
                let tm = h(0).and_then(|t| self.timers.get(&t).copied()).unwrap_or_default();
                let left = if tm.running { (tm.start + tm.timeout - self.now).max(0.0) } else { tm.left };
                return Ok(real_value(match name.as_str() {
                    "TimerGetElapsed" => (tm.timeout - left) as f32,
                    "TimerGetRemaining" => left as f32,
                    _ => tm.timeout as f32,
                }));
            }
            "GetExpiredTimer" => return Ok(Value::Handle(self.expired.last().copied().unwrap_or(0))),
            // Groups and forces: their members.
            "GroupAddUnit" | "ForceAddPlayer" => {
                if let (Some(g), Some(u)) = (h(0), h(1)) {
                    let m = &mut self.objects[g as usize - 1].members;
                    if !m.contains(&u) {
                        m.push(u);
                    }
                }
                Value::Unset
            }
            "GroupRemoveUnit" | "ForceRemovePlayer" => {
                if let (Some(g), Some(u)) = (h(0), h(1)) {
                    self.objects[g as usize - 1].members.retain(|&x| x != u);
                }
                Value::Unset
            }
            "GroupClear" | "ForceClear" => {
                if let Some(g) = h(0) {
                    self.objects[g as usize - 1].members.clear();
                }
                Value::Unset
            }
            "FirstOfGroup" => return Ok(Value::Handle(self.members(h(0).as_ref()).first().copied().unwrap_or(0))),
            "CountUnitsInGroup" => return Ok(Value::Int(self.members(h(0).as_ref()).len() as i32)),
            "IsUnitInGroup" | "IsPlayerInForce" => return Ok(Value::Bool(matches!((h(0), h(1)), (Some(u), Some(g)) if self.members(Some(&g)).contains(&u)))),
            "ForGroup" | "ForForce" => {
                let m = self.members(h(0).as_ref());
                self.each(vm, code(1), m, &what());
                Value::Unset
            }
            "GetTriggerUnit" | "GetDyingUnit" | "GetEnteringUnit" | "GetLeavingUnit" | "GetTriggerWidget" | "GetTriggerDestructable" | "GetTriggeringRegion" | "GetTriggerPlayer" | "GetTriggerEventId" | "GetKillingUnit" => {
                let e = self.responses.last().copied().unwrap_or_default();
                return Ok(Value::Handle(match name.as_str() {
                    "GetTriggerUnit" | "GetDyingUnit" | "GetEnteringUnit" | "GetLeavingUnit" => e.unit,
                    "GetTriggerWidget" => e.widget,
                    "GetTriggerDestructable" => if e.unit == 0 { e.widget } else { 0 },
                    "GetTriggeringRegion" => e.region,
                    "GetTriggerPlayer" => e.player,
                    "GetTriggerEventId" => e.event,
                    // No unit kills here.
                    _ => 0,
                }));
            }
            "TriggerRegisterUnitEvent" => {
                if let (Some(t), Some(u)) = (h(0), h(1)) {
                    if self.is(h(2), "ConvertUnitEvent", 53) {
                        self.registered.push((t, Registered::UnitDeath(u)));
                    }
                    if let Some(stage) = (0..SPELL.len()).find(|&k| self.is(h(2), "ConvertUnitEvent", SPELL[k].0)) {
                        self.registered.push((t, Registered::UnitSpell { unit: u, stage }));
                    }
                }
                Value::Unset
            }
            "TriggerRegisterPlayerUnitEvent" => {
                if let (Some(t), Some(p)) = (h(0), h(1)) {
                    if self.is(h(2), "ConvertPlayerUnitEvent", 20) {
                        self.registered.push((t, Registered::PlayerUnitDeath { player: p, filter: h(3) }));
                    }
                    if let Some(stage) = (0..SPELL.len()).find(|&k| self.is(h(2), "ConvertPlayerUnitEvent", SPELL[k].1)) {
                        self.registered.push((t, Registered::PlayerUnitSpell { player: p, stage, filter: h(3) }));
                    }
                }
                Value::Unset
            }
            // A spell event's: what was cast, at what.
            "GetSpellAbilityUnit" | "GetSpellAbilityId" | "GetSpellTargetUnit" | "GetSpellTargetDestructable" | "GetSpellTargetItem" | "GetSpellTargetX" | "GetSpellTargetY" | "GetSpellTargetLoc" => {
                let e = self.responses.last().copied().unwrap_or_default();
                let cast = (e.cast as usize).checked_sub(1).and_then(|k| self.casts.get(k)).copied();
                let target = |kind: Kind| cast.map(|c| c.target).filter(|t| self.widgets.get(t).is_some_and(|w| w.kind == kind)).unwrap_or(0);
                return Ok(match name.as_str() {
                    "GetSpellAbilityUnit" => Value::Handle(cast.map_or(0, |_| e.unit)),
                    "GetSpellAbilityId" => Value::Int(cast.map_or(0, |c| c.ability)),
                    "GetSpellTargetUnit" => Value::Handle(target(Kind::Unit)),
                    "GetSpellTargetDestructable" => Value::Handle(target(Kind::Destructable)),
                    "GetSpellTargetItem" => Value::Handle(target(Kind::Item)),
                    "GetSpellTargetX" => real_value(cast.map_or(0.0, |c| c.x)),
                    "GetSpellTargetY" => real_value(cast.map_or(0.0, |c| c.y)),
                    _ => match cast {
                        Some(c) => {
                            let o = self.object(call);
                            self.locations.insert(o, (c.x, c.y));
                            Value::Handle(o)
                        }
                        None => Value::Handle(0),
                    },
                });
            }
            // Abilities the script gives and their levels.
            "GetUnitAbilityLevel" => return Ok(Value::Int(h(0).and_then(|u| self.abilities.get(&(u, i(1))).copied()).unwrap_or(0))),
            "UnitAddAbility" => Value::Bool(h(0).is_some_and(|u| self.abilities.insert((u, i(1)), 1).is_none())),
            "UnitRemoveAbility" => Value::Bool(h(0).is_some_and(|u| self.abilities.remove(&(u, i(1))).is_some())),
            "SetUnitAbilityLevel" => {
                let had = h(0).and_then(|u| self.abilities.get_mut(&(u, i(1))));
                Value::Int(had.map_or(0, |l| {
                    *l = i(2);
                    *l
                }))
            }
            "SelectHeroSkill" => {
                if let Some(u) = h(0) {
                    *self.abilities.entry((u, i(1))).or_insert(0) += 1;
                }
                Value::Unset
            }
            // Who's whose enemy.
            "SetPlayerAlliance" => {
                if let (Some(a), Some(b)) = (self.number(h(0).as_ref()), self.number(h(1).as_ref()))
                    && self.is(h(2), "ConvertAllianceType", 0)
                {
                    if matches!(args.get(3), Some(Value::Bool(true))) {
                        self.passive.insert((a, b));
                    } else {
                        self.passive.remove(&(a, b));
                    }
                }
                Value::Unset
            }
            "IsUnitEnemy" | "IsUnitAlly" | "IsPlayerEnemy" | "IsPlayerAlly" => {
                let a = if name.starts_with("IsUnit") { w(self, 0).map(|w| w.owner) } else { h(0) };
                let (Some(a), Some(b)) = (self.number(a.as_ref()), self.number(h(1).as_ref())) else { return Ok(Value::Bool(false)) };
                return Ok(Value::Bool(self.enemies(a, b) == name.ends_with("Enemy")));
            }
            "TriggerRegisterDeathEvent" => {
                if let (Some(t), Some(w)) = (h(0), h(1)) {
                    self.registered.push((t, Registered::WidgetDeath(w)));
                }
                Value::Unset
            }
            "TriggerRegisterPlayerChatEvent" => {
                if let (Some(t), Some(p)) = (h(0), h(1)) {
                    let text = args.get(2).and_then(string).unwrap_or_default();
                    self.registered.push((t, Registered::Chat { player: p, text, exact: matches!(args.get(3), Some(Value::Bool(true))) }));
                }
                Value::Unset
            }
            "GetEventPlayerChatString" | "GetEventPlayerChatStringMatched" => {
                let k = self.responses.last().map_or(0, |e| e.said) as usize;
                let (typed, matched) = k.checked_sub(1).and_then(|k| self.said.get(k)).cloned().unwrap_or_default();
                return Ok(str_value(if name == "GetEventPlayerChatString" { &typed } else { &matched }));
            }
            "TriggerRegisterEnterRegion" | "TriggerRegisterLeaveRegion" => {
                if let (Some(t), Some(region)) = (h(0), h(1)) {
                    self.registered.push((t, Registered::Region { region, filter: h(2), enter: name == "TriggerRegisterEnterRegion" }));
                }
                Value::Unset
            }
            "CreateRegion" => {
                let o = self.object(call);
                self.regions.insert(o, Vec::new());
                return Ok(Value::Handle(o));
            }
            "RegionAddRect" | "RegionClearRect" | "RegionAddCell" | "RegionClearCell" | "RegionAddCellAtLoc" | "RegionClearCellAtLoc" => {
                if let Some(g) = h(0) {
                    let b = match name.as_str() {
                        "RegionAddRect" | "RegionClearRect" => self.rect(h(1).as_ref()),
                        _ => {
                            let (x, y) = if name.ends_with("AtLoc") { self.location(h(1).as_ref()) } else { (r(1), r(2)) };
                            let (cx, cy) = ((x / 32.0).floor() * 32.0, (y / 32.0).floor() * 32.0);
                            [cx, cy, cx + 32.0, cy + 32.0]
                        }
                    };
                    let l = self.regions.entry(g).or_default();
                    if name.starts_with("RegionAdd") {
                        l.push(b);
                    } else {
                        l.retain(|x| *x != b);
                    }
                }
                Value::Unset
            }
            "IsUnitInRegion" => return Ok(Value::Bool(matches!((h(0), w(self, 1)), (Some(g), Some(u)) if self.in_region(g, u.x, u.y)))),
            "IsPointInRegion" => return Ok(Value::Bool(h(0).is_some_and(|g| self.in_region(g, r(1), r(2))))),
            "GetEnumUnit" | "GetEnumPlayer" | "GetFilterUnit" | "GetFilterPlayer" | "GetEnumDestructable" | "GetFilterDestructable" | "GetEnumItem" | "GetFilterItem" => {
                return Ok(Value::Handle(self.enumerated.last().copied().unwrap_or(0)));
            }
            "GetPlayerId" => return Ok(Value::Int(self.number(h(0).as_ref()).unwrap_or(0))),
            // Enumerations: the group emptied first, as the game's.
            "GroupEnumUnitsOfPlayer" | "GroupEnumUnitsInRect" | "GroupEnumUnitsInRectCounted" | "GroupEnumUnitsInRange" | "GroupEnumUnitsInRangeCounted" | "GroupEnumUnitsInRangeOfLoc" | "GroupEnumUnitsInRangeOfLocCounted" => {
                let Some(g) = h(0) else { return Ok(Value::Unset) };
                let (x, y) = match name.as_str() {
                    "GroupEnumUnitsInRange" | "GroupEnumUnitsInRangeCounted" => (r(1), r(2)),
                    _ => self.location(h(1).as_ref()),
                };
                let (owner, rect) = (h(1).unwrap_or(0), self.rect(h(1).as_ref()));
                let (filter, place): (Option<u32>, Box<dyn Fn(&Widget) -> bool>) = match name.as_str() {
                    "GroupEnumUnitsOfPlayer" => (h(2), Box::new(move |w: &Widget| w.owner == owner)),
                    "GroupEnumUnitsInRect" | "GroupEnumUnitsInRectCounted" => (h(2), Box::new(move |w: &Widget| w.x >= rect[0] && w.y >= rect[1] && w.x <= rect[2] && w.y <= rect[3])),
                    "GroupEnumUnitsInRange" | "GroupEnumUnitsInRangeCounted" => {
                        let d = r(3);
                        (h(4), Box::new(move |w: &Widget| (w.x - x).powi(2) + (w.y - y).powi(2) <= d * d))
                    }
                    _ => {
                        let d = r(2);
                        (h(3), Box::new(move |w: &Widget| (w.x - x).powi(2) + (w.y - y).powi(2) <= d * d))
                    }
                };
                let mut found = self.found(vm, Kind::Unit, place, filter, &what());
                if name.ends_with("Counted") {
                    let most = i(args.len() - 1).max(0) as usize;
                    found.truncate(most);
                }
                self.objects[g as usize - 1].members = found;
                Value::Unset
            }
            "EnumDestructablesInRect" | "EnumItemsInRect" => {
                let rect = self.rect(h(0).as_ref());
                let kind = if name == "EnumItemsInRect" { Kind::Item } else { Kind::Destructable };
                let found = self.found(vm, kind, move |w| w.x >= rect[0] && w.y >= rect[1] && w.x <= rect[2] && w.y <= rect[3], h(1), &what());
                self.each(vm, code(2), found, &what());
                Value::Unset
            }
            // Places.
            "Location" => {
                let o = self.object(call);
                self.locations.insert(o, (r(0), r(1)));
                return Ok(Value::Handle(o));
            }
            "MoveLocation" => {
                if let Some(l) = h(0) {
                    self.locations.insert(l, (r(1), r(2)));
                }
                Value::Unset
            }
            "GetLocationX" => return Ok(real_value(self.location(h(0).as_ref()).0)),
            "GetLocationY" => return Ok(real_value(self.location(h(0).as_ref()).1)),
            "Rect" | "RectFromLoc" | "GetWorldBounds" => {
                let b = match name.as_str() {
                    "Rect" => [r(0), r(1), r(2), r(3)],
                    "RectFromLoc" => {
                        let (a, b) = (self.location(h(0).as_ref()), self.location(h(1).as_ref()));
                        [a.0, a.1, b.0, b.1]
                    }
                    // The map's bounds aren't known: everything.
                    _ => [f32::MIN, f32::MIN, f32::MAX, f32::MAX],
                };
                let o = self.object(call);
                self.rects.insert(o, b);
                return Ok(Value::Handle(o));
            }
            "SetRect" | "SetRectFromLoc" => {
                if let Some(o) = h(0) {
                    let b = if name == "SetRect" {
                        [r(1), r(2), r(3), r(4)]
                    } else {
                        let (a, b) = (self.location(h(1).as_ref()), self.location(h(2).as_ref()));
                        [a.0, a.1, b.0, b.1]
                    };
                    self.rects.insert(o, b);
                }
                Value::Unset
            }
            "MoveRectTo" | "MoveRectToLoc" => {
                if let Some(o) = h(0) {
                    let (x, y) = if name == "MoveRectTo" { (r(1), r(2)) } else { self.location(h(1).as_ref()) };
                    let b = self.rect(Some(&o));
                    let (hw, hh) = ((b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
                    self.rects.insert(o, [x - hw, y - hh, x + hw, y + hh]);
                }
                Value::Unset
            }
            "GetRectMinX" | "GetRectMinY" | "GetRectMaxX" | "GetRectMaxY" | "GetRectCenterX" | "GetRectCenterY" => {
                let b = self.rect(h(0).as_ref());
                return Ok(real_value(match name.as_str() {
                    "GetRectMinX" => b[0],
                    "GetRectMinY" => b[1],
                    "GetRectMaxX" => b[2],
                    "GetRectMaxY" => b[3],
                    "GetRectCenterX" => (b[0] + b[2]) / 2.0,
                    _ => (b[1] + b[3]) / 2.0,
                }));
            }
            // Units, destructables, items.
            "CreateUnit" | "CreateUnitAtLoc" | "CreateCorpse" => {
                let (x, y, facing) = if name == "CreateUnitAtLoc" {
                    let (x, y) = self.location(h(2).as_ref());
                    (x, y, r(3))
                } else {
                    (r(2), r(3), r(4))
                };
                let o = self.object(call);
                self.widget(o, Kind::Unit, i(1), x, y, facing, h(0).unwrap_or(0), name != "CreateCorpse");
                self.moved(vm, o, None);
                return Ok(Value::Handle(o));
            }
            "CreateDestructable" | "CreateDestructableZ" | "CreateDeadDestructable" | "CreateDeadDestructableZ" => {
                let facing = if name.ends_with('Z') { r(4) } else { r(3) };
                let o = self.object(call);
                self.widget(o, Kind::Destructable, i(0), r(1), r(2), facing, 0, !name.starts_with("CreateDead"));
                return Ok(Value::Handle(o));
            }
            "CreateItem" => {
                let o = self.object(call);
                self.widget(o, Kind::Item, i(0), r(1), r(2), 0.0, 0, true);
                return Ok(Value::Handle(o));
            }
            "RemoveUnit" | "RemoveDestructable" | "RemoveItem" => {
                if let Some(u) = h(0) {
                    self.widgets.remove(&u);
                }
                Value::Unset
            }
            "KillUnit" | "KillDestructable" => {
                dies = h(0);
                Value::Unset
            }
            // Life set to nothing: a death.
            "SetWidgetLife" | "SetDestructableLife" if r(1) <= 0.0 => {
                dies = h(0);
                Value::Unset
            }
            "SetUnitState" if r(2) <= 0.0 && self.is(h(1), "ConvertUnitState", 0) => {
                dies = h(0);
                Value::Unset
            }
            "ReviveHero" | "ReviveHeroLoc" | "DestructableRestoreLife" => {
                if let Some(x) = h(0).and_then(|u| self.widgets.get_mut(&u)) {
                    x.alive = true;
                }
                Value::Unset
            }
            "SetUnitPosition" | "SetUnitPositionLoc" | "SetUnitX" | "SetUnitY" | "SetItemPosition" => {
                let at = match name.as_str() {
                    "SetUnitPositionLoc" => Some(self.location(h(1).as_ref())),
                    "SetUnitPosition" | "SetItemPosition" => Some((r(1), r(2))),
                    _ => None,
                };
                if let Some(x) = h(0).and_then(|u| self.widgets.get_mut(&u)) {
                    came = Some((x.x, x.y));
                    match (name.as_str(), at) {
                        (_, Some((a, b))) => (x.x, x.y) = (a, b),
                        ("SetUnitX", _) => x.x = r(1),
                        _ => x.y = r(1),
                    }
                }
                Value::Unset
            }
            "SetUnitFacing" | "SetUnitFacingTimed" => {
                if let Some(x) = h(0).and_then(|u| self.widgets.get_mut(&u)) {
                    x.facing = r(1);
                }
                Value::Unset
            }
            "SetUnitOwner" => {
                if let (Some(x), Some(p)) = (h(0).and_then(|u| self.widgets.get_mut(&u)), h(1)) {
                    x.owner = p;
                }
                Value::Unset
            }
            // Hashtables: kept, so what's loaded is what was saved. A save
            // is the table's state too (its call kept on it).
            n if n.starts_with("Save") && slot(&n[4..]).is_some() => {
                if let (Some(t), Some(v)) = (h(0), args.get(3)) {
                    self.tables.insert((t, i(1), i(2), slot(&n[4..]).expect("a slot")), v.clone());
                }
                Value::Bool(true)
            }
            n if n.starts_with("Load") && slot(&n[4..]).is_some() => {
                let key = h(0).map(|t| (t, i(1), i(2), slot(&n[4..]).expect("a slot")));
                return Ok(key.and_then(|k| self.tables.get(&k).cloned()).unwrap_or_else(|| returns.zero()));
            }
            n if n.starts_with("HaveSaved") && slot(&n[9..]).is_some() => {
                let key = h(0).map(|t| (t, i(1), i(2), slot(&n[9..]).expect("a slot")));
                return Ok(Value::Bool(key.is_some_and(|k| self.tables.contains_key(&k))));
            }
            n if n.starts_with("RemoveSaved") && slot(&n[11..]).is_some() => {
                if let Some(t) = h(0) {
                    self.tables.remove(&(t, i(1), i(2), slot(&n[11..]).expect("a slot")));
                }
                Value::Unset
            }
            "FlushChildHashtable" => {
                if let Some(t) = h(0) {
                    let parent = i(1);
                    self.tables.retain(|k, _| !(k.0 == t && k.1 == parent));
                }
                Value::Unset
            }
            "FlushParentHashtable" => {
                if let Some(t) = h(0) {
                    self.tables.retain(|k, _| k.0 != t);
                }
                Value::Unset
            }
            "GetUnitX" | "GetDestructableX" | "GetItemX" | "GetWidgetX" => return Ok(real_value(w(self, 0).map_or(0.0, |w| w.x))),
            "GetUnitY" | "GetDestructableY" | "GetItemY" | "GetWidgetY" => return Ok(real_value(w(self, 0).map_or(0.0, |w| w.y))),
            // The players in the game: playing, a user or a computer, their
            // names; every other slot empty, a user's.
            "GetPlayerSlotState" => {
                let playing = self.seat(h(0).as_ref()).is_some();
                return Ok(Value::Handle(self.converted("ConvertPlayerSlotState", playing as i32)));
            }
            "GetPlayerController" => {
                let computer = self.seat(h(0).as_ref()).is_some_and(|s| s.computer);
                return Ok(Value::Handle(self.converted("ConvertMapControl", computer as i32)));
            }
            "GetPlayerName" if self.seat(h(0).as_ref()).is_some() => return Ok(str_value(&self.seat(h(0).as_ref()).unwrap().name)),
            "GetUnitFacing" => return Ok(real_value(w(self, 0).map_or(0.0, |w| w.facing))),
            "GetUnitTypeId" | "GetDestructableTypeId" | "GetItemTypeId" => return Ok(Value::Int(w(self, 0).map_or(0, |w| w.ty))),
            "GetOwningPlayer" => return Ok(Value::Handle(w(self, 0).map_or(0, |w| w.owner))),
            "GetUnitLoc" => {
                let at = w(self, 0).map_or((0.0, 0.0), |w| (w.x, w.y));
                let o = self.object(call);
                self.locations.insert(o, at);
                return Ok(Value::Handle(o));
            }
            // A unit's life: 100 alive, 0 dead; a type: only dead is known.
            "GetUnitState" => return Ok(real_value(if self.number(h(1).as_ref()).is_some_and(|s| s <= 1) && w(self, 0).is_some_and(|w| w.alive) { 100.0 } else { 0.0 })),
            "GetWidgetLife" | "GetDestructableLife" | "GetDestructableMaxLife" => return Ok(real_value(if w(self, 0).is_some_and(|w| w.alive) { 100.0 } else { 0.0 })),
            // `common.ai`'s, which Fix writes for a life over 0.405.
            "UnitAlive" => return Ok(Value::Bool(w(self, 0).is_some_and(|w| w.alive))),
            "IsUnitType" => return Ok(Value::Bool(self.number(h(1).as_ref()) == Some(1) && w(self, 0).is_some_and(|w| !w.alive))),
            _ => match returns {
                Ty::Handle if reads(&name) => {
                    let key = format!("{}({})", name, call.args.iter().map(|a| match a { Arg::Text(t) => t.clone(), Arg::Object(h) => format!("#{h}"), Arg::Id(h) => format!("id #{h}") }).collect::<Vec<_>>().join(", "));
                    if let Some(&o) = self.same.get(&key) {
                        return Ok(Value::Handle(o));
                    }
                    let o = self.object(call);
                    if name == "Player" || name.starts_with("Convert") {
                        self.objects[o as usize - 1].number = Some(i(0));
                    }
                    self.same.insert(key, o);
                    return Ok(Value::Handle(o));
                }
                Ty::Handle => return Ok(Value::Handle(self.object(call))),
                t => t.zero(),
            },
        };
        // A call that only reads changes nothing. One that does goes on
        // its first object (the unit SetUnitColor colours, not the
        // colour), else on nothing.
        // What a native kept here gives when it gives something (an
        // event registered): a new object, else its type's zero.
        let value = match (value, returns) {
            (Value::Unset, Ty::Handle) => Value::Handle(self.object(call.clone())),
            (Value::Unset, t) => t.zero(),
            (v, _) => v,
        };
        if !reads(&name) && !bookkeeping(&name) {
            match handles.first() {
                None => self.world.push(call),
                Some(&o) => self.objects[o as usize - 1].calls.push(call),
            }
        }
        if let Some(d) = dies {
            self.died(vm, d);
        }
        if let (Some(u), Some(from)) = (h(0), came) {
            self.moved(vm, u, Some(from));
        }
        Ok(value)
    }

    fn execute(&mut self, vm: &Vm, f: u32) -> Result<(), Stop> {
        let what = format!("ExecuteFunc {}", vm.program.functions[f as usize].name);
        self.run(vm, f, Vec::new(), &what);
        Ok(())
    }

    fn handle(&mut self, _id: u32, _hold: bool) {}
}

/// What a run left, every object by its name: the global holding it
/// (`gg_trg_Init`, `udg_u[2]`), else the call that made it, objects made
/// by the same call told apart by what was done to them (`#1`, `#2` in
/// that order).
#[derive(Clone)]
pub struct State {
    pub objects: BTreeMap<String, Vec<String>>,
    pub world: Vec<String>,
    pub globals: BTreeMap<String, String>,
    pub problems: Vec<String>,
    /// What's still to come: timers, waiting threads.
    pub pending: usize,
}

impl State {
    /// The state as JSON: `objects` (name → its calls), `world`,
    /// `globals` (name → value), `problems`, `pending`.
    pub fn to_json(&self) -> String {
        serde_json::json!({"objects": self.objects, "world": self.world, "globals": self.globals, "problems": self.problems, "pending": self.pending}).to_string()
    }

    /// A state [`State::to_json`] wrote.
    pub fn from_json(text: &str) -> Result<State, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("a state's JSON: {e}"))?;
        let strings = |v: &serde_json::Value| -> Vec<String> { v.as_array().map(|l| l.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default() };
        let objects = v["objects"].as_object().ok_or("a state's JSON has no `objects`")?.iter().map(|(k, c)| (k.clone(), strings(c))).collect();
        let globals = v["globals"].as_object().ok_or("a state's JSON has no `globals`")?.iter().map(|(k, g)| (k.clone(), g.as_str().unwrap_or_default().to_string())).collect();
        Ok(State { objects, world: strings(&v["world"]), globals, problems: strings(&v["problems"]), pending: v["pending"].as_u64().unwrap_or(0) as usize })
    }
}

/// The program of `script` with the game's `common` and `blizzard`, run
/// in `game` (no seats: every slot empty): the globals, config, main,
/// then the game's `seconds` with its chat.
pub fn state_with(common: &[u8], blizzard: &[u8], script: &[u8], game: &Game) -> Result<State, String> {
    let sources: Vec<(&str, &[u8])> = if blizzard.is_empty() { vec![("common.j", common), ("war3map.j", script)] } else { vec![("common.j", common), ("Blizzard.j", blizzard), ("war3map.j", script)] };
    let program = wc3_build::bytecode::strict(&sources)?;
    Ok(run_program(program, game))
}

fn run_program(program: Program, game: &Game) -> State {
    let vm = Vm::new(Rc::new(program), IEEE);
    let mut host = Virtual { seats: game.seats.clone(), ..Default::default() };
    let init = vm.program.init;
    host.run(&vm, init, Vec::new(), "the globals");
    for f in ["config", "main"] {
        match vm.program.function(f) {
            Some(i) => {
                host.run(&vm, i, Vec::new(), f);
            }
            None => host.problems.push(format!("no function {f}")),
        }
    }
    // Messages after what main set up, in their order at a time.
    for s in &game.chat {
        host.at_time(s.at, Event::Chat(s.clone()));
    }
    for s in &game.spells {
        host.at_time(s.at, Event::Spell(s.clone()));
    }
    host.play(&vm, game.seconds);
    let pending = host.queue.len();
    state_of(&vm, &host.objects, &host.world, host.problems, pending, &host.ids, |_, h| (h != 0).then_some(h))
}

/// The state a run leaves: `objects` made (1 the first), the calls on
/// nothing, the VM's globals (a handle in one the object `object` says it
/// is: the host's own numbers, or a game's handles by a recorder), what
/// went wrong, what's still to come.
pub(crate) fn state_of(vm: &Vm, objects: &[Object], world: &[Call], problems: Vec<String>, pending: usize, ids: &HashMap<i32, u32>, object: impl Fn(&str, u32) -> Option<u32>) -> State {
    // The globals' values.
    let mut values: Vec<(String, Value)> = Vec::new();
    for (g, d) in vm.program.globals.iter().enumerate() {
        let g32 = g as u32;
        if d.array {
            for i in 0..vm.global_len(g32) {
                let v = vm.global_element(g32, i as i32);
                // A handle 0 is an object too where the game's numbers are
                // (`ConvertMapControl(0)`).
                if v != d.ty.zero() || (v == Value::Handle(0) && object(&d.name, 0).is_some()) {
                    values.push((format!("{}[{i}]", d.name), v));
                }
            }
        } else {
            values.push((d.name.clone(), vm.global(g32)));
        }
    }
    // A handle as the object it is (the host's numbers are its objects').
    for (n, v) in values.iter_mut() {
        if let Value::Handle(h) = v {
            *h = object(n.split('[').next().unwrap_or(n), *h).unwrap_or(0);
        }
    }
    // Names: a holder's, else the made call's (its objects named first).
    let mut holder: HashMap<u32, String> = HashMap::new();
    let mut held: Vec<&(String, Value)> = values.iter().filter(|(_, v)| matches!(v, Value::Handle(h) if *h != 0)).collect();
    held.sort_by(|a, b| a.0.cmp(&b.0));
    for (n, v) in held {
        if let Value::Handle(h) = v {
            holder.entry(*h).or_insert_with(|| n.clone());
        }
    }
    // A group a global of the map holds (Blizzard.j's bj_ ones are its
    // temporaries): its members are the state.
    let kept: HashSet<u32> = values.iter().filter(|(n, _)| !n.starts_with("bj_")).filter_map(|(_, v)| if let Value::Handle(h) = v { Some(*h) } else { None }).collect();
    let mut names: Vec<String> = Vec::with_capacity(objects.len());
    for (i, o) in objects.iter().enumerate() {
        let n = holder.get(&(i as u32 + 1)).cloned().unwrap_or_else(|| render(&o.made, &names));
        names.push(n);
    }
    let mut same: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, n) in names.iter().enumerate() {
        same.entry(n.clone()).or_default().push(i);
    }
    let base = names.clone();
    for (n, ids) in same {
        if ids.len() < 2 {
            continue;
        }
        let mut by: Vec<(String, usize)> = ids
            .iter()
            .map(|&i| {
                let o = &objects[i];
                let held = kept.contains(&(i as u32 + 1));
                let mut m: Vec<&str> = o.members.iter().filter(|_| held).map(|&h| base[h as usize - 1].as_str()).collect();
                m.sort();
                (format!("{}\n{}", o.calls.iter().map(|c| render(c, &base)).collect::<Vec<_>>().join("\n"), m.join(",")), i)
            })
            .collect();
        by.sort();
        for (k, (_, i)) in by.into_iter().enumerate() {
            names[i] = format!("{n} #{}", k + 1);
        }
    }
    let mut out = BTreeMap::new();
    for (i, o) in objects.iter().enumerate() {
        let mut calls: Vec<String> = o.calls.iter().map(|c| render(c, &names)).collect();
        // A group's or force's members at the end, in their names' order:
        // one a global holds (a temporary one World Editor's script leaks
        // full, a build empties and lets go).
        if !o.members.is_empty() && kept.contains(&(i as u32 + 1)) {
            let mut m: Vec<&str> = o.members.iter().map(|&h| names[h as usize - 1].as_str()).collect();
            m.sort();
            calls.push(format!("members: {}", m.join(", ")));
        }
        out.insert(names[i].clone(), calls);
    }
    let mut globals = BTreeMap::new();
    for (n, v) in values {
        let s = match arg_or_id(vm, &v, ids) {
            Arg::Text(t) => t,
            Arg::Object(h) => names.get(h as usize - 1).cloned().unwrap_or_else(|| format!("handle {h}")),
            Arg::Id(h) => format!("GetHandleId({})", names.get(h as usize - 1).map_or("?", String::as_str)),
        };
        globals.insert(n, s);
    }
    let world = world.iter().map(|c| render(c, &names)).collect();
    State { objects: out, world, globals, problems, pending }
}

